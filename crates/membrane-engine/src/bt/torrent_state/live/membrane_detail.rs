// Derived from librqbit 9.1.0 (Apache-2.0, see bt/LICENSE); changed by Membrane.
//! The detail-view snapshot of a live torrent (see `crate::bt::membrane`).
//! A child module of `live`, so it can read the peer table directly.

use std::sync::atomic::Ordering;

use super::TorrentStateLive;
use crate::bt::membrane::{SwarmCell, SwarmDetail, SwarmPeer};

impl TorrentStateLive {
    /// Pieces grid, peers and peer sources, for a detail view.
    ///
    /// The grid always has `cells` cells (fewer only if the torrent has no pieces):
    /// a big torrent puts a run of pieces in each cell, a small one spreads each
    /// piece over several cells, so the grid looks the same for any torrent.
    ///
    /// Cost: one pass over every live peer's bitfield, then one over our own. The
    /// peer table and the piece lock are never held at the same time, so this can't
    /// deadlock with the download path, which takes them in the other order.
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
                    utp: matches!(
                        live.connection_kind,
                        crate::bt::stream_connect::ConnectionKind::Utp
                    ),
                    crypto: live.crypto,
                    source: peer.source,
                    fetched_bytes: c.fetched_bytes.load(Ordering::Relaxed),
                    uploaded_bytes: c.uploaded_bytes.load(Ordering::Relaxed),
                    have_pieces: have,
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

        // Our pieces and who is sending what, copied out so the lock is held briefly.
        let mut have = bitvec::vec::BitVec::<u8, bitvec::order::Msb0>::repeat(false, total);
        let mut inflight: Vec<(u32, std::net::SocketAddr)> = Vec::new();
        // The grid shows only pieces of the files being downloaded.
        let mut selected = bitvec::vec::BitVec::<u8, bitvec::order::Msb0>::repeat(true, total);
        {
            let g = self.lock_read("membrane_detail");
            if let Ok(pieces) = g.get_pieces() {
                let bits = pieces.chunks().get_have_pieces().as_slice();
                if let Some(bits) = bits.get(..total) {
                    have.copy_from_bitslice(bits);
                }
                if let Some(bits) = pieces.chunks().membrane_selected().get(..total) {
                    selected.copy_from_bitslice(bits);
                }
                pieces.for_each_inflight(&mut |piece, f| inflight.push((piece, f.peer)));
            }
        }
        // Pieces shown, in torrent order. Nothing picked: show them all.
        let mut shown: Vec<usize> = selected.iter_ones().collect();
        if shown.is_empty() {
            shown = (0..total).collect();
        }
        // Piece counts: never more than the torrent's pieces, which fit a u32.
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        out.total_pieces = count(shown.len());
        out.have_pieces = count(shown.iter().filter(|&&p| have[p]).count());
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
                    cell.have += u32::from(have[p]);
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

    /// Download the given files before all others.
    pub(crate) fn membrane_set_file_order(&self, high: &[usize]) {
        let (order, first) = super::membrane_file_order(&self.metadata.file_infos, high);
        let mut g = self.lock_write("membrane_set_file_order");
        g.file_priorities = order;
        g.membrane_first_files = first;
        drop(g);
        let _ = self.dl_tx.send(super::download::DlEvent::Refresh);
    }
}
