//! File tree with checkboxes, for the add dialog and the Files tab. Plain data, no UI types.

use membrane_core::{File, Paths, PreviewFile, Priority};

#[derive(Debug, Clone, Copy)]
struct Node {
    /// Where its name starts in `FileTree::names`, and how long it is.
    name: (u32, u32),
    depth: usize,
    /// For a file: its index in the torrent. `None` for folders.
    file: Option<usize>,
    len: u64,
    expanded: bool,
    checked: bool,
    /// The subtree is `nodes[i + 1..end]` (nodes are stored depth first).
    end: usize,
    /// Files tab only: bytes done and priority (files; folders sum up their files).
    done: u64,
    priority: Priority,
    /// While searching: this file matches, or this folder holds a file that does.
    matched: bool,
    /// Folders: files under it, how many are checked, and whether their priorities
    /// differ (`priority` then holds the first one's). Kept by `recount`, so a line costs
    /// the same however many files sit under it.
    total: u32,
    on: u32,
    mixed: bool,
    /// Files tab: picked with a click, Ctrl+click or Shift+click.
    selected: bool,
    /// Files: bytes at the start of `name` that every file beside it shares too (see
    /// `shared_starts`); folders: how long that shared start of their files is. 0 when there
    /// is none.
    cut: usize,
}

/// One visible line.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub depth: usize,
    pub name: String,
    pub len: u64,
    pub folder: bool,
    pub expanded: bool,
    /// 0 none, 1 some, 2 all
    pub checked: u8,
    pub done: u64,
    /// `None` for a folder whose files differ.
    pub priority: Option<Priority>,
    /// Byte ranges of `name` that match the search, in order, not overlapping.
    pub hits: Vec<(usize, usize)>,
    pub selected: bool,
    /// The start every file beside this one shares: a file's short name is `name[cut..]`.
    /// 0 when there is none (and always for a folder).
    pub cut: usize,
    /// A file taken from another torrent (BEP 38): that torrent's name.
    pub from: Option<String>,
}

/// Order of the Files tab (its sort button).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FileSort {
    /// Folders first, then A to Z.
    #[default]
    Name,
    Size,
    Progress,
    Priority,
}

impl FileSort {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Size,
            2 => Self::Progress,
            3 => Self::Priority,
            _ => Self::Name,
        }
    }

    pub fn starts_descending(self) -> bool {
        self != Self::Name
    }

    /// Changes as files download or priorities are set, so the order is kept up.
    pub fn is_live(self) -> bool {
        matches!(self, Self::Progress | Self::Priority)
    }
}

#[derive(Debug, Default)]
pub struct FileTree {
    nodes: Vec<Node>,
    /// Every node's name, one after the other: a string each would leave the heap in pieces
    /// once a big tree goes (see [`Paths`]).
    names: String,
    /// Node index of every visible line.
    lines: Vec<usize>,
    /// Search words, lower case. Empty when not searching.
    words: Vec<String>,
    /// Files shown by the search.
    matches: usize,
    /// Torrent file indexes, sorted, to notice a different file list cheaply.
    ids: Vec<usize>,
    /// Node a Shift+click selects from.
    anchor: Option<usize>,
    /// Nodes selected, so a menu needn't walk every node.
    picked: usize,
    /// Files taken from another torrent (BEP 38): file index → its name.
    from: std::collections::HashMap<usize, String>,
}

/// A folder while the tree is built.
#[derive(Default)]
struct Build<'a> {
    name: &'a str,
    folders: Vec<Build<'a>>,
    /// Folder name to its place in `folders` (a linear search is quadratic in big folders).
    index: std::collections::HashMap<&'a str, usize>,
    files: Vec<(&'a str, usize, u64)>,
}

impl<'a> Build<'a> {
    fn insert(&mut self, mut path: impl Iterator<Item = &'a str>, index: usize, len: u64) {
        let Some(mut name) = path.next() else { return };
        let mut at = self;
        for next in path {
            let pos = *at.index.entry(name).or_insert_with(|| {
                at.folders.push(Build {
                    name,
                    ..Default::default()
                });
                at.folders.len() - 1
            });
            at = &mut at.folders[pos];
            name = next;
        }
        at.files.push((name, index, len));
    }

    /// Appends this folder's contents depth first, folders before files, A to Z.
    fn flatten(mut self, depth: usize, expand: bool, out: &mut FileTree) -> u64 {
        self.folders.sort_by(|a, b| any_case(a.name, b.name));
        self.files.sort_by(|a, b| any_case(a.0, b.0));
        let mut total = 0;
        for f in self.folders {
            let at = out.nodes.len();
            out.push(f.name, depth, None, 0, expand);
            let len = f.flatten(depth + 1, expand, out);
            out.nodes[at].len = len;
            out.nodes[at].end = out.nodes.len();
            total += len;
        }
        for (name, index, len) in self.files {
            out.push(name, depth, Some(index), len, false);
            total += len;
        }
        total
    }
}

