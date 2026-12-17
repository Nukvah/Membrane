//! A list model that reads a [`FileTree`] on demand, line by line.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use crate::view::Model;

use crate::tree::{FileTree, Line};

pub struct TreeModel<T> {
    pub tree: Rc<RefCell<FileTree>>,
    make: Box<dyn Fn(&Line) -> T>,
    /// The lines the window shows: the first and how many. A torrent can have tens of
    /// thousands of files, and the window gets every row of the model with each change, so a
    /// list that scrolls asks for only what is on screen. Every line until it asks.
    window: Cell<(usize, usize)>,
}

impl<T> TreeModel<T> {
    pub fn new(make: impl Fn(&Line) -> T + 'static) -> Self {
        Self {
            tree: Rc::default(),
            make: Box::new(make),
            window: Cell::new((0, usize::MAX)),
        }
    }

    /// Show `span` lines from line `from` on (see `window`).
    pub fn set_window(&self, from: usize, span: usize) {
        self.window.set((from, span));
    }

    /// The first line the model's rows start at.
    pub fn first(&self) -> usize {
        let total = self.total();
        self.window.get().0.min(total)
    }

    /// Every line of the tree, not only the window's.
    pub fn total(&self) -> usize {
        self.tree.try_borrow().map_or(0, |t| t.line_count())
    }

    /// The lines themselves changed (new tree, search, folder opened or closed). The window
    /// reads the rows again with its next update.
    pub fn reset(&self) {}

    /// Same lines, new values (progress, checkboxes).
    pub fn changed(&self) {}
}

impl<T: Clone + 'static> Model for TreeModel<T> {
    type Data = T;

    fn row_count(&self) -> usize {
        let (_, span) = self.window.get();
        (self.total() - self.first()).min(span)
    }

    fn row_data(&self, row: usize) -> Option<T> {
        let (_, span) = self.window.get();
        if row >= span {
            return None;
        }
        let t = self.tree.try_borrow().ok()?;
        t.line(self.first() + row).map(|l| (self.make)(&l))
    }
}
