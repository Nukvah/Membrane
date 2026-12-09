//! Encrypted peer connections (M7.4 part 3): BitTorrent's Message Stream Encryption
//! (MSE, also called PE), the scheme qBittorrent, Transmission and libtorrent speak.
//!
//! The two sides agree on a secret with Diffie-Hellman (768-bit prime, generator 2), and
//! from it derive one RC4 key per direction (the first 1024 bytes of each key stream are
//! thrown away). The handshake hides the info hash: the side that answers finds the
//! torrent by a hash of it. The side that connects offers RC4, plaintext or both; the other
//! picks one. Even with plaintext picked, the handshake itself is encrypted, so the
//! connection doesn't look like BitTorrent to a filter.
//!
//! [`Encryption`] in Settings: off never encrypts and turns encrypted peers away. Allowed
//! connects with the encrypted handshake (and in plaintext again if the peer doesn't answer
//! it), accepts both, and offers or picks RC4 for the data only when the peer insists on it:
//! the handshake is hidden either way, which is what traffic filters look for, and RC4 costs
//! CPU (two Membranes on one machine: 2 GB in 9 s instead of 4 to 5). That is libtorrent's
//! default too. Required encrypts all data with RC4 and only talks to peers that do.
//!
//! The handshake, as the spec names it (A connects, B answers):
//!
//! 1. A→B: Ya, PadA
//! 2. B→A: Yb, PadB
//! 3. A→B: HASH('req1', S), HASH('req2', SKEY) xor HASH('req3', S),
//!    ENCRYPT(VC, crypto_provide, len(PadC), PadC, len(IA)), ENCRYPT(IA)
//! 4. B→A: ENCRYPT(VC, crypto_select, len(PadD), PadD), then the payload
//! 5. A→B: the payload
//!
//! SKEY is the info hash, VC eight zero bytes, the pads random and at most 512 bytes, and
//! IA the start of A's payload (our BitTorrent handshake, so it costs no extra round trip).

use std::sync::OnceLock;

use anyhow::{Context as _, bail, ensure};
use librqbit::peer_crypto::{
    BoxFuture, Cipher, CryptoRead, CryptoWrite, Encrypted, Encryption, PeerCrypto, StreamCipher,
};
use librqbit_sha1_wrapper::{ISha1, Sha1};
use num_bigint::BigUint;
use rand::RngExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PRIME_HEX: &[u8] = b"FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74\
020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576\
625E7EC6F44C42E9A63A36210000000000090563";
/// Diffie-Hellman public keys and the secret are this long.
const KEY_LEN: usize = 96;
const VC: [u8; 8] = [0; 8];
const CRYPTO_PLAIN: u32 = 1;
const CRYPTO_RC4: u32 = 2;
const MAX_PAD: usize = 512;
/// The longest IA we accept. Ours is the 68-byte handshake.
const MAX_IA: usize = 1024;

fn prime() -> &'static BigUint {
    static P: OnceLock<BigUint> = OnceLock::new();
    P.get_or_init(|| BigUint::parse_bytes(PRIME_HEX, 16).expect("the MSE prime"))
}

fn sha1(parts: &[&[u8]]) -> [u8; 20] {
    let mut h = Sha1::new();
    for p in parts {
        h.update(p);
    }
    h.finish()
}

/// RC4, with the first 1024 bytes of the key stream thrown away as MSE asks.
#[derive(Clone)]
struct Rc4 {
    s: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8]) -> Self {
        let mut rc4 = Self::raw(key);
        rc4.apply(&mut [0u8; 1024]);
        rc4
    }

    /// Plain RC4, without throwing away the start of the key stream.
    fn raw(key: &[u8]) -> Self {
        let mut s = [0u8; 256];
        for (i, v) in s.iter_mut().enumerate() {
            *v = i as u8;
        }
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
            s.swap(i, j as usize);
        }
        Self { s, i: 0, j: 0 }
    }

    fn apply(&mut self, data: &mut [u8]) {
        let (mut i, mut j, s) = (self.i, self.j, &mut self.s);
        for b in data {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            *b ^= s[s[i as usize].wrapping_add(s[j as usize]) as usize];
        }
        self.i = i;
        self.j = j;
    }
}

