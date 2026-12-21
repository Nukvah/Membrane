//! One peer connection from start to end.
//!
//! 1. Outgoing: dial, then the encrypted handshake if the Encryption setting asks for one
//!    (see [`super::mse`]), and the BitTorrent handshake. Incoming: the session has read the
//!    peer's handshake already ([`super::accept`]); ours answers it.
//! 2. What we have (bitfield, "have all" or "have none") and our extended handshake.
//! 3. A reader that hands every message to the torrent ([`WireHandler`]) and a writer that
//!    sends what the torrent asks for, side by side until either ends. Buffers come from
//!    the shared pool (see [`super::bufpool`]).

use std::{
    collections::VecDeque,
    net::SocketAddr,
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, mpsc};
use tracing::{Instrument, trace, trace_span};

use super::bufpool::PooledBuf;
use super::crypto::{DecryptRead, EncryptWrite, Encryption};
use super::msg::{
    ExtendedHandshake, ExtendedMessage, HANDSHAKE_LEN, Handshake, Hashes, Message,
    PeerExtendedMessageIds, piece_preamble,
};
use super::reader::MsgReader;
use super::{
    Accepted, BoxAsyncReadVectored, BoxAsyncWrite, ConnectionKind, Error, PeerConnectionOptions,
    Result, WireConnect, WireCrypto, WireHandler, WirePeerInfo, WriterRequest, client, mse,
    with_timeout,
};
use crate::meta::{ChunkInfo, Id20, ValidPieceIndex};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Between keep-alives on a quiet TCP connection: half of BEP 3's two minutes, as some
/// clients close a connection quiet for that long (and with choking, quiet is normal).
const TCP_KEEP_ALIVE: Duration = Duration::from_secs(60);
/// Between keep-alives on a quiet uTP connection: a home router forgets a quiet UDP flow
/// after 30 s or so, and then drops what the peer sends us.
const UTP_KEEP_ALIVE: Duration = Duration::from_secs(20);

type Outgoing = mpsc::UnboundedReceiver<WriterRequest>;
type Haves = broadcast::Receiver<ValidPieceIndex>;

/// Our handshake: extension protocol (BEP 10), fast extension (BEP 6) and, for a v2 or
/// hybrid torrent, v2 (BEP 52).
fn our_handshake(info_hash: Id20, peer_id: Id20, v2: bool) -> [u8; HANDSHAKE_LEN] {
    let mut h = Handshake::new(info_hash, peer_id);
    h.reserved |= Handshake::FAST;
    if v2 {
        h.reserved |= Handshake::V2;
    }
    let mut buf = [0u8; HANDSHAKE_LEN];
    let _ = h.serialize_unchecked_len(&mut buf);
    buf
}

pub(super) struct Conn<'a> {
    pub handler: &'a dyn WireHandler,
    pub addr: SocketAddr,
    pub info_hash: Id20,
    pub peer_id: Id20,
    pub options: PeerConnectionOptions,
    pub encryption: Encryption,
}

/// A connection past both BitTorrent handshakes.
struct Open {
    kind: ConnectionKind,
    peer: Handshake,
    crypto: WireCrypto,
    reader: MsgReader,
    read: BoxAsyncReadVectored,
    write: BoxAsyncWrite,
}

