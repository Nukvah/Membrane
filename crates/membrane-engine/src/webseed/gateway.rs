//! The far end of a web seed's pipe: speaks the peer protocol to the connection and HTTP to
//! the server. It has every piece and never chokes; block requests that follow each other
//! in the torrent are fetched together, as one HTTP range per file they cross, a few
//! ranges at a time, and sent back block by block as the bytes arrive.
//!
//! A server error ends the connection: the download loop gives the blocks to others and
//! dials the seed again after its usual backoff. A slow or silent server is the wire's to
//! notice (the read timeout), as with any peer; ending the connection closes the pipe and
//! that ends this task and its requests.

use std::collections::VecDeque;
use std::io::{self, IoSliceMut};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use anyhow::{Context as _, bail, ensure};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, DuplexStream, ReadBuf, ReadHalf};
use tokio::sync::{Notify, mpsc};

use super::layout::Part;
use super::{BadStatus, Layout, WebSeedEntry, WebSeedKind};
use crate::meta::Id20;
use crate::net::fetch;
use crate::wire::io::AsyncReadVectored;

/// Bytes asked of a server in one go at most.
const MAX_RANGE: u64 = 2 * 1024 * 1024;
/// Ranges fetched at once from one server.
const IN_FLIGHT: usize = 3;
/// The reserved bit of the fast extension (BEP 6), in the handshake's last reserved byte.
const FAST: u8 = 0x04;
/// What the connection learns of the web seed's client from its peer id.
const PEER_ID: &[u8; 20] = b"-WS0001-000000000000";

pub(super) struct Gateway {
    pub seed: Arc<WebSeedEntry>,
    pub layout: Arc<Layout>,
    pub info_hash: Id20,
    pub client: reqwest::Client,
}

/// A block the connection asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Req {
    piece: u32,
    begin: u32,
    len: u32,
}

/// Requests that follow each other in the torrent, fetched together.
struct Batch {
    reqs: VecDeque<Req>,
    start: u64,
    end: u64,
}

fn message(id: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + payload.len());
    m.extend((payload.len() as u32 + 1).to_be_bytes());
    m.push(id);
    m.extend_from_slice(payload);
    m
}

impl Gateway {
    fn offset(&self, r: &Req) -> u64 {
        u64::from(r.piece) * self.layout.piece_len() + u64::from(r.begin)
    }

    /// The next requests to fetch: the oldest, and those queued right after it that follow
    /// on in the torrent (in the same piece for a BEP 17 script, which serves one at a time).
    fn take_batch(&self, queue: &Mutex<VecDeque<Req>>) -> Option<Batch> {
        let mut q = queue.lock();
        let first = q.pop_front()?;
        let start = self.offset(&first);
        let mut end = start + u64::from(first.len);
        let mut reqs = VecDeque::from([first]);
        while let Some(next) = q.front().copied() {
            let follows = self.offset(&next) == end
                && end - start + u64::from(next.len) <= MAX_RANGE
                && (self.seed.seed.kind == WebSeedKind::Files || next.piece == first.piece);
            if !follows {
                break;
            }
            q.pop_front();
            end += u64::from(next.len);
            reqs.push_back(next);
        }
        Some(Batch { reqs, start, end })
    }