/// The name of `n`, one of the nodes `names` belongs to.
fn name_in<'a>(names: &'a str, n: &Node) -> &'a str {
    let (start, len) = (n.name.0 as usize, n.name.1 as usize);
    &names[start..start + len]
}

/// A to Z in any case, without making lower-case copies.
fn any_case(a: &str, b: &str) -> std::cmp::Ordering {
    let lower = |c: char| c.to_lowercase();
    a.chars().flat_map(lower).cmp(b.chars().flat_map(lower))
}

impl FileTree {
    /// The tree of `files`, whose paths are `paths` in the same order. `root` names the
    /// torrent's own folder, if files go into one.
    pub fn new(files: &[PreviewFile], paths: &Paths, root: Option<&str>) -> Self {
        Self::build(files.iter().map(|f| (f.index, f.len)), paths, root)
    }

    fn build(
        files: impl ExactSizeIterator<Item = (usize, u64)>,
        paths: &Paths,
        root: Option<&str>,
    ) -> Self {
        let count = files.len();
        let mut b = Build::default();
        let mut ids = Vec::with_capacity(count);
        for (k, (index, len)) in files.enumerate() {
            b.insert(root.into_iter().chain(paths.get(k)), index, len);
            ids.push(index);
        }
        ids.sort_unstable();
        let mut t = Self {
            ids,
            ..Default::default()
        };
        // Small torrents open fully; big ones show the top level and let the user dig in.
        b.flatten(0, count <= 30, &mut t);
        t.nodes.shrink_to_fit();
        t.names.shrink_to_fit();
        if let Some(first) = t.nodes.first_mut()
            && first.file.is_none()
        {
            first.expanded = true;
        }
        shared_starts(&mut t.nodes, &t.names);
        t.recount();
        t.relayout();
        t
    }

    /// Adds a node after the last one, with nothing under it yet.
    fn push(&mut self, name: &str, depth: usize, file: Option<usize>, len: u64, expanded: bool) {
        // The names come from a .torrent, which is nowhere near 4 GB.
        let start = self.names.len() as u32;
        self.names.push_str(name);
        self.nodes.push(Node {
            name: (start, name.len() as u32),
            depth,
            file,
            len,
            expanded,
            checked: true,
            end: self.nodes.len() + 1,
            done: 0,
            priority: Priority::Normal,
            matched: false,
            total: 0,
            on: 0,
            mixed: false,
            selected: false,
            cut: 0,
        });
    }

    fn name(&self, i: usize) -> &str {
        name_in(&self.names, &self.nodes[i])
    }

    /// The Files tab's tree. Call [`FileTree::update`] to fill in progress.
    pub fn from_files(files: &[File], paths: &Paths, root: Option<&str>) -> Self {
        let mut t = Self::build(files.iter().map(|f| (f.index, f.len)), paths, root);
        t.update(files);
        t
    }

    /// Same files as this tree (by index)? If not, build a new one.
    pub fn same_files(&self, files: &[File]) -> bool {
        if files.len() != self.ids.len() {
            return false;
        }
        let mut theirs: Vec<usize> = files.iter().map(|f| f.index).collect();
        theirs.sort_unstable();
        self.ids == theirs
    }

    /// Files taken from another torrent: file index → its name.
    pub fn set_from(&mut self, from: std::collections::HashMap<usize, String>) {
        self.from = from;
    }

    /// New progress and priorities, keeping what is expanded.
    pub fn update(&mut self, files: &[File]) {
        self.from = files
            .iter()
            .filter_map(|f| Some((f.index, f.from.clone()?)))
            .collect();
        // Where each torrent file index sits in `files` (searching would be quadratic).
        let max = files.iter().map(|f| f.index + 1).max().unwrap_or(0);
        let mut at = vec![usize::MAX; max];
        for (k, f) in files.iter().enumerate() {
            at[f.index] = k;
        }
        for n in &mut self.nodes {
            if let Some(i) = n.file
                && let Some(f) = at.get(i).and_then(|&k| files.get(k))
            {
                n.done = f.done;
                n.priority = f.priority;
                n.checked = f.priority != Priority::Skip;
            }
        }
        self.recount();
    }

    /// Folder sums (done, checked, priorities) in one pass over the tree.
    fn recount(&mut self) {
        let mut stack: Vec<usize> = Vec::new();
        for i in 0..self.nodes.len() {
            let depth = self.nodes[i].depth;
            stack.truncate(depth);
            if self.nodes[i].file.is_none() {
                let n = &mut self.nodes[i];
                (n.total, n.on, n.mixed, n.done) = (0, 0, false, 0);
                stack.push(i);
                continue;
            }
            let (checked, done, prio) = {
                let n = &self.nodes[i];
                (n.checked, n.done, n.priority)
            };
            for &f in &stack {
                let p = &mut self.nodes[f];
                p.total += 1;
                p.on += u32::from(checked);
                p.done += done;
                if p.total == 1 {
                    p.priority = prio;
                } else if p.priority != prio {
                    p.mixed = true;
                }
            }
        }
    }

