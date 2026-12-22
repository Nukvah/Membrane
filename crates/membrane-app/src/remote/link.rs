//! Linked mode: two Membranes talking over TLS.
//!
//! Every Membrane has an identity: a self-signed certificate and its key, made once and kept
//! in the state folder (`link-cert.der`, `link-key.der`). A Membrane is known to the other by
//! the SHA-256 of that certificate (its fingerprint). Both sides show their certificate
//! (mutual TLS) and check the other's fingerprint themselves; no certificate authority is
//! involved.
//!
//! Pairing, on a connection where neither knows the other yet:
//! 1. The Membrane being controlled (the host) shows a one-time code (`PairingCode`).
//! 2. The controller sends `POST /link/pair {name, a}`: its SPAKE2 message for that code.
//! 3. The host answers `{name, b, mac}`: its SPAKE2 message and a MAC, with the key both
//!    sides now share, over both fingerprints as the host sees them.
//! 4. The controller checks the MAC against the fingerprints *it* sees, then sends
//!    `POST /link/confirm {mac}`, its own MAC; the host checks it and remembers the
//!    controller's fingerprint. The controller remembers the host's.
//!
//! The code never crosses the network, and someone listening learns nothing from the messages
//! that would let them try codes offline. Someone in the middle (with certificates of their
//! own) gets one guess per attempt, and the fingerprints in the MACs then don't match. A
//! code allows `PAIR_ATTEMPTS` attempts and lasts `PAIR_TIME`.
//!
//! After that, every request from a paired controller is let in by its certificate alone.
//!
//! The controller's side is `client_config`, `PairingClient` and `request`, used by
//! `control`.

use std::{
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use aws_lc_rs::{
    digest, hmac,
    rand::{SecureRandom, SystemRandom},
};
use rustls::{
    DigitallySignedStruct, DistinguishedName, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use spake2::{Ed25519Group, Identity as SpakeId, Password, Spake2};

/// A certificate's SHA-256.
pub type Fingerprint = [u8; 32];

/// How long a pairing code can be used.
pub const PAIR_TIME: Duration = Duration::from_secs(5 * 60);
/// Wrong tries before a pairing code stops working.
pub const PAIR_ATTEMPTS: u32 = 3;

const ID_CONTROLLER: &[u8] = b"membrane-controller";
const ID_HOST: &[u8] = b"membrane-host";

/// This Membrane's certificate and key.
pub struct Identity {
    pub cert: CertificateDer<'static>,
    key: Vec<u8>,
    pub fingerprint: Fingerprint,
}

impl Identity {
    /// The one kept in `dir`, or a new one (saved there when `dir` is given).
    pub fn load_or_create(dir: Option<&Path>) -> anyhow::Result<Self> {
        if let Some(dir) = dir
            && let (Ok(cert), Ok(key)) = (
                std::fs::read(dir.join("link-cert.der")),
                std::fs::read(dir.join("link-key.der")),
            )
        {
            return Ok(Self::from_parts(cert, key));
        }
        let key = rcgen::KeyPair::generate()?;
        let mut params = rcgen::CertificateParams::new(vec!["membrane".to_owned()])?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "Membrane");
        let cert = params.self_signed(&key)?;
        let (cert, key) = (cert.der().to_vec(), key.serialize_der());
        if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
            write_private(&dir.join("link-key.der"), &key)?;
            std::fs::write(dir.join("link-cert.der"), &cert)?;
        }
        Ok(Self::from_parts(cert, key))
    }

    fn from_parts(cert: Vec<u8>, key: Vec<u8>) -> Self {
        let fingerprint = fingerprint(&cert);
        Self {
            cert: CertificateDer::from(cert),
            key,
            fingerprint,
        }
    }

    fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))
    }

    /// TLS for the Membrane being controlled: asks every caller for its certificate.
    pub fn server_config(&self) -> anyhow::Result<rustls::ServerConfig> {
        Ok(rustls::ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(Arc::new(AnyCert::new()))
            .with_single_cert(vec![self.cert.clone()], self.key())?)
    }

    /// TLS for a controller: shows our certificate, and accepts the host only if its
    /// fingerprint is `pin` (any, when pairing).
    pub fn client_config(&self, pin: Option<Fingerprint>) -> anyhow::Result<rustls::ClientConfig> {
        let mut verifier = AnyCert::new();
        verifier.pin = pin;
        Ok(rustls::ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_client_auth_cert(vec![self.cert.clone()], self.key())?)
    }
}

