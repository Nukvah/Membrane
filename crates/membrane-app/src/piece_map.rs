//! What the Piece map page shows of a torrent: a heading per file and its pieces as squares.
//!
//! A torrent can have tens of thousands of files, and the window needs a lot more memory for
//! a file than the app does. So the app works out where everything goes, and the page gets
//! only the files and pieces around what is on screen, and their names are looked up then.

use membrane_core::PieceFile;

use crate::{
    format,
    view::{PieceFileItem, PieceMapData},
};

/// A file's heading, a row of squares and the room under a file, in pixels, as
/// PieceMapPage.svelte draws them.
const HEAD: u64 = 36;
const PITCH: u64 = 12;
const GAP: u64 = 6;

/// The most the page can ask for at once: more than three 8K screens.
const MAX_SPAN: u64 = 15_000;

#[derive(Default)]
pub struct PieceMap {
    files: Vec<PieceFile>,
    /// Rows of squares over each file; they depend on `per_row`.
    rows_before: Vec<u32>,
    rows: u32,
    /// Every piece as a character, and how many peers have it (`piece_strings`).
    states: String,
    peers: String,
    /// What the page asked for: from this pixel on, this many, with this many squares in a row
    /// (0: the page isn't open).
    window: (u64, u64, u32),
}

impl PieceMap {
    pub fn set_files(&mut self, mut files: Vec<PieceFile>) {
        files.shrink_to_fit();
        self.files = files;
        self.lay_out();
    }

    pub fn set_pieces(&mut self, states: String, peers: String) {
        self.states = states;
        self.peers = peers;
    }

    /// The page scrolled or changed its size.
    pub fn set_window(&mut self, from: u64, span: u64, per_row: u32) {
        let other = per_row != self.window.2;
        self.window = (from, span.min(MAX_SPAN), per_row);
        if other {
            self.lay_out();
        }
    }

    /// Forgets the torrent, not where the page is.
    pub fn clear(&mut self) {
        *self = Self {
            window: self.window,
            ..Self::default()
        };
    }

    fn lay_out(&mut self) {
        let per_row = self.window.2.max(1);
        self.rows = 0;
        self.rows_before = Vec::with_capacity(self.files.len());
        for f in &self.files {
            self.rows_before.push(self.rows);
            self.rows = self.rows.saturating_add(f.pieces.div_ceil(per_row));
        }
    }

    fn top(&self, file: usize) -> u64 {
        file as u64 * (HEAD + GAP) + u64::from(self.rows_before[file]) * PITCH
    }

