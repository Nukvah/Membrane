//! The detail-view snapshot of a live torrent (see `crate::torrent::info`).
//! A child module of `live`, so it can read the peer table directly.

use std::sync::atomic::Ordering;

use super::LiveTorrent;
use crate::torrent::info::{PieceState, SwarmCell, SwarmDetail, SwarmPeer, SwarmPiece};

impl LiveTorrent {
    /// Pieces grid, peers and peer sources, for a detail view.
    ///
    /// The grid always has `cells` cells (fewer only if the torrent has no pieces):
    /// a big torrent puts a run of pieces in each cell, a small one spreads each
    /// piece over several cells, so the grid looks the same for any torrent.
    ///
    /// Cost: one pass over every live peer's bitfield, then one over our own (the
    /// published copy, so the download loop is never held up).
    pub fn membrane_detail(&self, cells: usize, with_peers: bool) -> SwarmDetail {
        let total = self.lengths.total_pieces() as usize;
        let mut out = SwarmDetail {
            total_pieces: self.lengths.total_pieces(),
            ..Default::default()
        };
        // How many live peers have each piece. u16 is plenty: at most 1000 peers.
        let mut avail = vec![0u16; total];

        for entry in self.peers.states.iter() {
            let peer = entry.value();
            let source = peer.source as usize;
            out.known_by_source[source] += 1;
            let Some(live) = peer.get_live() else {
                continue;
            };
            out.live_by_source[source] += 1;
            let mut have = 0u32;
            if let Some(bits) = live.bitfield.get(..total.min(live.bitfield.len())) {
                for i in bits.iter_ones() {
                    avail[i] = avail[i].saturating_add(1);
                    have += 1;
                }
            }
            if with_peers {
                let c = &peer.stats.counters;
                out.peers.push(SwarmPeer {
                    addr: peer.addr,
                    client: live.client_name.clone(),
                    utp: matches!(live.connection_kind, crate::net::ConnectionKind::Utp),
                    crypto: live.crypto,
                    source: peer.source,
                    fetched_bytes: c.fetched_bytes.load(Ordering::Relaxed),
                    uploaded_bytes: c.uploaded_bytes.load(Ordering::Relaxed),
                    have_pieces: have,
                    response_ms: match c.response_ms.load(Ordering::Relaxed) {
                        0 => None,
                        ms => Some(ms),
                    },
                });
            }
        }
        if total == 0 {
            return out;
        }
        if let Some(&min) = avail.iter().min() {
            let above = avail.iter().filter(|&&n| n > min).count();
            out.distributed_copies = min as f32 + above as f32 / total as f32;
        }

        // Our pieces and who is sending what. The grid shows only pieces of the files
        // being downloaded.
        let have = self.published.have_bits();
        let have = |p: usize| have.get(p).is_some_and(|b| *b);
        let inflight = self.published.inflight();
        // Pieces shown, in torrent order. Nothing picked: show them all.
        let mut shown: Vec<usize> = self.published.selected_bits().iter_ones().collect();
        if shown.is_empty() {
            shown = (0..total).collect();
        }
        // Piece counts: never more than the torrent's pieces, which fit a u32.
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        out.total_pieces = count(shown.len());
        out.have_pieces = count(shown.iter().filter(|&&p| have(p)).count());
        out.inflight_pieces = count(inflight.len());
        let from: std::collections::HashMap<usize, std::net::SocketAddr> =
            inflight.iter().map(|&(p, a)| (p as usize, a)).collect();

        let count = shown.len();
        let n = cells.max(1);
        out.cells = (0..n)
            .map(|c| {
                let lo = c * count / n;
                let hi = ((c + 1) * count / n).max(lo + 1).min(count);
                let mut cell = SwarmCell {
                    min_peers: u32::MAX,
                    ..Default::default()
                };
                for &p in shown.get(lo..hi).unwrap_or(&[]) {
                    cell.pieces += 1;
                    cell.have += u32::from(have(p));
                    let a = avail[p] as u32;
                    cell.sum_peers += a;
                    cell.min_peers = cell.min_peers.min(a);
                    if cell.inflight_from.is_none() {
                        cell.inflight_from = from.get(&p).copied();
                    }
                }
                if cell.pieces == 0 {
                    cell.min_peers = 0;
                }
                cell
            })
            .collect();
        out
    }

    /// Every piece of the torrent in order, for the piece map: ours, arriving, missing or
    /// skipped, and how many live peers have it. Unlike the grid, skipped pieces are kept.
    ///
    /// Cost: one pass over every live peer's bitfield and one over our own.
    pub fn membrane_pieces(&self) -> Vec<SwarmPiece> {
        let total = self.lengths.total_pieces() as usize;
        let mut out = vec![SwarmPiece::default(); total];
        for entry in self.peers.states.iter() {
            let Some(live) = entry.value().get_live() else {
                continue;
            };
            if let Some(bits) = live.bitfield.get(..total.min(live.bitfield.len())) {
                for i in bits.iter_ones() {
                    out[i].peers = out[i].peers.saturating_add(1);
                }
            }
        }
        let have = self.published.have_bits();
        let selected = self.published.selected_bits();
        // Nothing picked means everything is wanted, as for the grid.
        let all = !selected.any();
        for (p, piece) in out.iter_mut().enumerate() {
            piece.state = if have.get(p).is_some_and(|b| *b) {
                PieceState::Have
            } else if all || selected.get(p).is_some_and(|b| *b) {
                PieceState::Missing
            } else {
                PieceState::Skipped
            };
        }
        for (p, _) in self.published.inflight() {
            if let Some(piece) = out.get_mut(p as usize)
                && piece.state == PieceState::Missing
            {
                piece.state = PieceState::Arriving;
            }
        }
        out
    }

    /// Download the given files before all others.
    pub(crate) fn membrane_set_file_order(&self, high: &[usize]) {
        let (order, first) = super::membrane_file_order(&self.metadata.file_infos, high);
        let _ = self
            .dl_tx
            .send(super::download::DlEvent::FileOrder { order, first });
    }
}