/// The key file is readable by its owner only.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(bytes)
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes)
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

pub fn fingerprint(cert: &[u8]) -> Fingerprint {
    let d = digest::digest(&digest::SHA256, cert);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

pub fn hex(fp: &[u8]) -> String {
    fp.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn parse_fingerprint(s: &str) -> Option<Fingerprint> {
    unhex(s)?.try_into().ok()
}

/// Checks the other side's signature (so it holds the certificate's key) and, when pinned,
/// its fingerprint. Which callers are let in is decided per request, by fingerprint.
#[derive(Debug)]
struct AnyCert {
    algs: WebPkiSupportedAlgorithms,
    pin: Option<Fingerprint>,
}

impl AnyCert {
    fn new() -> Self {
        Self {
            algs: rustls::crypto::aws_lc_rs::default_provider().signature_verification_algorithms,
            pin: None,
        }
    }
}

impl ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.pin {
            Some(pin) if pin != fingerprint(end_entity) => Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            )),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(
            rustls::PeerIncompatible::Tls13RequiredForQuic,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

impl ClientCertVerifier for AnyCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(
            rustls::PeerIncompatible::Tls13RequiredForQuic,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

// ---- Pairing ----

/// Letters and digits that can't be mistaken for each other (no 0, O, 1, I).
const CODE_CHARS: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// A new code: 8 characters, about 40 bits.
pub fn new_code() -> String {
    let mut raw = [0u8; 8];
    SystemRandom::new().fill(&mut raw).expect("system random");
    raw.iter()
        .map(|b| CODE_CHARS[(*b as usize) % CODE_CHARS.len()] as char)
        .collect()
}

/// "K7QP9XM2" as shown: "K7QP-9XM2".
pub fn show_code(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

/// A code as typed: case, spaces and dashes don't matter.
pub fn normalize_code(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// The code being shown on the Membrane being controlled.
pub struct PairingCode {
    pub code: String,
    pub until: Instant,
    pub attempts_left: u32,
    /// After step 3: who answered, under which name, and the key, until they confirm.
    pending: Option<(Fingerprint, String, Vec<u8>)>,
}

impl PairingCode {
    pub fn new(now: Instant) -> Self {
        Self {
            code: new_code(),
            until: now + PAIR_TIME,
            attempts_left: PAIR_ATTEMPTS,
            pending: None,
        }
    }

    pub fn usable(&self, now: Instant) -> bool {
        now < self.until && self.attempts_left > 0
    }

    /// Step 3, on the host: our SPAKE2 message and MAC for the controller's message `a`.
    /// Each answer uses up an attempt: with the MAC, a caller can check one guess of the code.
    pub fn answer(
        &mut self,
        host: Fingerprint,
        caller: Fingerprint,
        name: String,
        a: &[u8],
    ) -> Option<(Vec<u8>, Vec<u8>)> {
        self.attempts_left = self.attempts_left.saturating_sub(1);
        let (s, b) = Spake2::<Ed25519Group>::start_b(
            &Password::new(self.code.as_bytes()),
            &SpakeId::new(ID_CONTROLLER),
            &SpakeId::new(ID_HOST),
        );
        let key = s.finish(a).ok()?;
        let mac = mac(&key, ID_HOST, &host, &caller);
        self.pending = Some((caller, name, key));
        Some((b, mac))
    }

    /// Step 4, on the host: the controller's MAC. The name and fingerprint to remember
    /// when it is right.
    pub fn confirm(
        &mut self,
        host: Fingerprint,
        caller: Fingerprint,
        their_mac: &[u8],
    ) -> Option<(String, Fingerprint)> {
        let (fp, name, key) = self.pending.take()?;
        (fp == caller && check_mac(&key, ID_CONTROLLER, &host, &caller, their_mac))
            .then_some((name, fp))
    }
}

/// The controller's side of pairing.
pub struct PairingClient {
    state: Spake2<Ed25519Group>,
    /// The message to send in step 2.
    pub a: Vec<u8>,
}

impl PairingClient {
    pub fn start(code: &str) -> Self {
        let (state, a) = Spake2::<Ed25519Group>::start_a(
            &Password::new(normalize_code(code).as_bytes()),
            &SpakeId::new(ID_CONTROLLER),
            &SpakeId::new(ID_HOST),
        );
        Self { state, a }
    }

    /// Step 4: checks the host's answer against the fingerprints this side sees, and gives
    /// the MAC to confirm with. `None`: the code was wrong, or someone is in the middle.
    pub fn finish(
        self,
        host: Fingerprint,
        me: Fingerprint,
        b: &[u8],
        host_mac: &[u8],
    ) -> Option<Vec<u8>> {
        let key = self.state.finish(b).ok()?;
        check_mac(&key, ID_HOST, &host, &me, host_mac).then(|| mac(&key, ID_CONTROLLER, &host, &me))
    }
}

fn mac(key: &[u8], role: &[u8], host: &Fingerprint, controller: &Fingerprint) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut ctx = hmac::Context::with_key(&k);
    ctx.update(role);
    ctx.update(host);
    ctx.update(controller);
    ctx.sign().as_ref().to_vec()
}

fn check_mac(
    key: &[u8],
    role: &[u8],
    host: &Fingerprint,
    controller: &Fingerprint,
    theirs: &[u8],
) -> bool {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut msg = Vec::with_capacity(role.len() + 64);
    msg.extend_from_slice(role);
    msg.extend_from_slice(host);
    msg.extend_from_slice(controller);
    hmac::verify(&k, &msg, theirs).is_ok()
}

// ---- Talking to another Membrane ----

/// The largest answer read: a list of 100,000 torrents. When pairing, it isn't known yet
/// who answers.
const MAX_REPLY: usize = 64 << 20;

/// One answer from another Membrane.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: bytes::Bytes,
    /// The other side's certificate fingerprint.
    pub peer: Fingerprint,
}

/// Sends one request to the Membrane at `addr` over TLS, as `me`. `pin`: the fingerprint
/// it must have (`None` only for pairing).
pub async fn request(
    me: &Identity,
    addr: SocketAddr,
    pin: Option<Fingerprint>,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> anyhow::Result<Reply> {
    let body = body.map(|v| v.to_string()).unwrap_or_default();
    send(
        me,
        addr,
        pin,
        method,
        path,
        "application/json",
        bytes::Bytes::from(body),
    )
    .await
}

/// `POST` of a .torrent file.
pub async fn request_bytes(
    me: &Identity,
    addr: SocketAddr,
    pin: Option<Fingerprint>,
    path: &str,
    body: bytes::Bytes,
) -> anyhow::Result<Reply> {
    send(
        me,
        addr,
        pin,
        "POST",
        path,
        "application/x-bittorrent",
        body,
    )
    .await
}

async fn send(
    me: &Identity,
    addr: SocketAddr,
    pin: Option<Fingerprint>,
    method: &str,
    path: &str,
    content_type: &str,
    body: bytes::Bytes,
) -> anyhow::Result<Reply> {
    use http_body_util::BodyExt;
    let config = Arc::new(me.client_config(pin)?);
    let tcp = tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(addr))
        .await??;
    let tls = tokio::time::timeout(
        Duration::from_secs(10),
        tokio_rustls::TlsConnector::from(config)
            .connect(ServerName::try_from("membrane")?.to_owned(), tcp),
    )
    .await??;
    let peer = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| fingerprint(c))
        .ok_or_else(|| anyhow::anyhow!("no certificate"))?;
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tls)).await?;
    tokio::spawn(conn);
    let req = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("host", "membrane")
        .header("x-membrane", "1")
        .header("content-type", content_type)
        .body(http_body_util::Full::new(body))?;
    let res = tokio::time::timeout(Duration::from_secs(15), sender.send_request(req)).await??;
    let status = res.status().as_u16();
    let body = http_body_util::Limited::new(res.into_body(), MAX_REPLY).collect();
    let body = tokio::time::timeout(Duration::from_secs(30), body)
        .await?
        .map_err(|e| anyhow::anyhow!(e))?
        .to_bytes();
    Ok(Reply { status, body, peer })
}