    /// What the page gets. `names` gives the paths of files by their `PieceFile::index`.
    pub fn shown(&self, names: impl FnOnce(&[u32]) -> Vec<String>) -> PieceMapData {
        let (from, span, per_row) = self.window;
        if per_row == 0 {
            return PieceMapData::default();
        }
        let to = from.saturating_add(span);
        let (mut files, mut index) = (Vec::new(), Vec::new());
        let (mut first, mut end) = (u32::MAX, 0);
        // The last file that starts at or above the window's top.
        let (mut lo, mut hi) = (0, self.files.len());
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.top(mid) <= from {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        for (i, f) in self.files.iter().enumerate().skip(lo) {
            let y = self.top(i);
            if y > to {
                break;
            }
            // Its rows in the window; a file can have thousands.
            let squares = y + HEAD;
            let rows = u64::from(f.pieces.div_ceil(per_row));
            let above = (from.saturating_sub(squares) / PITCH).min(rows) as u32;
            let below = to.saturating_sub(squares).div_ceil(PITCH).min(rows) as u32;
            if above < below {
                first = first.min(f.first_piece + above * per_row);
                end = end.max(f.first_piece + f.pieces.min(below.saturating_mul(per_row)));
            }
            index.push(f.index);
            files.push(PieceFileItem {
                name: String::new(),
                size: format::size(f.len),
                first: int(f.first_piece),
                count: int(f.pieces),
                skipped: f.skipped,
                percent: self.percent(f),
                y: int(y),
            });
        }
        for (f, name) in files.iter_mut().zip(names(&index)) {
            f.name = name;
        }
        let part = |s: &str| {
            let end = (end as usize).min(s.len());
            s.get(first as usize..end).unwrap_or_default().to_owned()
        };
        PieceMapData {
            files: files.into(),
            first: if first == u32::MAX { 0 } else { int(first) },
            states: part(&self.states),
            peers: part(&self.peers),
            per_row: int(per_row),
            height: int(self.files.len() as u64 * (HEAD + GAP) + u64::from(self.rows) * PITCH),
        }
    }

    /// Share of a file's pieces we have.
    fn percent(&self, f: &PieceFile) -> i32 {
        let start = f.first_piece as usize;
        let end = (start + f.pieces as usize).min(self.states.len());
        let have = self
            .states
            .as_bytes()
            .get(start..end)
            .map_or(0, |s| s.iter().filter(|&&c| c == b'1').count());
        (have as u64 * 100 / u64::from(f.pieces.max(1))) as i32
    }
}

fn int(v: impl TryInto<i32>) -> i32 {
    v.try_into().unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files of these many pieces, one after the other.
    fn map(pieces: &[u32]) -> PieceMap {
        let (mut files, mut at) = (Vec::new(), 0);
        for (i, &n) in pieces.iter().enumerate() {
            files.push(PieceFile {
                index: i as u32,
                len: 1000,
                first_piece: at,
                pieces: n,
                skipped: false,
            });
            at += n;
        }
        let mut m = PieceMap::default();
        m.set_files(files);
        let states: String = (0..at)
            .map(|p| if p % 2 == 0 { '1' } else { '0' })
            .collect();
        m.set_pieces(states, "0".repeat(at as usize));
        m
    }

    fn shown(m: &PieceMap) -> PieceMapData {
        m.shown(|files| files.iter().map(|i| format!("page {i}.png")).collect())
    }

    fn names(d: &PieceMapData) -> Vec<String> {
        d.files.iter().map(|f| f.name).collect()
    }

    #[test]
    fn nothing_until_the_page_asks() {
        let mut m = map(&[1, 2]);
        assert_eq!(shown(&m), PieceMapData::default());
        m.set_window(0, 500, 10);
        assert_eq!(shown(&m).files.iter().count(), 2);
        m.set_window(0, 0, 0);
        assert_eq!(shown(&m), PieceMapData::default());
    }

    #[test]
    fn a_huge_torrent_sends_only_what_is_on_screen() {
        let mut m = map(&vec![2; 70_000]);
        // Each file: heading 36, one row 12, gap 6.
        m.set_window(54 * 50_000, 540, 100);
        let d = shown(&m);
        assert_eq!(d.height, 54 * 70_000);
        let n = names(&d);
        assert_eq!(n.first().unwrap(), "page 50000.png");
        assert_eq!(n.len(), 11);
        assert_eq!(d.files.iter().next().unwrap().y, 54 * 50_000);
        assert_eq!((d.first, d.states.len()), (100_000, 20));
        // However much the page asks for.
        m.set_window(0, u64::MAX, 100);
        assert!(shown(&m).files.iter().count() < 300);
        // Past the end: the last file, no pieces.
        m.set_window(u64::MAX, 540, 100);
        assert_eq!(names(&shown(&m)), ["page 69999.png"]);
        assert_eq!(shown(&m).states, "");
    }

    #[test]
    fn one_huge_file_sends_only_its_rows_on_screen() {
        let mut m = map(&[3, 100_000, 5]);
        m.set_window(54 + 36 + 12 * 500, 120, 10);
        let d = shown(&m);
        assert_eq!(names(&d), ["page 1.png"]);
        assert_eq!((d.first, d.states.len()), (3 + 5000, 100));
        assert_eq!(d.peers.len(), 100);
        assert_eq!(d.files.iter().next().unwrap().percent, 50);
        // Its end and the next file.
        m.set_window(54 + 36 + 12 * 9_999, 500, 10);
        let d = shown(&m);
        assert_eq!(names(&d).len(), 2);
        assert_eq!((d.first, d.states.len()), (3 + 99_990, 15));
    }

    #[test]
    fn every_place_gets_the_pieces_drawn_there() {
        let sizes = [1, 7, 30, 2, 2, 95, 1, 1, 12];
        let mut m = map(&sizes);
        for per_row in [1, 4, 10, 200] {
            m.set_window(0, 1, per_row);
            for from in (0..shown(&m).height as u64).step_by(7) {
                m.set_window(from, 90, per_row);
                let d = shown(&m);
                let (a, b) = (d.first as u32, d.first as u32 + d.states.len() as u32);
                for f in d.files.iter() {
                    for k in 0..f.count as u32 {
                        let y = f.y as u64 + HEAD + u64::from(k / per_row) * PITCH;
                        if y + PITCH > from && y < from + 90 {
                            let p = f.first as u32 + k;
                            assert!((a..b).contains(&p), "piece {p} at {from}, {per_row} a row");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_torrent_without_its_file_list_yet() {
        let mut m = PieceMap::default();
        m.set_window(0, 500, 10);
        let d = shown(&m);
        assert_eq!((d.height, d.states.as_str(), d.per_row), (0, "", 10));
    }
}
