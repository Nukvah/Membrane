//! Membrane: the detail-view snapshot of a live torrent (see `crate::membrane`).
//! A child module of `live`, so it can read the peer table directly.

use std::sync::atomic::Ordering;

use super::TorrentStateLive;
use crate::membrane::{SwarmCell, SwarmDetail, SwarmPeer};

impl TorrentStateLive {
    /// Pieces grid, peers and peer sources, for a detail view.
    ///
    /// Cost: one pass over every live peer's bitfield, then one over our own. The
    /// peer table and the piece lock are never held at the same time, so this can't
    /// deadlock with the download path, which takes them in the other order.
    pub fn membrane_detail(&self, cells: usize, with_peers: bool) -> SwarmDetail {
        let total = self.lengths.total_pieces() as usize;
        let ncells = cells.max(1).min(total.max(1));
        let cell_of = |piece: usize| piece * ncells / total.max(1);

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
            let bits = live.bitfield.get(..total.min(live.bitfield.len()));
            let mut have = 0u32;
            if let Some(bits) = bits {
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

        out.cells = vec![
            SwarmCell {
                min_peers: u32::MAX,
                ..Default::default()
            };
            ncells
        ];
        for (i, &n) in avail.iter().enumerate() {
            let c = &mut out.cells[cell_of(i)];
            c.pieces += 1;
            c.sum_peers += n as u32;
            c.min_peers = c.min_peers.min(n as u32);
        }
        for c in &mut out.cells {
            if c.min_peers == u32::MAX {
                c.min_peers = 0;
            }
        }
        if let Some(&min) = avail.iter().min() {
            let above = avail.iter().filter(|&&n| n > min).count();
            out.distributed_copies = min as f32 + above as f32 / total as f32;
        }
        drop(avail);

        let g = self.lock_read("membrane_detail");
        if let Ok(pieces) = g.get_pieces() {
            let have = pieces.chunks().get_have_pieces().as_slice();
            for i in have.get(..total).into_iter().flat_map(|b| b.iter_ones()) {
                out.cells[cell_of(i)].have += 1;
                out.have_pieces += 1;
            }
            for (piece, inflight) in pieces.iter_inflight() {
                out.inflight_pieces += 1;
                let c = &mut out.cells[cell_of(piece.get() as usize)];
                if c.inflight_from.is_none() {
                    c.inflight_from = Some(inflight.peer);
                }
            }
        }
        out
    }

    /// Download the given files before all others.
    pub(crate) fn membrane_set_file_order(&self, high: &[usize]) {
        let order = super::membrane_file_order(&self.metadata.file_infos, high);
        self.lock_write("membrane_set_file_order").file_priorities = order;
    }
}