    /// Torrent file indexes under a visible line (just the file for a file line). A folder
    /// found by a search still means everything in it, not only the files that matched.
    pub fn files_under(&self, line: usize) -> Vec<usize> {
        let Some(&i) = self.lines.get(line) else {
            return Vec::new();
        };
        self.nodes[i..self.nodes[i].end]
            .iter()
            .filter_map(|n| n.file)
            .collect()
    }

    /// The torrent file index of a visible line, `None` for folders.
    pub fn file_at(&self, line: usize) -> Option<usize> {
        self.nodes[*self.lines.get(line)?].file
    }

    /// Show only files whose path holds every word of `query` (any case), with their
    /// folders opened. An empty query shows the tree as it was.
    pub fn search(&mut self, query: &str) {
        self.clear_selection();
        self.words = query.split_whitespace().map(str::to_lowercase).collect();
        if !self.words.is_empty() {
            // Depth-first order: the folders on the way to a node are the last ones seen
            // at each smaller depth.
            self.matches = 0;
            let mut path: Vec<String> = Vec::new();
            let mut stack: Vec<usize> = Vec::new();
            for i in 0..self.nodes.len() {
                let depth = self.nodes[i].depth;
                path.truncate(depth);
                stack.truncate(depth);
                let lower = self.name(i).to_lowercase();
                self.nodes[i].matched = false;
                if self.nodes[i].file.is_none() {
                    path.push(lower);
                    stack.push(i);
                    continue;
                }
                let hit = self.words.iter().all(|w| {
                    lower.contains(w.as_str()) || path.iter().any(|p| p.contains(w.as_str()))
                });
                if hit {
                    self.matches += 1;
                    self.nodes[i].matched = true;
                    for &f in &stack {
                        self.nodes[f].matched = true;
                    }
                }
            }
        }
        self.relayout();
    }

    pub fn searching(&self) -> bool {
        !self.words.is_empty()
    }

    /// Files shown by the search.
    pub fn match_count(&self) -> usize {
        if self.words.is_empty() {
            0
        } else {
            self.matches
        }
    }