    pub async fn run(self, io: DuplexStream) -> anyhow::Result<()> {
        if self.seed.removed() {
            // Removed: the pipe closes at once and the connection ends as refused.
            return Ok(());
        }
        let (mut rd, mut wr) = tokio::io::split(io);
        let mut hs = [0u8; 68];
        rd.read_exact(&mut hs)
            .await
            .context("reading the handshake")?;
        ensure!(
            hs[0] == 19 && &hs[1..20] == b"BitTorrent protocol",
            "not a BitTorrent handshake"
        );
        ensure!(
            hs[28..48] == self.info_hash.0,
            "another torrent's handshake"
        );
        let fast = hs[27] & FAST != 0;

        let mut hello = Vec::with_capacity(68 + 64);
        hello.push(19);
        hello.extend_from_slice(b"BitTorrent protocol");
        hello.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, if fast { FAST } else { 0 }]);
        hello.extend_from_slice(&self.info_hash.0);
        hello.extend_from_slice(PEER_ID);
        let pieces = self.layout.total().div_ceil(self.layout.piece_len()) as usize;
        if fast {
            hello.extend(message(14, &[]));
        } else {
            let mut bf = vec![0xFFu8; pieces.div_ceil(8)];
            if !pieces.is_multiple_of(8)
                && let Some(last) = bf.last_mut()
            {
                *last = 0xFFu8 << (8 - pieces % 8);
            }
            hello.extend(message(5, &bf));
        }
        hello.extend(message(1, &[]));
        wr.write_all(&hello).await?;

        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let queue = Mutex::new(VecDeque::<Req>::new());
        let more = Notify::new();

        let writer = async {
            while let Some(m) = rx.recv().await {
                wr.write_all(&m).await?;
            }
            anyhow::Ok(())
        };
        let reader = async {
            let mut body = Vec::new();
            loop {
                let len = match rd.read_u32().await {
                    Ok(n) => n as usize,
                    // The connection is done with us.
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                    Err(e) => return Err(e.into()),
                };
                if len == 0 {
                    continue;
                }
                ensure!(len <= 1 << 20, "message too long");
                body.resize(len, 0);
                rd.read_exact(&mut body).await?;
                let be = |i: usize| u32::from_be_bytes(body[i..i + 4].try_into().unwrap());
                match body[0] {
                    6 if len == 13 => {
                        let r = Req {
                            piece: be(1),
                            begin: be(5),
                            len: be(9),
                        };
                        let end = self.offset(&r) + u64::from(r.len);
                        ensure!(r.len > 0 && r.len <= 128 * 1024, "bad request length");
                        ensure!(end <= self.layout.total(), "request past the end");
                        queue.lock().push_back(r);
                        more.notify_one();
                    }
                    8 if len == 13 => {
                        let r = Req {
                            piece: be(1),
                            begin: be(5),
                            len: be(9),
                        };
                        queue.lock().retain(|q| *q != r);
                    }
                    _ => {}
                }
            }
        };
        let fetcher = async {
            let mut running = FuturesUnordered::new();
            // A removed web seed stops within a second, even with nothing asked of it.
            let mut check = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                if self.seed.removed() {
                    return Ok(());
                }
                while running.len() < IN_FLIGHT {
                    let Some(b) = self.take_batch(&queue) else {
                        break;
                    };
                    running.push(self.fetch(b, tx.clone()));
                }
                tokio::select! {
                    Some(r) = running.next(), if !running.is_empty() => {
                        r?;
                        self.seed.set_error(None);
                    }
                    () = more.notified() => {}
                    _ = check.tick() => {}
                }
            }
        };
        tokio::select! {
            r = reader => r,
            r = writer => r,
            r = fetcher => r,
        }
    }

    async fn get(
        &self,
        url: url::Url,
        build: impl Fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
    ) -> anyhow::Result<reqwest::Response> {
        fetch::get(
            &self.client,
            fetch::Origin::WebSeed,
            &self.seed.seed.url,
            url,
            build,
        )
        .await
    }

    /// Fetches a batch and sends each of its blocks as soon as its bytes are in.
    async fn fetch(&self, b: Batch, tx: mpsc::UnboundedSender<Vec<u8>>) -> anyhow::Result<()> {
        let mut out = Blocks {
            reqs: b.reqs,
            buf: Vec::new(),
            tx,
        };
        match self.seed.seed.kind {
            WebSeedKind::Files => {
                for part in self.layout.parts(&self.seed.seed, b.start..b.end) {
                    match part {
                        Part::Zeroes(n) => out.push(&vec![0; n as usize])?,
                        Part::Http { url, range } => {
                            let at = url::Url::parse(&url).context("bad address")?;
                            let bytes = format!("bytes={}-{}", range.start, range.end - 1);
                            let resp = self
                                .get(at, |r| r.header(reqwest::header::RANGE, &bytes))
                                .await
                                .with_context(|| format!("GET {url}"))?;
                            let status = resp.status();
                            // A server that ignores ranges sends the whole file: fine from
                            // its start.
                            let whole_from_start =
                                status == reqwest::StatusCode::OK && range.start == 0;
                            if status != reqwest::StatusCode::PARTIAL_CONTENT && !whole_from_start {
                                return Err(anyhow::Error::new(BadStatus(status))
                                    .context(format!("GET {url}")));
                            }
                            read_body(resp, range.end - range.start, &mut out).await?;
                        }
                    }
                }
            }
            WebSeedKind::Pieces => {
                let piece_start = u64::from(out.reqs[0].piece) * self.layout.piece_len();
                let (a, z) = (b.start - piece_start, b.end - piece_start - 1);
                let mut url = self.seed.seed.url.clone();
                let mut query = url.query().map(str::to_owned).unwrap_or_default();
                if !query.is_empty() {
                    query.push('&');
                }
                query.push_str(&format!(
                    "info_hash={}&piece={}&ranges={a}-{z}",
                    urlencoding::encode_binary(&self.info_hash.0),
                    out.reqs[0].piece
                ));
                url.set_query(Some(&query));
                let resp = self
                    .get(url, |r| r)
                    .await
                    .with_context(|| format!("GET {}", self.seed.seed.url))?;
                let status = resp.status();
                if !status.is_success() {
                    // 503 asks us to come back later: the backoff does that.
                    return Err(anyhow::Error::new(BadStatus(status))
                        .context(format!("GET {}", self.seed.seed.url)));
                }
                read_body(resp, b.end - b.start, &mut out).await?;
            }
        }
        ensure!(out.reqs.is_empty(), "the server sent less than asked");
        Ok(())
    }
}

