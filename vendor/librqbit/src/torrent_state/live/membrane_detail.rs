//! Membrane: the detail-view snapshot of a live torrent (see `crate::membrane`).
//! A child module of `live`, so it can read the peer table directly.

use std::sync::atomic::Ordering;

use super::TorrentStateLive;
use crate::membrane::{SwarmCell, SwarmDetail, SwarmPeer};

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
            total_pieces: total as u32,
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
                        crate::stream_connect::ConnectionKind::Utp
                    ),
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
        {
            let g = self.lock_read("membrane_detail");
            if let Ok(pieces) = g.get_pieces() {
                let bits = pieces.chunks().get_have_pieces().as_slice();
                if let Some(bits) = bits.get(..total) {
                    have.copy_from_bitslice(bits);
                }
                inflight.extend(
                    pieces
                        .iter_inflight()
                        .map(|(piece, f)| (piece.get(), f.peer)),
                );
            }
        }
        out.have_pieces = have.count_ones() as u32;
        out.inflight_pieces = inflight.len() as u32;
        inflight.sort_unstable_by_key(|(p, _)| *p);

        let n = cells.max(1);
        out.cells = (0..n)
            .map(|c| {
                let lo = c * total / n;
                let hi = ((c + 1) * total / n).max(lo + 1).min(total);
                let range = lo..hi;
                let mut cell = SwarmCell {
                    pieces: range.len() as u32,
                    have: have[range.clone()].count_ones() as u32,
                    min_peers: u32::MAX,
                    ..Default::default()
                };
                for &a in &avail[range.clone()] {
                    cell.sum_peers += a as u32;
                    cell.min_peers = cell.min_peers.min(a as u32);
                }
                let first = inflight.partition_point(|(p, _)| (*p as usize) < lo);
                cell.inflight_from = inflight
                    .get(first)
                    .filter(|(p, _)| (*p as usize) < hi)
                    .map(|(_, a)| *a);
                cell
            })
            .collect();
        out
    }

    /// Download the given files before all others.
    pub(crate) fn membrane_set_file_order(&self, high: &[usize]) {
        let order = super::membrane_file_order(&self.metadata.file_infos, high);
        self.lock_write("membrane_set_file_order").file_priorities = order;
    }
}
