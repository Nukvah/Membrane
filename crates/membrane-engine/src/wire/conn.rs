//! One peer connection, from connecting to its end, from librqbit's
//! `peer_connection.rs`: the encrypted handshake if any (see [`super::mse`]), the
//! BitTorrent handshake and extension handshake, then a reader that hands each message to
//! the torrent ([`WireHandler`]) and a writer that sends what the torrent asks for, with
//! keep-alives and timeouts. Buffers come from the shared pool (see [`super::bufpool`]).

use std::{
    collections::VecDeque,
    net::SocketAddr,
    time::{Duration, Instant},
};

use super::msg::{
    ExtendedHandshake, ExtendedMessage, Handshake, Message, PeerExtendedMessageIds, piece_preamble,
};
use crate::meta::{ChunkInfo, Id20, ValidPieceIndex, describe_peer_id};
use crate::wire::{
    Accepted, BoxAsyncReadVectored, BoxAsyncWrite, ConnectionKind, PeerConnectionOptions,
    WireConnect, WireCrypto, WireHandler, WirePeerInfo, WriterRequest,
};
use crate::wire::{Error, Result};
use futures::TryFutureExt;
use parking_lot::RwLock;
use tokio::time::timeout;
use tracing::{Instrument, debug, trace, trace_span};

use super::{
    bufpool::PooledBuf,
    client,
    crypto::{DecryptRead, EncryptWrite, Encryption},
    mse,
    read_buf::ReadBuf,
    with_timeout,
};

/// Our handshake: extension protocol (BEP 10) and fast extension (BEP 6).
fn my_handshake(info_hash: Id20, peer_id: Id20) -> Handshake {
    let mut h = Handshake::new(info_hash, peer_id);
    h.reserved |= Handshake::FAST;
    h
}

/// Room for our handshake (68 bytes).
const HANDSHAKE_BUF: usize = 128;

pub(super) struct PeerConnection<'a> {
    pub handler: &'a dyn WireHandler,
    pub addr: SocketAddr,
    pub info_hash: Id20,
    pub peer_id: Id20,
    pub options: PeerConnectionOptions,
    pub encryption: Encryption,
}

/// Between keep-alives on a quiet uTP connection.
const UTP_KEEP_ALIVE: Duration = Duration::from_secs(20);

struct ManagePeerArgs {
    kind: ConnectionKind,
    handshake_supports_extended: bool,
    /// Both handshakes offer the fast extension (BEP 6).
    fast: bool,
    /// For the Peers tab: the client from the peer id, and the encryption.
    info: WirePeerInfo,
    read_buf: ReadBuf,
    read: BoxAsyncReadVectored,
    write: BoxAsyncWrite,
    outgoing_chan: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
    have_broadcast: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
}