    fn hits(&self, name: &str) -> Vec<(usize, usize)> {
        if self.words.is_empty() {
            return Vec::new();
        }
        let lower = name.to_lowercase();
        // Byte offsets only carry over when lower-casing kept every length.
        if lower.len() != name.len() {
            return Vec::new();
        }
        let mut r: Vec<(usize, usize)> = Vec::new();
        for w in &self.words {
            let mut from = 0;
            while let Some(at) = lower[from..].find(w.as_str()) {
                let a = from + at;
                r.push((a, a + w.len()));
                from = a + w.len().max(1);
            }
        }
        r.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (a, b) in r {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        merged.retain(|&(a, b)| name.is_char_boundary(a) && name.is_char_boundary(b));
        merged
    }

    fn priority(&self, i: usize) -> Option<Priority> {
        let n = &self.nodes[i];
        if n.file.is_some() {
            return Some(n.priority);
        }
        (n.total > 0 && !n.mixed).then_some(n.priority)
    }

    fn relayout(&mut self) {
        self.lines.clear();
        if !self.words.is_empty() {
            self.lines = (0..self.nodes.len())
                .filter(|&i| self.nodes[i].matched)
                .collect();
            return;
        }
        let mut i = 0;
        while i < self.nodes.len() {
            self.lines.push(i);
            let n = &self.nodes[i];
            i = if n.file.is_none() && !n.expanded {
                n.end
            } else {
                i + 1
            };
        }
    }

    fn state(&self, i: usize) -> u8 {
        let n = &self.nodes[i];
        if n.file.is_some() {
            return if n.checked { 2 } else { 0 };
        }
        match n.on {
            0 => 0,
            x if x == n.total => 2,
            _ => 1,
        }
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// One visible line. Cheap, so a list can ask only for the lines it shows.
    pub fn line(&self, k: usize) -> Option<Line> {
        let i = *self.lines.get(k)?;
        let n = &self.nodes[i];
        Some(Line {
            depth: n.depth,
            name: self.name(i).to_owned(),
            len: n.len,
            folder: n.file.is_none(),
            expanded: n.expanded || !self.words.is_empty(),
            checked: self.state(i),
            done: n.done,
            priority: self.priority(i),
            hits: self.hits(self.name(i)),
            selected: n.selected,
            cut: if n.file.is_some() { n.cut } else { 0 },
            from: n.file.and_then(|f| self.from.get(&f).cloned()),
        })
    }

    #[cfg(test)]
    pub fn lines(&self) -> impl Iterator<Item = Line> + '_ {
        (0..self.lines.len()).filter_map(|k| self.line(k))
    }

    /// Checkbox click on a visible line. A folder turns all its files on, or off if all were
    /// on; while searching too, everything in it.
    pub fn toggle(&mut self, line: usize) {
        let Some(&i) = self.lines.get(line) else {
            return;
        };
        let on = self.state(i) != 2;
        let end = self.nodes[i].end;
        for n in &mut self.nodes[i..end] {
            n.checked = on;
            // An unticked file shows as Skip; ticked again, it is back to Normal.
            if n.file.is_some() {
                if !on {
                    n.priority = Priority::Skip;
                } else if n.priority == Priority::Skip {
                    n.priority = Priority::Normal;
                }
            }
        }
        self.recount();
    }

    /// Add window: the priority of every file under a visible line. Skip unticks them,
    /// any other priority ticks them.
    pub fn set_priority(&mut self, line: usize, priority: Priority) {
        let Some(&i) = self.lines.get(line) else {
            return;
        };
        let end = self.nodes[i].end;
        for n in &mut self.nodes[i..end] {
            if n.file.is_some() {
                n.priority = priority;
                n.checked = priority != Priority::Skip;
            }
        }
        self.recount();
    }

    /// Add window: the ticked files with this priority, by index.
    pub fn files_with(&self, priority: Priority) -> Vec<usize> {
        let mut v: Vec<usize> = self
            .files()
            .filter(|n| n.checked && n.priority == priority)
            .filter_map(|n| n.file)
            .collect();
        v.sort_unstable();
        v
    }

    pub fn expand(&mut self, line: usize) {
        let Some(&i) = self.lines.get(line) else {
            return;
        };
        if self.nodes[i].file.is_none() {
            self.nodes[i].expanded = !self.nodes[i].expanded;
            if !self.nodes[i].expanded {
                // What is folded away can't stay picked unseen.
                let end = self.nodes[i].end;
                for n in &mut self.nodes[i + 1..end] {
                    n.selected = false;
                }
                self.picked = self.nodes.iter().filter(|n| n.selected).count();
            }
            self.relayout();
        }
    }

    /// Open (or fold) every folder under a visible folder line; the line itself stays open.
    pub fn expand_all(&mut self, line: usize, open: bool) {
        let Some(&i) = self.lines.get(line) else {
            return;
        };
        if self.nodes[i].file.is_some() {
            return;
        }
        let end = self.nodes[i].end;
        for n in &mut self.nodes[i + 1..end] {
            if n.file.is_none() {
                n.expanded = open;
            }
            if !open {
                n.selected = false;
            }
        }
        self.nodes[i].expanded = true;
        self.picked = self.nodes.iter().filter(|n| n.selected).count();
        self.relayout();
    }

    /// What the right-click menu says of the picked lines: how many files are under them,
    /// their bytes and bytes done, and their one priority (`None` when they differ).
    pub fn selected_summary(&self) -> (usize, u64, u64, Option<Priority>) {
        let mut out = (0, 0, 0, None);
        let mut first = true;
        let mut i = 0;
        while i < self.nodes.len() {
            if !self.nodes[i].selected {
                i += 1;
                continue;
            }
            let end = self.nodes[i].end.max(i + 1);
            for n in self.nodes[i..end].iter().filter(|n| n.file.is_some()) {
                out.0 += 1;
                out.1 += n.len;
                out.2 += n.done;
                if first {
                    out.3 = Some(n.priority);
                    first = false;
                } else if out.3 != Some(n.priority) {
                    out.3 = None;
                }
            }
            i = end;
        }
        out
    }

    /// For each picked line: a torrent file at or under it and how many folders up from
    /// that file the line is (0 when the line is the file).
    pub fn selected_anchors(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.nodes.len() {
            if !self.nodes[i].selected {
                i += 1;
                continue;
            }
            let end = self.nodes[i].end.max(i + 1);
            if let Some(f) = self.nodes[i..end].iter().find(|n| n.file.is_some()) {
                out.extend(f.file.map(|file| (file, f.depth - self.nodes[i].depth)));
            }
            i = end;
        }
        out
    }

    // ---- Selection (Files tab) ----

    pub fn clear_selection(&mut self) {
        if self.picked > 0 {
            for n in &mut self.nodes {
                n.selected = false;
            }
        }
        self.picked = 0;
        self.anchor = None;
    }

    /// A click on a visible line: alone, Ctrl adds or drops it, Shift takes the run
    /// from the last clicked line.
    pub fn select(&mut self, line: usize, ctrl: bool, shift: bool) {
        let Some(&i) = self.lines.get(line) else {
            return;
        };
        if shift
            && let Some(from) = self
                .anchor
                .and_then(|a| self.lines.iter().position(|&n| n == a))
        {
            if !ctrl {
                self.clear_selection();
            }
            let (a, b) = if from <= line {
                (from, line)
            } else {
                (line, from)
            };
            for k in a..=b {
                let n = self.lines[k];
                self.nodes[n].selected = true;
            }
            self.anchor = Some(self.lines[from]);
        } else if ctrl {
            self.nodes[i].selected = !self.nodes[i].selected;
            self.anchor = Some(i);
        } else {
            self.clear_selection();
            self.nodes[i].selected = true;
            self.anchor = Some(i);
        }
        self.picked = self.nodes.iter().filter(|n| n.selected).count();
    }

    /// Right-click: a line outside the selection becomes the selection.
    pub fn select_for_menu(&mut self, line: usize) {
        let Some(&i) = self.lines.get(line) else {
            return;
        };
        if !self.nodes[i].selected {
            self.select(line, false, false);
        }
    }

    /// Lines picked.
    pub fn selected_count(&self) -> usize {
        self.picked
    }

    /// The torrent file index when exactly one line is picked and it is a file.
    pub fn single_selected_file(&self) -> Option<usize> {
        if self.picked != 1 {
            return None;
        }
        self.nodes.iter().find(|n| n.selected).and_then(|n| n.file)
    }

    /// Name of the one picked line.
    pub fn single_selected_name(&self) -> Option<&str> {
        if self.picked != 1 {
            return None;
        }
        self.nodes
            .iter()
            .find(|n| n.selected)
            .map(|n| name_in(&self.names, n))
    }

    /// For the one picked line: a torrent file at or under it, and how many folders up
    /// from that file the line is (0 when the line is the file).
    pub fn selected_anchor_file(&self) -> Option<(usize, usize)> {
        if self.picked != 1 {
            return None;
        }
        let i = self.nodes.iter().position(|n| n.selected)?;
        let end = self.nodes[i].end.max(i + 1);
        let f = self.nodes[i..end].iter().find(|n| n.file.is_some())?;
        Some((f.file?, f.depth - self.nodes[i].depth))
    }

    /// Torrent file indexes under every picked line (a folder means everything in it),
    /// sorted, no repeats.
    pub fn selected_files(&self) -> Vec<usize> {
        if self.picked == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.nodes.len() {
            if self.nodes[i].selected {
                let end = self.nodes[i].end.max(i + 1);
                out.extend(self.nodes[i..end].iter().filter_map(|n| n.file));
                i = end;
            } else {
                i += 1;
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    // ---- Order (Files tab sort button) ----

    /// Sorts the siblings under every folder; the tree's shape stays the same. Returns
    /// whether any line moved.
    pub fn sort(&mut self, by: FileSort, desc: bool) -> bool {
        let mut order = Vec::with_capacity(self.nodes.len());
        self.sorted(0, self.nodes.len(), by, desc, &mut order);
        if order.iter().enumerate().all(|(k, &i)| k == i) {
            return false;
        }
        let mut new_of = vec![0; self.nodes.len()];
        for (k, &i) in order.iter().enumerate() {
            new_of[i] = k;
        }
        let mut nodes: Vec<Node> = order.iter().map(|&i| self.nodes[i]).collect();
        for (k, &i) in order.iter().enumerate() {
            // A subtree stays in one piece, so it ends where its last node now sits.
            let n = &self.nodes[i];
            nodes[k].end = if n.end > i + 1 {
                new_of[i] + (n.end - i)
            } else {
                k + 1
            };
        }
        self.nodes = nodes;
        self.anchor = self.anchor.map(|a| new_of[a]);
        self.relayout();
        true
    }

    /// Node indexes of `from..to` (one folder's contents) in sorted order, depth first.
    fn sorted(&self, from: usize, to: usize, by: FileSort, desc: bool, out: &mut Vec<usize>) {
        let mut kids = Vec::new();
        let mut i = from;
        while i < to {
            kids.push(i);
            i = self.nodes[i].end.max(i + 1);
        }
        kids.sort_by(|&a, &b| {
            let (x, y) = (&self.nodes[a], &self.nodes[b]);
            let by_name = || any_case(self.name(a), self.name(b));
            let o = match by {
                FileSort::Name => {
                    // Folders before files either way.
                    let folders = y.file.is_none().cmp(&x.file.is_none());
                    let o = by_name();
                    return folders.then(if desc { o.reverse() } else { o });
                }
                FileSort::Size => x.len.cmp(&y.len),
                FileSort::Progress => self.progress(a).total_cmp(&self.progress(b)),
                FileSort::Priority => self.rank(a).cmp(&self.rank(b)),
            };
            (if desc { o.reverse() } else { o }).then_with(by_name)
        });
        for k in kids {
            out.push(k);
            let end = self.nodes[k].end;
            if end > k + 1 {
                self.sorted(k + 1, end, by, desc, out);
            }
        }
    }

    fn progress(&self, i: usize) -> f64 {
        let n = &self.nodes[i];
        if n.len == 0 {
            1.0
        } else {
            n.done as f64 / n.len as f64
        }
    }

    /// Skip, mixed, Normal, High, Max.
    fn rank(&self, i: usize) -> u8 {
        match self.priority(i) {
            Some(Priority::Skip) => 0,
            None => 1,
            Some(Priority::Normal) => 2,
            Some(Priority::High) => 3,
            Some(Priority::Max) => 4,
        }
    }

    fn files(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(|n| n.file.is_some())
    }

    /// Files on Max still downloading: while there are any, the others wait.
    pub fn max_unfinished(&self) -> usize {
        self.files()
            .filter(|n| n.priority == Priority::Max && n.done < n.len)
            .count()
    }

    pub fn file_count(&self) -> usize {
        self.files().count()
    }

    pub fn checked_count(&self) -> usize {
        self.files().filter(|n| n.checked).count()
    }

    pub fn checked_bytes(&self) -> u64 {
        self.files().filter(|n| n.checked).map(|n| n.len).sum()
    }

    /// Bytes of every file, checked or not.
    pub fn total_bytes(&self) -> u64 {
        self.files().map(|n| n.len).sum()
    }

    /// Bytes done of the checked files.
    pub fn checked_done(&self) -> u64 {
        self.files()
            .filter(|n| n.checked)
            .map(|n| n.done.min(n.len))
            .sum()
    }

    /// `None` when every file is checked (download everything).
    pub fn only_files(&self) -> Option<Vec<usize>> {
        if self.checked_count() == self.file_count() {
            return None;
        }
        let mut v: Vec<usize> = self
            .files()
            .filter(|n| n.checked)
            .filter_map(|n| n.file)
            .collect();
        v.sort_unstable();
        Some(v)
    }
}

/// Batches name every file alike ("Starfall S2 - 01 (1080p).mkv", "Starfall S2 - 02 …"): finds
/// the start the files of each folder share, so the Files tab can say it once on the folder
/// and show the rest. Only where at least two files share at least a few letters, ending at a
/// break (a space, dash, dot, underscore or bracket), and each file keeps something of its own.
fn shared_starts(nodes: &mut [Node], names: &str) {
    const MIN: usize = 6;
    for i in 0..nodes.len() {
        if nodes[i].file.is_some() {
            continue;
        }
        let (depth, end) = (nodes[i].depth, nodes[i].end);
        let kids: Vec<usize> = (i + 1..end)
            .filter(|&k| nodes[k].depth == depth + 1 && nodes[k].file.is_some())
            .collect();
        if kids.len() < 2 {
            continue;
        }
        let name = |k: usize| name_in(names, &nodes[k]);
        let first = name(kids[0]);
        let mut common = first.len();
        for &k in &kids[1..] {
            let same = first
                .char_indices()
                .zip(name(k).chars())
                .find(|((_, a), b)| a != b)
                .map_or(first.len().min(name(k).len()), |((at, _), _)| at);
            common = common.min(same);
        }
        // Back to the last break, so a word or a number isn't cut in two.
        let cut = first[..common]
            .char_indices()
            .filter(|&(_, c)| matches!(c, ' ' | '-' | '_' | '.' | ']' | ')'))
            .map(|(at, c)| at + c.len_utf8())
            .next_back()
            .unwrap_or(0);
        let keeps_some = kids.iter().all(|&k| name(k).len() > cut + 1);
        if cut >= MIN && keeps_some && first[..cut].chars().count() >= MIN {
            nodes[i].cut = cut;
            for k in kids {
                nodes[k].cut = cut;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(index: usize, path: &str, len: u64) -> (PreviewFile, String) {
        (PreviewFile { index, len }, path.to_owned())
    }

    fn paths<'a>(of: impl IntoIterator<Item = &'a str>) -> Paths {
        let mut p = Paths::default();
        of.into_iter().for_each(|path| p.push(path.split('/')));
        p
    }

    fn new(files: &[(PreviewFile, String)], root: Option<&str>) -> FileTree {
        let list: Vec<PreviewFile> = files.iter().map(|f| f.0.clone()).collect();
        FileTree::new(&list, &paths(files.iter().map(|f| f.1.as_str())), root)
    }

    fn tree() -> FileTree {
        new(
            &[
                file(0, "images-train.tar", 24),
                file(1, "previews/a.png", 1),
                file(2, "previews/b.png", 2),
                file(3, "LICENSE.txt", 1),
            ],
            Some("Mirelle Dataset"),
        )
    }

    #[test]
    fn selection_click_ctrl_shift() {
        let mut t = tree();
        // Lines: 0 root, 1 previews, 2 a.png, 3 b.png, 4 images-train.tar, 5 LICENSE.txt
        t.select(2, false, false);
        assert_eq!(t.single_selected_file(), Some(1));
        t.select(5, false, true);
        assert_eq!(t.selected_count(), 4);
        assert_eq!(t.selected_files(), vec![0, 1, 2, 3]);
        t.select(3, true, false);
        assert_eq!(t.selected_files(), vec![0, 1, 3]);
        // A folder means everything in it.
        t.select(1, false, false);
        assert_eq!(t.selected_files(), vec![1, 2]);
        assert_eq!(t.single_selected_file(), None);
        // Right-click inside the selection keeps it; outside replaces it.
        t.select(4, true, false);
        t.select_for_menu(4);
        assert_eq!(t.selected_count(), 2);
        t.select_for_menu(5);
        assert_eq!(t.selected_files(), vec![3]);
        // Folding a folder drops what is inside it.
        t.select(2, false, false);
        t.expand(1);
        assert_eq!(t.selected_count(), 0);
    }

    #[test]
    fn shared_start_is_cut_off() {
        let t = new(
            &[
                file(0, "[Moonforge] Starfall S2 - 01 - Embers (1080p).mkv", 1),
                file(1, "[Moonforge] Starfall S2 - 02 - Ashes (1080p).mkv", 1),
                file(2, "[Moonforge] Starfall S2 - 10 - Tides (1080p).mkv", 1),
                file(3, "Extras/notes.txt", 1),
                file(4, "Extras/notes2.txt", 1),
            ],
            Some("Starfall S2"),
        );
        let lines: Vec<_> = t.lines().collect();
        // The episodes lose the start they share, cut at a break before the number.
        let ep = lines.iter().find(|l| l.name.contains("02")).unwrap();
        assert_eq!(&ep.name[ep.cut..], "02 - Ashes (1080p).mkv");
        // "notes" is too short to be worth saying apart.
        assert!(
            lines
                .iter()
                .filter(|l| l.name.starts_with("notes"))
                .all(|l| l.cut == 0)
        );
    }

    #[test]
    fn nothing_shared_between_different_names() {
        let t = new(
            &[file(0, "Mirelle.txt", 1), file(1, "Moonforge.txt", 1)],
            Some("Mix"),
        );
        assert!(t.lines().all(|l| l.cut == 0));
    }

    #[test]
    fn builds_folders_first() {
        let t = tree();
        let names: Vec<_> = t.lines().map(|l| (l.depth, l.name, l.len)).collect();
        assert_eq!(
            names,
            [
                (0, "Mirelle Dataset".to_owned(), 28),
                (1, "previews".to_owned(), 3),
                (2, "a.png".to_owned(), 1),
                (2, "b.png".to_owned(), 2),
                (1, "images-train.tar".to_owned(), 24),
                (1, "LICENSE.txt".to_owned(), 1),
            ]
        );
        assert_eq!(t.only_files(), None);
    }

    #[test]
    fn toggling() {
        let mut t = tree();
        t.toggle(1); // previews/ off
        assert_eq!(t.only_files(), Some(vec![0, 3]));
        assert_eq!(t.lines().next().unwrap().checked, 1);
        assert_eq!(t.checked_bytes(), 25);
        t.toggle(2); // a.png back on
        assert_eq!(t.lines().nth(1).unwrap().checked, 1);
        t.toggle(1); // previews/ partly on -> all on
        assert_eq!(t.only_files(), None);
        t.toggle(0); // everything off
        assert_eq!(t.checked_count(), 0);
        assert_eq!(t.only_files(), Some(vec![]));
    }

    #[test]
    fn priorities_when_adding() {
        let mut t = tree();
        // Lines: 0 root, 1 previews, 2 a.png, 3 b.png, 4 images-train.tar, 5 LICENSE.txt
        t.set_priority(1, Priority::High);
        t.set_priority(4, Priority::Max);
        assert_eq!(t.files_with(Priority::High), vec![1, 2]);
        assert_eq!(t.files_with(Priority::Max), vec![0]);
        assert_eq!(t.lines().nth(1).unwrap().priority, Some(Priority::High));
        assert_eq!(t.lines().next().unwrap().priority, None); // mixed
        // Skip unticks; an unticked file is no longer High.
        t.set_priority(3, Priority::Skip);
        assert_eq!(t.only_files(), Some(vec![0, 1, 3]));
        assert_eq!(t.files_with(Priority::High), vec![1]);
        // The checkbox: off shows Skip, on again is Normal.
        t.toggle(2);
        assert_eq!(t.lines().nth(2).unwrap().priority, Some(Priority::Skip));
        t.toggle(2);
        assert_eq!(t.lines().nth(2).unwrap().priority, Some(Priority::Normal));
        assert!(t.files_with(Priority::High).is_empty());
        // Any priority but Skip ticks a file again.
        t.set_priority(3, Priority::High);
        assert_eq!(t.only_files(), None);
        assert_eq!(t.files_with(Priority::High), vec![2]);
    }

    #[test]
    fn collapsing() {
        let mut t = tree();
        t.expand(1);
        assert_eq!(t.lines().count(), 4);
        t.expand(0);
        assert_eq!(t.lines().count(), 1);
    }

    #[test]
    fn files_tab_tree() {
        let f = |index, len, done, priority| File {
            index,
            len,
            done,
            priority,
            from: None,
        };
        let files = [
            f(0, 100, 50, Priority::High),
            f(1, 2, 2, Priority::Normal),
            f(2, 2, 2, Priority::Normal),
            f(3, 4, 0, Priority::Skip),
        ];
        let paths = paths([
            "starfall.iso",
            "sums/SHA256SUMS",
            "sums/SHA256SUMS.sig",
            "notes.txt",
        ]);
        let mut t = FileTree::from_files(&files, &paths, Some("starfall"));
        let lines: Vec<_> = t.lines().collect();
        assert_eq!(lines[0].done, 54);
        assert_eq!(lines[0].priority, None); // mixed
        assert_eq!(lines[0].checked, 1);
        assert_eq!(lines[1].name, "sums");
        assert_eq!(lines[1].priority, Some(Priority::Normal));
        assert_eq!(t.files_under(1), vec![1, 2]);
        t.expand(1);
        let mut files = files;
        files[3].priority = Priority::Normal;
        t.update(&files);
        assert!(t.same_files(&files));
        assert_eq!(t.lines().count(), 4);
        assert_eq!(t.lines().next().unwrap().checked, 2);
    }

    #[test]
    fn single_file() {
        let t = new(&[file(0, "Moonforge.iso", 9)], None);
        let l: Vec<_> = t.lines().collect();
        assert_eq!(l.len(), 1);
        assert!(!l[0].folder);
    }

    #[test]
    fn search_shows_matches_with_their_folders() {
        let files = [
            file(0, "Art/Moonforge cover.png", 10),
            file(1, "Art/Starfall map.png", 20),
            file(2, "Moonforge.epub", 30),
            file(3, "Notes.txt", 5),
        ];
        let mut t = new(&files, Some("Mirelle"));
        t.search("moonforge");
        let names: Vec<String> = t.lines().map(|l| l.name).collect();
        assert_eq!(
            names,
            ["Mirelle", "Art", "Moonforge cover.png", "Moonforge.epub"]
        );
        assert_eq!(t.match_count(), 2);
        let cover = t.lines().nth(2).unwrap();
        assert_eq!(cover.hits, [(0, 9)]);
        // A folder acts on everything in it, matched or not.
        assert_eq!(t.files_under(0), [0, 1, 2, 3]);
        assert_eq!(t.files_under(1), [0, 1]);
        assert_eq!(t.file_at(3), Some(2));
        assert_eq!(t.file_at(1), None);
        // Words can match the folder: "art png" finds both pictures.
        t.search("art PNG");
        assert_eq!(t.match_count(), 2);
        t.search("");
        assert!(!t.searching());
        assert_eq!(t.lines().count(), 6);
    }

    #[test]
    fn toggling_a_folder_while_searching_takes_all_its_files() {
        let files = [
            file(0, "Art/Moonforge cover.png", 10),
            file(1, "Art/Starfall map.png", 20),
            file(2, "Moonforge.epub", 30),
            file(3, "Notes.txt", 5),
        ];
        let mut t = new(&files, Some("Mirelle"));
        t.search("moonforge");
        t.toggle(1); // "Art", which shows only the Moonforge cover
        assert_eq!(t.only_files(), Some(vec![2, 3]));
        t.toggle(1);
        assert_eq!(t.only_files(), None);
    }

    #[test]
    fn big_tree_stays_quick() {
        let files: Vec<_> = (0..60_000)
            .map(|i| {
                file(
                    i,
                    &format!("disc {}/part {}/track {i}.flac", i % 50, i % 600),
                    1,
                )
            })
            .collect();
        let start = std::time::Instant::now();
        let mut t = new(&files, Some("Starfall"));
        let full: Vec<File> = files
            .iter()
            .map(|(f, _)| File {
                index: f.index,
                len: 1,
                done: 1,
                priority: Priority::Normal,
                from: (f.index == 0).then(|| "Moonforge".to_owned()),
            })
            .collect();
        t.update(&full);
        assert_eq!(
            t.from.get(&0).map(String::as_str),
            Some("Moonforge"),
            "reused file kept"
        );
        t.search("track 59999");
        let _ = t.line(0);
        // Was minutes (quadratic); now well under a second even in a debug build.
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert_eq!(t.match_count(), 1);
    }

    #[test]
    fn sort_keeps_subtrees_together() {
        let mut t = tree();
        let names = |t: &FileTree| t.lines().map(|l| l.name).collect::<Vec<_>>();
        // Lines: root, previews, a.png, b.png, images-train.tar, LICENSE.txt
        t.select(4, false, false);
        assert!(t.sort(FileSort::Size, true));
        assert_eq!(
            names(&t),
            [
                "Mirelle Dataset",
                "images-train.tar",
                "previews",
                "b.png",
                "a.png",
                "LICENSE.txt"
            ]
        );
        // The selection and the folders' extents move with their nodes.
        assert_eq!(t.single_selected_file(), Some(0));
        assert_eq!(t.files_under(2), vec![2, 1]);
        t.expand(2);
        assert_eq!(
            names(&t),
            [
                "Mirelle Dataset",
                "images-train.tar",
                "previews",
                "LICENSE.txt"
            ]
        );
        t.expand(2);
        // Name: folders first, A to Z; nothing moves the second time.
        assert!(t.sort(FileSort::Name, false));
        assert_eq!(
            names(&t),
            [
                "Mirelle Dataset",
                "previews",
                "a.png",
                "b.png",
                "images-train.tar",
                "LICENSE.txt"
            ]
        );
        assert!(!t.sort(FileSort::Name, false));
    }
}