impl Conn<'_> {
    fn rw_timeout(&self) -> Duration {
        self.options
            .read_write_timeout
            .unwrap_or(READ_WRITE_TIMEOUT)
    }

    fn connect_timeout(&self) -> Duration {
        self.options.connect_timeout.unwrap_or(CONNECT_TIMEOUT)
    }

    fn keep_alive(&self, kind: ConnectionKind) -> Duration {
        self.options.keep_alive_interval.unwrap_or(match kind {
            ConnectionKind::Tcp => TCP_KEEP_ALIVE,
            ConnectionKind::Utp => UTP_KEEP_ALIVE,
        })
    }

    /// The peer's handshake is for our torrent and isn't our own.
    fn check(&self, h: &Handshake) -> Result<()> {
        if h.info_hash != self.info_hash {
            return Err(Error::WrongInfoHash);
        }
        if h.peer_id == self.peer_id {
            return Err(Error::ConnectingToOurselves);
        }
        Ok(())
    }

    /// Runs a connection the peer made, whose handshake the session has read.
    pub async fn incoming(
        &self,
        outgoing: Outgoing,
        kind: ConnectionKind,
        mut accepted: Accepted,
        haves: Haves,
    ) -> Result<()> {
        self.check(&accepted.handshake)?;
        let ours = our_handshake(self.info_hash, self.peer_id, self.options.v2);
        with_timeout("writing handshake", self.rw_timeout(), async {
            accepted
                .writer
                .write_all(&ours)
                .await
                .map_err(Error::WriteHandshake)
        })
        .await?;
        let open = Open {
            kind,
            peer: accepted.handshake,
            crypto: accepted.crypto,
            reader: MsgReader::with_leftover(&accepted.leftover)?,
            read: accepted.reader,
            write: accepted.writer,
        };
        self.run(open, outgoing, haves).await
    }

    /// Dials the peer and runs the connection.
    pub async fn outgoing(
        &self,
        connector: &dyn WireConnect,
        outgoing: Outgoing,
        haves: Haves,
    ) -> Result<()> {
        // Held until the handshake is done, so another torrent's dial to this address
        // waits (see `net::connect::DialTurns`).
        let turn = connector.turn(self.addr).await;
        let started = Instant::now();
        let (kind, read, write, answer) = with_timeout(
            "connecting",
            self.connect_timeout(),
            connector.connect_or_answer(self.addr),
        )
        .await?;
        self.handler.on_connected(started.elapsed());
        if answer {
            // A punched connection the peer dialed: it speaks first, and we answer as we
            // would any incoming peer.
            let accepted = super::accept(
                self.encryption,
                read,
                write,
                vec![self.info_hash],
                self.rw_timeout(),
            )
            .await
            .map_err(Error::Anyhow)?;
            drop(turn);
            return self.incoming(outgoing, kind, accepted, haves).await;
        }
        async {
            let open = self.dial_handshake(connector, kind, read, write).await;
            drop(turn);
            self.run(open?, outgoing, haves).await
        }
        .instrument(trace_span!("", %kind))
        .await
    }

    /// Our handshake first, encrypted unless Encryption is off (it then travels inside the
    /// encrypted one), and the peer's answer. With Encryption "allowed", a peer that fails
    /// the encrypted handshake is dialed again in plaintext.
    async fn dial_handshake(
        &self,
        connector: &dyn WireConnect,
        kind: ConnectionKind,
        mut read: BoxAsyncReadVectored,
        mut write: BoxAsyncWrite,
    ) -> Result<Open> {
        let rw = self.rw_timeout();
        let ours = our_handshake(self.info_hash, self.peer_id, self.options.v2);
        let mut crypto = WireCrypto::Plain;
        let mut first = Vec::new();
        let mut sent = false;
        if self.encryption != Encryption::Off {
            let tried = with_timeout("encrypted handshake", rw, async {
                mse::initiate(
                    &mut read,
                    &mut write,
                    self.info_hash.0,
                    &ours,
                    mse::provide(self.encryption),
                )
                .await
                .map_err(Error::Anyhow)
            })
            .await;
            match tried {
                Ok(done) => {
                    crypto = WireCrypto::Handshake;
                    if let Some(c) = done.cipher {
                        crypto = WireCrypto::Rc4;
                        read = Box::new(DecryptRead::new(read, c.decrypt));
                        write = Box::new(EncryptWrite::new(write, c.encrypt));
                    }
                    first = done.leftover;
                    sent = true;
                }
                Err(e) if self.encryption == Encryption::Allowed => {
                    trace!("encrypted handshake failed, dialing again in plaintext: {e:#}");
                    (_, read, write) = with_timeout(
                        "connecting",
                        self.connect_timeout(),
                        connector.connect(self.addr),
                    )
                    .await?;
                }
                Err(e) => return Err(e),
            }
        }
        if !sent {
            with_timeout("writing handshake", rw, async {
                write.write_all(&ours).await.map_err(Error::WriteHandshake)
            })
            .await?;
        }
        let mut reader = MsgReader::new();
        let peer = reader.read_handshake(&mut read, &first, rw).await?;
        trace!(peer_id = ?peer.peer_id, "connected");
        self.check(&peer)?;
        Ok(Open {
            kind,
            peer,
            crypto,
            reader,
            read,
            write,
        })
    }

    async fn run(&self, open: Open, mut outgoing: Outgoing, mut haves: Haves) -> Result<()> {
        let Open {
            kind,
            peer,
            crypto,
            mut reader,
            mut read,
            mut write,
        } = open;
        let rw = self.rw_timeout();
        let extended = peer.supports_extended();
        let fast = peer.supports_fast();
        let client = client::from_peer_id(&peer.peer_id.0);
        self.handler
            .on_handshake(peer, kind)
            .map_err(Error::Anyhow)?;
        self.handler.peer_info(WirePeerInfo { client, crypto });

        self.send_what_we_have(&mut write, fast).await?;
        if extended {
            self.send_extended_handshake(&mut write).await?;
        }

        // The ids the peer gave extended messages, once its extended handshake came.
        let peer_ids = Mutex::new(PeerExtendedMessageIds::default());
        let peer_ids = &peer_ids;

        let writing = async {
            let keep_alive = self.keep_alive(kind);
            let mut outbox = Outbox::default();
            let mut haves_open = true;
            loop {
                while let Ok(req) = outgoing.try_recv() {
                    outbox.push(req);
                }
                // New pieces too, so a busy upload doesn't hold them back (or let the
                // broadcast run past them).
                while haves_open {
                    match haves.try_recv() {
                        Ok(piece) => self.push_have(&mut outbox, piece),
                        Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                        Err(broadcast::error::TryRecvError::Empty) => break,
                        Err(broadcast::error::TryRecvError::Closed) => haves_open = false,
                    }
                }
                let req = match outbox.next() {
                    Some(req) => req,
                    None => tokio::select! {
                        r = haves.recv(), if haves_open => {
                            match r {
                                Ok(piece) => self.push_have(&mut outbox, piece),
                                Err(broadcast::error::RecvError::Lagged(_)) => {}
                                Err(broadcast::error::RecvError::Closed) => haves_open = false,
                            }
                            continue;
                        }
                        r = tokio::time::timeout(keep_alive, outgoing.recv()) => match r {
                            Ok(Some(req)) => req,
                            Ok(None) => return Err(Error::TorrentIsNotLive),
                            Err(_) => WriterRequest::Message(Message::KeepAlive),
                        },
                    },
                };
                tokio::task::yield_now().await;
                let ids = *peer_ids.lock();
                self.send(&mut write, req, ids).await?;
            }
        };

        let reading = async {
            loop {
                let quiet_ok = || !self.handler.awaiting_data();
                let msg = reader.read_message(&mut read, rw, quiet_ok).await?;
                trace!("received: {msg:?}");
                tokio::task::yield_now().await;
                match msg {
                    Message::Extended(ExtendedMessage::Handshake(h)) => {
                        *peer_ids.lock() = h.peer_extended_messages();
                        // The name it gives itself beats the one guessed from its peer id.
                        if let Some(name) = h.v.and_then(client::from_handshake) {
                            self.handler.peer_info(WirePeerInfo {
                                client: Some(name),
                                crypto,
                            });
                        }
                        self.handler
                            .on_extended_handshake(&h)
                            .map_err(Error::Anyhow)?;
                    }
                    msg => self
                        .handler
                        .on_received_message(msg)
                        .await
                        .map_err(Error::Anyhow)?,
                }
            }
        };

        let (side, r): (&str, Result<()>) = tokio::select! {
            r = reading => ("reader", r),
            r = writing => ("writer", r),
        };
        if let Err(e) = &r {
            trace!("{side} ended: {e:#}");
        }
        r
    }

    fn push_have(&self, outbox: &mut Outbox, piece: ValidPieceIndex) {
        if self.handler.should_transmit_have(piece) {
            outbox.push(WriterRequest::Message(Message::Have(piece.get())));
        }
    }

    /// What we have: the bitfield, or with the fast extension "have all" or "have none"
    /// (then one of the three must come first). Without it, nothing when we have nothing.
    async fn send_what_we_have(&self, write: &mut BoxAsyncWrite, fast: bool) -> Result<()> {
        let mut buf = PooledBuf::take();
        let none = &PeerExtendedMessageIds::default;
        let len = if fast && self.handler.have_all() {
            Message::HaveAll.serialize(&mut *buf, none)?
        } else if self.handler.should_send_bitfield() {
            self.handler
                .serialize_bitfield_message_to_buf(&mut *buf)
                .map_err(Error::Anyhow)?
        } else if fast {
            Message::HaveNone.serialize(&mut *buf, none)?
        } else {
            return Ok(());
        };
        self.write(write, "writing bitfield", &buf[..len]).await
    }

    async fn send_extended_handshake(&self, write: &mut BoxAsyncWrite) -> Result<()> {
        let mut ours = ExtendedHandshake::new();
        ours.v = Some(self.handler.client_name_and_version().as_bytes());
        ours.yourip = Some(self.addr.ip());
        self.handler
            .update_my_extended_handshake(&mut ours)
            .map_err(Error::Anyhow)?;
        trace!("sending extended handshake: {ours:?}");
        let mut buf = PooledBuf::take();
        let len = Message::Extended(ExtendedMessage::Handshake(ours))
            .serialize(&mut *buf, &PeerExtendedMessageIds::default)?;
        self.write(write, "writing extended handshake", &buf[..len])
            .await
    }

    /// Sends one request. A block is read from disk straight behind its piece header.
    async fn send(
        &self,
        write: &mut BoxAsyncWrite,
        req: WriterRequest,
        ids: PeerExtendedMessageIds,
    ) -> Result<()> {
        trace!("sending: {req:?}");
        let ids = &move || ids;
        let mut buf = PooledBuf::take();
        let answered = req.answer_cost();
        let (len, block) = match req {
            WriterRequest::Message(msg) => (msg.serialize(&mut *buf, ids)?, None),
            WriterRequest::UtMetadata(m) => (
                Message::Extended(ExtendedMessage::MetadataOut(&m)).serialize(&mut *buf, ids)?,
                None,
            ),
            WriterRequest::Hashes(q, hashes) => (
                Message::Hashes(Hashes::from_data(q, &hashes)).serialize(&mut *buf, ids)?,
                None,
            ),
            WriterRequest::UtPex(p) => (
                Message::Extended(ExtendedMessage::PexOut(&p)).serialize(&mut *buf, ids)?,
                None,
            ),
            WriterRequest::ReadChunkRequest(chunk) => {
                let at =
                    piece_preamble(chunk.piece_index.get(), chunk.offset, chunk.size, &mut *buf);
                let len = at + chunk.size as usize;
                self.handler
                    .read_chunk(&chunk, &mut buf[at..len])
                    .await
                    .map_err(Error::ReadChunk)?;
                (len, Some(chunk))
            }
            WriterRequest::Disconnect(Ok(())) => return Err(Error::Disconnect),
            WriterRequest::Disconnect(Err(e)) => return Err(Error::DisconnectWithSource(e)),
        };
        self.write(write, "writing", &buf[..len]).await?;
        if answered > 0 {
            self.handler.on_answered(answered);
        }
        if let Some(chunk) = block {
            self.handler.on_uploaded_bytes(chunk.size);
            self.handler.on_block_sent(&chunk);
        }
        Ok(())
    }

    async fn write(
        &self,
        write: &mut BoxAsyncWrite,
        what: &'static str,
        bytes: &[u8],
    ) -> Result<()> {
        with_timeout(what, self.rw_timeout(), async {
            write.write_all(bytes).await.map_err(Error::Write)
        })
        .await
    }
}

