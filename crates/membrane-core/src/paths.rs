//! The paths of many files in a few blocks of memory.

/// Paths inside a torrent, in the order they were added.
///
/// A torrent can have tens of thousands of files. As a list of strings each, their paths
/// are hundreds of thousands of small blocks, slow to make, and the allocator (Windows' above
/// all) keeps much of the room after they are freed. Here they are one text and two lists of
/// numbers, which go back to the system whole.
#[derive(Debug, Clone, Default)]
pub struct Paths {
    /// Every folder and file name, one after the other.
    text: String,
    /// Where each name ends in `text`.
    names: Vec<u32>,
    /// Where each path ends in `names`.
    ends: Vec<u32>,
}

impl Paths {
    /// Adds a path, one name per folder level, the file's own last.
    pub fn push<S: AsRef<str>>(&mut self, path: impl IntoIterator<Item = S>) {
        for name in path {
            self.text.push_str(name.as_ref());
            // The names come from a .torrent, which is nowhere near 4 GB.
            self.names.push(self.text.len() as u32);
        }
        self.ends.push(self.names.len() as u32);
    }

    /// How many paths there are.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The names of path `k`, from the outermost folder to the file. None when there is no
    /// such path.
    pub fn get(&self, k: usize) -> impl DoubleEndedIterator<Item = &str> {
        let start = |ends: &[u32], k: usize| k.checked_sub(1).map_or(0, |p| ends[p] as usize);
        let range = match self.ends.get(k) {
            Some(&end) => start(&self.ends, k)..end as usize,
            None => 0..0,
        };
        range.map(move |n| &self.text[start(&self.names, n)..self.names[n] as usize])
    }

    /// Gives back the room kept for more paths.
    pub fn shrink_to_fit(&mut self) {
        self.text.shrink_to_fit();
        self.names.shrink_to_fit();
        self.ends.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_back_what_was_put_in() {
        let mut p = Paths::default();
        assert!(p.is_empty());
        p.push(["Starfall", "disc 1", "Émbers.flac"]);
        p.push(Vec::<String>::new());
        p.push(["", "notes.txt"]);
        p.push([String::from("cover.png")]);
        let all: Vec<Vec<&str>> = (0..p.len()).map(|k| p.get(k).collect()).collect();
        assert_eq!(
            all,
            [
                vec!["Starfall", "disc 1", "Émbers.flac"],
                vec![],
                vec!["", "notes.txt"],
                vec!["cover.png"],
            ]
        );
        assert_eq!(p.get(0).next_back(), Some("Émbers.flac"));
        assert_eq!(p.get(9).count(), 0);
    }
}