/// Reads `want` bytes of an answer into `out`, ignoring the rest.
async fn read_body(mut resp: reqwest::Response, want: u64, out: &mut Blocks) -> anyhow::Result<()> {
    let mut left = want;
    while left > 0 {
        let Some(chunk) = resp.chunk().await? else {
            bail!("the answer ended {left} bytes short");
        };
        let n = (chunk.len() as u64).min(left) as usize;
        out.push(&chunk[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// Bytes of a batch as they come, sent as PIECE messages one block at a time.
struct Blocks {
    reqs: VecDeque<Req>,
    buf: Vec<u8>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
}

impl Blocks {
    fn push(&mut self, data: &[u8]) -> anyhow::Result<()> {
        self.buf.extend_from_slice(data);
        while let Some(r) = self.reqs.front().copied() {
            let n = r.len as usize;
            if self.buf.len() < n {
                break;
            }
            let mut m = Vec::with_capacity(13 + n);
            m.extend((9 + r.len).to_be_bytes());
            m.push(7);
            m.extend(r.piece.to_be_bytes());
            m.extend(r.begin.to_be_bytes());
            m.extend(self.buf.drain(..n));
            self.tx.send(m).ok().context("connection gone")?;
            self.reqs.pop_front();
        }
        Ok(())
    }
}

/// The connection's read side of the pipe.
pub(super) struct PipeRead(pub ReadHalf<DuplexStream>);

impl AsyncRead for PipeRead {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncReadVectored for PipeRead {
    fn poll_read_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &mut [IoSliceMut<'_>],
    ) -> Poll<io::Result<usize>> {
        let Some(b) = bufs.iter_mut().find(|b| !b.is_empty()) else {
            return Poll::Ready(Ok(0));
        };
        let mut rb = ReadBuf::new(b);
        match Pin::new(&mut self.0).poll_read(cx, &mut rb) {
            Poll::Ready(Ok(())) => Poll::Ready(Ok(rb.filled().len())),
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => Poll::Pending,
        }
    }
}