/// What waits to be sent. Small messages ("request", "have", "interested"…) go before
/// blocks: a request stuck behind uploads costs download time. "choke" and "unchoke" wait
/// for the blocks queued before them, as in one queue: a peer keeps the blocks of a piece
/// it was getting.
#[derive(Default)]
struct Outbox {
    small: VecDeque<WriterRequest>,
    blocks: VecDeque<ChunkInfo>,
}

impl Outbox {
    fn push(&mut self, req: WriterRequest) {
        match req {
            WriterRequest::ReadChunkRequest(c) => self.blocks.push_back(c),
            other => self.small.push_back(other),
        }
    }

    fn next(&mut self) -> Option<WriterRequest> {
        let is_choke = |r: &WriterRequest| {
            matches!(r, WriterRequest::Message(Message::Choke | Message::Unchoke))
        };
        if let Some(i) = self.small.iter().position(|r| !is_choke(r)) {
            return self.small.remove(i);
        }
        if let Some(c) = self.blocks.pop_front() {
            return Some(WriterRequest::ReadChunkRequest(c));
        }
        self.small.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(piece: u32) -> WriterRequest {
        let lengths = crate::meta::Lengths::new(1 << 20, 16384).unwrap();
        let index = lengths.validate_piece_index(piece).unwrap();
        WriterRequest::ReadChunkRequest(lengths.iter_chunk_infos(index).next().unwrap())
    }

    fn name(r: &WriterRequest) -> String {
        match r {
            WriterRequest::ReadChunkRequest(c) => format!("block{}", c.piece_index.get()),
            WriterRequest::Message(Message::Have(n)) => format!("have{n}"),
            WriterRequest::Message(Message::Choke) => "choke".into(),
            WriterRequest::Message(Message::Unchoke) => "unchoke".into(),
            WriterRequest::Message(Message::Interested) => "interested".into(),
            other => format!("{other:?}"),
        }
    }

    fn drain(o: &mut Outbox) -> Vec<String> {
        std::iter::from_fn(|| o.next()).map(|r| name(&r)).collect()
    }

    #[test]
    fn small_messages_go_before_blocks() {
        let mut o = Outbox::default();
        o.push(block(1));
        o.push(block(2));
        o.push(WriterRequest::Message(Message::Have(5)));
        o.push(WriterRequest::Message(Message::Interested));
        assert_eq!(drain(&mut o), ["have5", "interested", "block1", "block2"]);
    }

    #[test]
    fn choke_waits_for_the_blocks_before_it() {
        let mut o = Outbox::default();
        o.push(block(1));
        o.push(WriterRequest::Message(Message::Choke));
        o.push(WriterRequest::Message(Message::Have(5)));
        o.push(block(2));
        assert_eq!(drain(&mut o), ["have5", "block1", "block2", "choke"]);
    }

    #[test]
    fn choke_then_unchoke_keep_their_order() {
        let mut o = Outbox::default();
        o.push(WriterRequest::Message(Message::Choke));
        o.push(WriterRequest::Message(Message::Unchoke));
        assert_eq!(drain(&mut o), ["choke", "unchoke"]);
    }
}