/// This computer's name, as other Membranes see it by default.
pub fn system_name() -> String {
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").ok();
    #[cfg(unix)]
    let name = {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer is valid for its length; the name ends with a NUL or fills it.
        let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
        ok.then(|| {
            let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[..end]).into_owned()
        })
    };
    #[cfg(not(any(windows, unix)))]
    let name: Option<String> = None;
    name.filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "This computer".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_with_the_right_code() {
        let host = [1u8; 32];
        let ctl = [2u8; 32];
        let mut code = PairingCode::new(Instant::now());
        let typed = show_code(&code.code).to_lowercase();
        let client = PairingClient::start(&typed);
        let (b, host_mac) = code
            .answer(host, ctl, "Mirelle's laptop".into(), &client.a)
            .unwrap();
        let my_mac = client
            .finish(host, ctl, &b, &host_mac)
            .expect("host proved the code");
        assert_eq!(
            code.confirm(host, ctl, &my_mac),
            Some(("Mirelle's laptop".into(), ctl))
        );
    }

    #[test]
    fn wrong_code_or_someone_in_the_middle() {
        let host = [1u8; 32];
        let ctl = [2u8; 32];
        let mut code = PairingCode::new(Instant::now());
        // Wrong code: the controller sees a MAC it can't check.
        let client = PairingClient::start("AAAAAAAA");
        let (b, host_mac) = code.answer(host, ctl, "x".into(), &client.a).unwrap();
        assert!(client.finish(host, ctl, &b, &host_mac).is_none());
        // And a confirmation made up without the key costs an attempt.
        assert!(code.confirm(host, ctl, &[0u8; 32]).is_none());
        assert_eq!(code.attempts_left, PAIR_ATTEMPTS - 1);

        // Right code, but the host's certificate isn't the one the controller sees.
        let client = PairingClient::start(&code.code.clone());
        let (b, host_mac) = code.answer(host, ctl, "x".into(), &client.a).unwrap();
        assert!(client.finish([9u8; 32], ctl, &b, &host_mac).is_none());

        // Asking without ever confirming still uses the attempts up.
        let client = PairingClient::start("BBBBBBBB");
        assert!(code.answer(host, ctl, "x".into(), &client.a).is_some());
        assert!(!code.usable(Instant::now()));
    }

    #[test]
    fn codes() {
        let c = new_code();
        assert_eq!(c.len(), 8);
        assert!(c.bytes().all(|b| CODE_CHARS.contains(&b)));
        assert_eq!(normalize_code(" k7qp-9xm2 "), "K7QP9XM2");
        assert_eq!(show_code("K7QP9XM2"), "K7QP-9XM2");
        let mut p = PairingCode::new(Instant::now());
        assert!(p.usable(Instant::now()));
        assert!(!p.usable(Instant::now() + PAIR_TIME));
        p.attempts_left = 0;
        assert!(!p.usable(Instant::now()));
    }

    #[test]
    fn identity_is_kept() {
        let dir = std::env::temp_dir().join(format!("membrane-link-{}", std::process::id()));
        let a = Identity::load_or_create(Some(&dir)).unwrap();
        let b = Identity::load_or_create(Some(&dir)).unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
        let c = Identity::load_or_create(None).unwrap();
        assert_ne!(a.fingerprint, c.fingerprint);
        let _ = std::fs::remove_dir_all(dir);
    }
}