impl PeerConnection<'_> {
    // By the time this is called:
    // read_buf should start with valuable data. The handshake should be removed from it.
    pub async fn manage_peer_incoming(
        &self,
        outgoing_chan: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
        kind: ConnectionKind,
        mut incoming: Accepted,
        have_broadcast: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> Result<()> {
        use tokio::io::AsyncWriteExt;

        let rwtimeout = self
            .options
            .read_write_timeout
            .unwrap_or_else(|| Duration::from_secs(10));

        if incoming.handshake.info_hash != self.info_hash {
            return Err(Error::WrongInfoHash);
        }

        if incoming.handshake.peer_id == self.peer_id {
            return Err(Error::ConnectingToOurselves);
        }

        trace!(
            "incoming connection: id={:?}",
            describe_peer_id(&incoming.handshake.peer_id)
        );

        let mut write_buf = [0u8; HANDSHAKE_BUF];
        let my_handshake = my_handshake(self.info_hash, self.peer_id);
        let hlen = my_handshake.serialize_unchecked_len(&mut write_buf);
        with_timeout(
            "writing handshake",
            rwtimeout,
            incoming
                .writer
                .write_all(&write_buf[..hlen])
                .map_err(Error::WriteHandshake),
        )
        .await?;

        // What the peer supports is in the peer's handshake, not in ours.
        let handshake_supports_extended = incoming.handshake.supports_extended();
        let fast = incoming.handshake.supports_fast();
        let info = WirePeerInfo {
            client: client::from_peer_id(&incoming.handshake.peer_id.0),
            crypto: incoming.crypto,
        };

        self.handler
            .on_handshake(incoming.handshake, kind)
            .map_err(Error::Anyhow)?;

        self.manage_peer(ManagePeerArgs {
            kind,
            handshake_supports_extended,
            fast,
            info,
            read_buf: ReadBuf::with_leftover(&incoming.leftover)?,
            read: incoming.reader,
            write: incoming.writer,
            outgoing_chan,
            have_broadcast,
        })
        .await
    }

    pub async fn manage_peer_outgoing(
        &self,
        connector: &dyn WireConnect,
        outgoing_chan: tokio::sync::mpsc::UnboundedReceiver<WriterRequest>,
        have_broadcast: tokio::sync::broadcast::Receiver<ValidPieceIndex>,
    ) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let rwtimeout = self
            .options
            .read_write_timeout
            .unwrap_or_else(|| Duration::from_secs(10));

        let connect_timeout = self
            .options
            .connect_timeout
            .unwrap_or_else(|| Duration::from_secs(10));

        let now = Instant::now();
        let (ckind, mut read, mut write, answer) = with_timeout(
            "connecting",
            connect_timeout,
            connector.connect_or_answer(self.addr),
        )
        .await?;
        if answer {
            // A punched connection the peer dialed: it speaks first, we answer as to any
            // incoming peer (encrypted or not, by its choice and our policy).
            self.handler.on_connected(now.elapsed());
            let accepted = super::accept(
                self.encryption,
                read,
                write,
                vec![self.info_hash],
                rwtimeout,
            )
            .await
            .map_err(Error::Anyhow)?;
            return self
                .manage_peer_incoming(outgoing_chan, ckind, accepted, have_broadcast)
                .await;
        }

        async move {
            self.handler.on_connected(now.elapsed());

            let mut write_buf = [0u8; HANDSHAKE_BUF];
            let handshake = my_handshake(self.info_hash, self.peer_id);
            let hsz = handshake.serialize_unchecked_len(&mut write_buf);

            // Encrypted first unless Encryption is off; with it allowed, a peer that doesn't
            // answer the encrypted handshake is tried again in plaintext. Our handshake
            // travels inside the encrypted one.
            let mut sent = false;
            let mut first = Vec::new();
            let mut crypto = WireCrypto::Plain;
            let policy = self.encryption;
            if policy != Encryption::Off {
                let tried = with_timeout("encrypted handshake", rwtimeout, async {
                    mse::initiate(
                        &mut read,
                        &mut write,
                        self.info_hash.0,
                        &write_buf[..hsz],
                        mse::provide(policy),
                    )
                    .await
                    .map_err(Error::Anyhow)
                })
                .await;
                match tried {
                    Ok(enc) => {
                        crypto = WireCrypto::Handshake;
                        if let Some(c) = enc.cipher {
                            crypto = WireCrypto::Rc4;
                            read = Box::new(DecryptRead::new(read, c.decrypt));
                            write = Box::new(EncryptWrite::new(write, c.encrypt));
                        }
                        first = enc.leftover;
                        sent = true;
                    }
                    Err(e) if policy == Encryption::Allowed => {
                        trace!("encrypted handshake failed, trying plaintext: {e:#}");
                        (_, read, write) = with_timeout(
                            "connecting",
                            connect_timeout,
                            connector.connect(self.addr),
                        )
                        .await?;
                    }
                    Err(e) => return Err(e),
                }
            }
            if !sent {
                with_timeout(
                    "writing",
                    rwtimeout,
                    write
                        .write_all(&write_buf[..hsz])
                        .map_err(Error::WriteHandshake),
                )
                .await?;
            }

            let mut read_buf = ReadBuf::new();
            let h = read_buf
                .read_handshake(&mut read, &first, rwtimeout)
                .await?;
            let handshake_supports_extended = h.supports_extended();
            let fast = h.supports_fast();
            let info = WirePeerInfo {
                client: client::from_peer_id(&h.peer_id.0),
                crypto,
            };
            trace!(
                peer_id=?h.peer_id,
                decoded_id=?describe_peer_id(&h.peer_id),
                "connected",
            );
            if h.info_hash != self.info_hash {
                return Err(Error::WrongInfoHash);
            }

            if h.peer_id == self.peer_id {
                return Err(Error::ConnectingToOurselves);
            }

            self.handler.on_handshake(h, ckind).map_err(Error::Anyhow)?;

            self.manage_peer(ManagePeerArgs {
                kind: ckind,
                handshake_supports_extended,
                fast,
                info,
                read_buf,
                read,
                write,
                outgoing_chan,
                have_broadcast,
            })
            .await
        }
        .instrument(trace_span!("", kind=%ckind))
        .await
    }

    async fn manage_peer(&self, args: ManagePeerArgs) -> Result<()> {
        let ManagePeerArgs {
            kind,
            handshake_supports_extended,
            fast,
            info,
            mut read_buf,
            mut read,
            mut write,
            mut outgoing_chan,
            mut have_broadcast,
        } = args;

        use tokio::io::AsyncWriteExt;

        let rwtimeout = self
            .options
            .read_write_timeout
            .unwrap_or_else(|| Duration::from_secs(10));

        let crypto = info.crypto;
        self.handler.membrane_peer_info(info);

        let extended_handshake: RwLock<Option<PeerExtendedMessageIds>> = RwLock::new(None);
        let extended_handshake_ref = &extended_handshake;
        let supports_extended = handshake_supports_extended;

        // What we have comes first: the bitfield, or with the fast extension "have all" or
        // "have none" (then one of the three is required). Nothing if we have nothing.
        {
            let mut write_buf = PooledBuf::take();
            let len = if fast && self.handler.membrane_have_all() {
                Message::HaveAll.serialize(&mut *write_buf, &Default::default)?
            } else if self.handler.should_send_bitfield() {
                self.handler
                    .serialize_bitfield_message_to_buf(&mut *write_buf)
                    .map_err(Error::Anyhow)?
            } else if fast {
                Message::HaveNone.serialize(&mut *write_buf, &Default::default)?
            } else {
                0
            };
            if len > 0 {
                with_timeout(
                    "writing bitfield",
                    rwtimeout,
                    write.write_all(&write_buf[..len]).map_err(Error::Write),
                )
                .await?;
                trace!(len, "sent what we have");
            }
        }

        if supports_extended {
            let mut my_extended = ExtendedHandshake::new();
            my_extended.v = Some(self.handler.client_name_and_version().as_bytes());
            my_extended.yourip = Some(self.addr.ip());
            self.handler
                .update_my_extended_handshake(&mut my_extended)
                .map_err(Error::Anyhow)?;
            let my_extended = Message::Extended(ExtendedMessage::Handshake(my_extended));
            trace!("sending extended handshake: {:?}", &my_extended);
            let mut write_buf = PooledBuf::take();
            let esz = my_extended.serialize(&mut *write_buf, &Default::default)?;
            with_timeout(
                "writing extended handshake",
                rwtimeout,
                write.write_all(&write_buf[..esz]).map_err(Error::Write),
            )
            .await?;
        }

        let writer = async move {
            let keep_alive_interval = self
                .options
                .keep_alive_interval
                // 60 s instead of 120 s. With choking, quiet connections are
                // normal, and some clients close one that has been quiet for 2 minutes.
                // Over uTP 20 s: a home router forgets a quiet UDP flow after 30 s or so,
                // and then drops what the peer sends us (a relay for hole punching lost its
                // peers behind routers that way).
                .unwrap_or_else(|| match kind {
                    ConnectionKind::Tcp => Duration::from_secs(60),
                    ConnectionKind::Utp => UTP_KEEP_ALIVE,
                });

            // No unchoke here: the choker sends it (see crate::choke).

            let mut broadcast_closed = false;
            // Messages wait here so that small ones ("request", "have", "choke"...) go out
            // before queued piece data: a request stuck behind uploads costs download time.
            let mut small: VecDeque<WriterRequest> = VecDeque::new();
            let mut chunks: VecDeque<ChunkInfo> = VecDeque::new();

            loop {
                while let Ok(msg) = outgoing_chan.try_recv() {
                    match msg {
                        WriterRequest::ReadChunkRequest(c) => chunks.push_back(c),
                        other => small.push_back(other),
                    }
                }
                // New pieces too, so a busy upload doesn't hold them back (or let the
                // broadcast run over and lose some).
                while !broadcast_closed {
                    match have_broadcast.try_recv() {
                        Ok(id) => {
                            if self.handler.should_transmit_have(id) {
                                small.push_back(WriterRequest::Message(Message::Have(id.get())));
                            }
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Closed) => {
                            broadcast_closed = true;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                    }
                }
                // "choke" and "unchoke" wait for the blocks asked for before them, as they
                // would in one queue: a peer keeps the blocks of a piece it was getting.
                let queued = match small.iter().position(|m| !is_choke_or_unchoke(m)) {
                    Some(i) => small.remove(i),
                    None if !chunks.is_empty() => {
                        chunks.pop_front().map(WriterRequest::ReadChunkRequest)
                    }
                    None => small.pop_front(),
                };
                let req = if let Some(req) = queued {
                    req
                } else {
                    loop {
                        break tokio::select! {
                            r = have_broadcast.recv(), if !broadcast_closed => match r {
                                Ok(id) => {
                                    if self.handler.should_transmit_have(id) {
                                         WriterRequest::Message(Message::Have(id.get()))
                                    } else {
                                        continue
                                    }
                                },
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                    broadcast_closed = true;
                                    debug!("broadcast channel closed, will not poll it anymore");
                                    continue
                                },
                                _ => continue
                            },
                            r = timeout(keep_alive_interval, outgoing_chan.recv()) => match r {
                                Ok(Some(msg)) => msg,
                                Ok(None) => {
                                    return Err(Error::TorrentIsNotLive);
                                }
                                Err(_) => WriterRequest::Message(Message::KeepAlive),
                            }
                        };
                    }
                };

                tokio::task::yield_now().await;

                let mut uploaded_add = None;
                // a shared buffer, only while this message is written.
                let mut write_buf = PooledBuf::take();

                trace!("about to send: {:?}", &req);
                let ext_msg_ids = &|| {
                    extended_handshake_ref
                        .read()
                        .as_ref()
                        .map(|e| *e)
                        .unwrap_or_default()
                };

                let len = match req {
                    WriterRequest::Message(msg) => msg.serialize(&mut *write_buf, ext_msg_ids)?,
                    WriterRequest::UtMetadata(utm) => {
                        Message::Extended(ExtendedMessage::MetadataOut(&utm))
                            .serialize(&mut *write_buf, ext_msg_ids)?
                    }
                    WriterRequest::UtPex(ut_pex) => {
                        Message::Extended(ExtendedMessage::PexOut(&ut_pex))
                            .serialize(&mut *write_buf, ext_msg_ids)?
                    }
                    WriterRequest::ReadChunkRequest(chunk) => {
                        // this whole section is an optimization
                        let preamble_len = piece_preamble(
                            chunk.piece_index.get(),
                            chunk.offset,
                            chunk.size,
                            &mut *write_buf,
                        );
                        let full_len = preamble_len + chunk.size as usize;
                        self.handler
                            .read_chunk(&chunk, &mut write_buf[preamble_len..full_len])
                            .await
                            .map_err(Error::ReadChunk)?;

                        uploaded_add = Some(chunk);
                        full_len
                    }
                    WriterRequest::Disconnect(res) => {
                        trace!("disconnect requested, closing writer");
                        match res {
                            Ok(()) => return Err(Error::Disconnect),
                            Err(e) => return Err(Error::DisconnectWithSource(e)),
                        }
                    }
                };

                with_timeout(
                    "writing",
                    rwtimeout,
                    write.write_all(&write_buf[..len]).map_err(Error::Write),
                )
                .await?;

                if let Some(chunk) = uploaded_add {
                    self.handler.on_uploaded_bytes(chunk.size);
                    self.handler.on_block_sent(&chunk);
                }
            }

            // For type inference.
            #[allow(unreachable_code)]
            Ok::<_, Error>(())
        };

        let reader = async move {
            loop {
                let quiet_ok = || !self.handler.membrane_awaiting_data();
                let message = read_buf
                    .read_message(&mut read, rwtimeout, quiet_ok)
                    .await?;
                trace!("received: {:?}", &message);

                tokio::task::yield_now().await;

                if let Message::Extended(ExtendedMessage::Handshake(h)) = &message {
                    *extended_handshake_ref.write() = Some(h.peer_extended_messages());
                    // The name it gives itself beats the one guessed from its peer id.
                    if let Some(name) = h.v.and_then(client::from_handshake) {
                        self.handler.membrane_peer_info(WirePeerInfo {
                            client: Some(name),
                            crypto,
                        });
                    }
                    self.handler
                        .on_extended_handshake(h)
                        .map_err(Error::Anyhow)?;
                } else {
                    self.handler
                        .on_received_message(message)
                        .await
                        .map_err(Error::Anyhow)?;
                }
            }

            // For type inference.
            #[allow(unreachable_code)]
            Ok::<_, Error>(())
        };

        tokio::select! {
            r = reader => {
                if let Err(e) = r.as_ref() {
                    trace!("reader finished with error: {e:#}");
                } else {
                    trace!("reader finished without error");
                }
                r
            }
            r = writer => {
                if let Err(e) = r.as_ref() {
                    trace!("writer finished with error: {e:#}");
                } else {
                    trace!("writer finished without error");
                }
                r
            }
        }
    }
}

fn is_choke_or_unchoke(m: &WriterRequest) -> bool {
    matches!(m, WriterRequest::Message(Message::Choke | Message::Unchoke))
}