/// Our side of Diffie-Hellman.
struct Dh {
    private: BigUint,
    public: [u8; KEY_LEN],
}

impl Dh {
    fn new() -> Self {
        let private = BigUint::from_bytes_be(&rand::rng().random::<[u8; 20]>());
        let public = to_key(&BigUint::from(2u8).modpow(&private, prime()));
        Self { private, public }
    }

    fn secret(&self, theirs: &[u8]) -> anyhow::Result<[u8; KEY_LEN]> {
        let y = BigUint::from_bytes_be(theirs);
        let p = prime();
        // 0, 1 and p-1 would make the secret guessable.
        ensure!(
            y > BigUint::from(1u8) && y < p - 1u8,
            "bad Diffie-Hellman key"
        );
        Ok(to_key(&y.modpow(&self.private, p)))
    }
}

fn to_key(n: &BigUint) -> [u8; KEY_LEN] {
    let b = n.to_bytes_be();
    let mut out = [0u8; KEY_LEN];
    out[KEY_LEN - b.len()..].copy_from_slice(&b);
    out
}

fn random_pad() -> Vec<u8> {
    let mut rng = rand::rng();
    let len = rng.random_range(0..=MAX_PAD);
    (0..len).map(|_| rng.random()).collect()
}

/// Reads until `pattern` turns up within the first `within` bytes after `from`, keeping
/// what was read in `buf`. Returns where the bytes after the pattern start.
async fn sync(
    read: CryptoRead<'_>,
    buf: &mut Vec<u8>,
    from: usize,
    pattern: &[u8],
    within: usize,
) -> anyhow::Result<usize> {
    let mut chunk = [0u8; 256];
    loop {
        if let Some(at) = buf[from..]
            .windows(pattern.len())
            .position(|w| w == pattern)
        {
            return Ok(from + at + pattern.len());
        }
        ensure!(
            buf.len() < from + within + pattern.len(),
            "no encrypted handshake"
        );
        let want = (from + within + pattern.len() - buf.len()).min(chunk.len());
        let n = read.read(&mut chunk[..want]).await?;
        ensure!(
            n > 0,
            "peer closed the connection during the encrypted handshake"
        );
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// Makes sure `buf` holds at least `len` bytes, reading more if needed.
async fn fill(read: CryptoRead<'_>, buf: &mut Vec<u8>, len: usize) -> anyhow::Result<()> {
    if buf.len() < len {
        let have = buf.len();
        buf.resize(len, 0);
        read.read_exact(&mut buf[have..])
            .await
            .context("peer closed the connection during the encrypted handshake")?;
    }
    Ok(())
}

fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_be_bytes([b[at], b[at + 1]]) as usize
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The connecting side. `ia` goes along encrypted in step 3.
async fn initiate(
    read: CryptoRead<'_>,
    write: CryptoWrite<'_>,
    skey: [u8; 20],
    ia: &[u8],
    provide: u32,
) -> anyhow::Result<Encrypted> {
    ensure!(ia.len() <= MAX_IA, "initial payload too long");
    let dh = Dh::new();
    let mut out = dh.public.to_vec();
    out.extend_from_slice(&random_pad());
    write.write_all(&out).await?;

    let mut buf = Vec::with_capacity(KEY_LEN + MAX_PAD + 32);
    fill(read, &mut buf, KEY_LEN).await?;
    let s = dh.secret(&buf[..KEY_LEN])?;
    let mut enc = Rc4::new(&sha1(&[b"keyA", &s, &skey]));
    let mut dec = Rc4::new(&sha1(&[b"keyB", &s, &skey]));

    let mut out = sha1(&[b"req1", &s]).to_vec();
    let req2 = sha1(&[b"req2", &skey]);
    let req3 = sha1(&[b"req3", &s]);
    out.extend(req2.iter().zip(req3).map(|(a, b)| a ^ b));
    let start = out.len();
    out.extend_from_slice(&VC);
    out.extend_from_slice(&provide.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(ia.len() as u16).to_be_bytes());
    out.extend_from_slice(ia);
    enc.apply(&mut out[start..]);
    write.write_all(&out).await?;

    // B's VC, encrypted, ends PadB.
    let mut vc = VC;
    dec.clone().apply(&mut vc);
    let at = sync(read, &mut buf, KEY_LEN, &vc, MAX_PAD).await?;
    dec.apply(&mut [0u8; 8]);
    fill(read, &mut buf, at + 6).await?;
    dec.apply(&mut buf[at..at + 6]);
    let select = u32_at(&buf, at);
    let pad_len = u16_at(&buf, at + 4);
    ensure!(pad_len <= MAX_PAD, "PadD too long");
    ensure!(
        select & provide != 0 && select.count_ones() == 1,
        "peer picked a method we didn't offer ({select})"
    );
    let end = at + 6 + pad_len;
    fill(read, &mut buf, end).await?;
    dec.apply(&mut buf[at + 6..end]);
    let rc4 = select == CRYPTO_RC4;
    let mut rest = buf.split_off(end);
    if rc4 {
        dec.apply(&mut rest);
    }
    Ok(done(rc4.then_some((dec, enc)), rest, skey))
}

/// The answering side. `first` are bytes already read (the start of Ya); `skeys` the info
/// hashes of our torrents.
async fn respond(
    read: CryptoRead<'_>,
    write: CryptoWrite<'_>,
    first: Vec<u8>,
    skeys: &[[u8; 20]],
    policy: Encryption,
) -> anyhow::Result<Encrypted> {
    let mut buf = first;
    fill(read, &mut buf, KEY_LEN).await?;
    let dh = Dh::new();
    let s = dh.secret(&buf[..KEY_LEN])?;
    let mut out = dh.public.to_vec();
    out.extend_from_slice(&random_pad());
    write.write_all(&out).await?;

    let req1 = sha1(&[b"req1", &s]);
    let at = sync(read, &mut buf, KEY_LEN, &req1, MAX_PAD).await?;
    fill(read, &mut buf, at + 20).await?;
    let req3 = sha1(&[b"req3", &s]);
    let req2: Vec<u8> = buf[at..at + 20]
        .iter()
        .zip(req3)
        .map(|(a, b)| a ^ b)
        .collect();
    let skey = *skeys
        .iter()
        .find(|k| sha1(&[b"req2", k.as_slice()]) == req2.as_slice())
        .context("encrypted peer asked for a torrent we don't have")?;
    let mut dec = Rc4::new(&sha1(&[b"keyA", &s, &skey]));
    let mut enc = Rc4::new(&sha1(&[b"keyB", &s, &skey]));

    let at = at + 20;
    fill(read, &mut buf, at + 14).await?;
    dec.apply(&mut buf[at..at + 14]);
    ensure!(buf[at..at + 8] == VC, "bad verification bytes");
    let provide = u32_at(&buf, at + 8);
    let pad_len = u16_at(&buf, at + 12);
    ensure!(pad_len <= MAX_PAD, "PadC too long");
    let at = at + 14;
    fill(read, &mut buf, at + pad_len + 2).await?;
    dec.apply(&mut buf[at..at + pad_len + 2]);
    let ia_len = u16_at(&buf, at + pad_len);
    ensure!(ia_len <= MAX_IA, "initial payload too long");
    let at = at + pad_len + 2;
    fill(read, &mut buf, at + ia_len).await?;
    dec.apply(&mut buf[at..at + ia_len]);

    let select = if policy == Encryption::Required {
        provide & CRYPTO_RC4
    } else if provide & CRYPTO_PLAIN != 0 {
        CRYPTO_PLAIN
    } else {
        provide & CRYPTO_RC4
    };
    if select == 0 {
        bail!("peer offers no method we accept ({provide})");
    }
    let mut out = VC.to_vec();
    out.extend_from_slice(&select.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    enc.apply(&mut out);
    write.write_all(&out).await?;

    let rc4 = select == CRYPTO_RC4;
    // IA is the start of the payload; what came after it too, decrypted if RC4.
    let mut rest = buf.split_off(at);
    if rc4 {
        dec.apply(&mut rest[ia_len..]);
    }
    Ok(done(rc4.then_some((dec, enc)), rest, skey))
}

fn done(keys: Option<(Rc4, Rc4)>, leftover: Vec<u8>, info_hash: [u8; 20]) -> Encrypted {
    Encrypted {
        cipher: keys.map(|(dec, enc)| Cipher {
            decrypt: Box::new(dec),
            encrypt: Box::new(enc),
        }),
        leftover,
        info_hash,
    }
}

impl StreamCipher for Rc4 {
    fn apply(&mut self, data: &mut [u8]) {
        Rc4::apply(self, data)
    }
}

/// Membrane's [`PeerCrypto`]: MSE under the policy from Settings.
#[derive(Debug, Clone, Copy)]
pub struct Mse(pub Encryption);

impl PeerCrypto for Mse {
    fn policy(&self) -> Encryption {
        self.0
    }

    fn initiate<'a>(
        &'a self,
        read: CryptoRead<'a>,
        write: CryptoWrite<'a>,
        info_hash: [u8; 20],
        ia: Vec<u8>,
    ) -> BoxFuture<'a, anyhow::Result<Encrypted>> {
        let provide = match self.0 {
            Encryption::Required => CRYPTO_RC4,
            _ => CRYPTO_RC4 | CRYPTO_PLAIN,
        };
        Box::pin(async move { initiate(read, write, info_hash, &ia, provide).await })
    }

    fn respond<'a>(
        &'a self,
        read: CryptoRead<'a>,
        write: CryptoWrite<'a>,
        first: Vec<u8>,
        info_hashes: Vec<[u8; 20]>,
    ) -> BoxFuture<'a, anyhow::Result<Encrypted>> {
        let policy = self.0;
        Box::pin(async move { respond(read, write, first, &info_hashes, policy).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex, split};

    #[test]
    fn rc4_matches_the_known_vectors() {
        for (key, plain, cipher) in [
            (&b"Key"[..], &b"Plaintext"[..], "bbf316e8d940af0ad3"),
            (b"Wiki", b"pedia", "1021bf0420"),
            (b"Secret", b"Attack at dawn", "45a01f645fc35b383552544b9bf5"),
        ] {
            let mut data = plain.to_vec();
            Rc4::raw(key).apply(&mut data);
            let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(hex, cipher);
        }
    }

    #[test]
    fn both_sides_agree_on_the_secret() {
        let (a, b) = (Dh::new(), Dh::new());
        assert_eq!(a.secret(&b.public).unwrap(), b.secret(&a.public).unwrap());
        assert!(a.secret(&[0u8; KEY_LEN]).is_err());
        assert!(a.secret(&to_key(&(prime() - 1u8))).is_err());
    }

    const HASH: [u8; 20] = [7; 20];
    const OTHER: [u8; 20] = [9; 20];

    type Side = (
        Box<dyn tokio::io::AsyncRead + Unpin + Send>,
        Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
    );

    fn pair() -> (Side, Side) {
        let (a, b) = duplex(64 * 1024);
        let (ar, aw) = split(a);
        let (br, bw) = split(b);
        ((Box::new(ar), Box::new(aw)), (Box::new(br), Box::new(bw)))
    }

    /// Sends `data` the way the connection code does: encrypted if there is a cipher.
    async fn send(w: &mut Side, c: &mut Option<Cipher>, data: &[u8]) -> anyhow::Result<()> {
        let mut out = data.to_vec();
        if let Some(c) = c {
            c.encrypt.apply(&mut out);
        }
        w.1.write_all(&out).await?;
        Ok(())
    }

    async fn receive(r: &mut Side, c: &mut Option<Cipher>, len: usize) -> anyhow::Result<Vec<u8>> {
        let mut got = vec![0u8; len];
        r.0.read_exact(&mut got).await?;
        if let Some(c) = c {
            c.decrypt.apply(&mut got);
        }
        Ok(got)
    }

    /// A connects offering `provide`, B answers under `b` and knows `hashes`; then both
    /// send 256 KiB each way at once. Returns whether RC4 was picked, or the first error.
    async fn talk(provide: u32, b: Encryption, hashes: Vec<[u8; 20]>) -> anyhow::Result<bool> {
        let (mut a_side, mut b_side) = pair();
        let ia = b"hello, this is the handshake".to_vec();
        let initiator = tokio::spawn(async move {
            let e = initiate(&mut *a_side.0, &mut *a_side.1, HASH, &ia, provide).await;
            e.map(|e| (e, a_side))
        });
        let responder = tokio::spawn(async move {
            // As librqbit does: the first 20 bytes are read to tell plain from encrypted.
            let mut first = [0u8; 20];
            b_side.0.read_exact(&mut first).await?;
            let e = respond(&mut *b_side.0, &mut *b_side.1, first.to_vec(), &hashes, b).await;
            e.map(|e| (e, b_side))
        });
        let (eb, ea) = (responder.await?, initiator.await?);
        let ((eb, mut b_side), (ea, mut a_side)) = (eb?, ea?);
        assert_eq!(ea.cipher.is_some(), eb.cipher.is_some());
        assert_eq!(eb.info_hash, HASH);
        assert_eq!(eb.leftover, b"hello, this is the handshake");
        assert!(ea.leftover.is_empty());
        let rc4 = ea.cipher.is_some();
        let (mut ca, mut cb) = (ea.cipher, eb.cipher);

        let data: Vec<u8> = (0..256 * 1024u32).map(|i| (i * 7 % 251) as u8).collect();
        // Each side writes, then reads; the pipe holds 64 KiB, so write in pieces.
        for chunk in data.chunks(16 * 1024) {
            send(&mut a_side, &mut ca, chunk).await?;
            assert_eq!(receive(&mut b_side, &mut cb, chunk.len()).await?, chunk);
            send(&mut b_side, &mut cb, chunk).await?;
            assert_eq!(receive(&mut a_side, &mut ca, chunk.len()).await?, chunk);
        }
        Ok(rc4)
    }

    const BOTH: u32 = CRYPTO_RC4 | CRYPTO_PLAIN;

    #[tokio::test]
    async fn required_picks_rc4_allowed_plaintext_when_offered() {
        assert!(
            talk(BOTH, Encryption::Required, vec![OTHER, HASH])
                .await
                .unwrap()
        );
        assert!(
            !talk(BOTH, Encryption::Allowed, vec![OTHER, HASH])
                .await
                .unwrap()
        );
        for b in [Encryption::Allowed, Encryption::Required] {
            assert!(talk(CRYPTO_RC4, b, vec![HASH]).await.unwrap(), "{b:?}");
        }
    }

    #[tokio::test]
    async fn plaintext_only_when_allowed() {
        assert!(
            !talk(CRYPTO_PLAIN, Encryption::Allowed, vec![HASH])
                .await
                .unwrap()
        );
        assert!(
            talk(CRYPTO_PLAIN, Encryption::Required, vec![HASH])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn an_unknown_torrent_is_turned_away() {
        assert!(talk(BOTH, Encryption::Allowed, vec![OTHER]).await.is_err());
    }

    #[tokio::test]
    async fn mse_provides_by_policy() {
        // Required offers RC4 only, so a responder that would take plaintext still gets RC4.
        let (mut a_side, mut b_side) = pair();
        let a = tokio::spawn(async move {
            Mse(Encryption::Required)
                .initiate(&mut *a_side.0, &mut *a_side.1, HASH, vec![])
                .await
                .map(|e| e.cipher.is_some())
        });
        let mut first = [0u8; 20];
        b_side.0.read_exact(&mut first).await.unwrap();
        let b = respond(
            &mut *b_side.0,
            &mut *b_side.1,
            first.to_vec(),
            &[HASH],
            Encryption::Allowed,
        )
        .await
        .unwrap();
        assert!(b.cipher.is_some() && a.await.unwrap().unwrap());
    }
}
