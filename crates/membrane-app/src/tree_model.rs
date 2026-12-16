//! A list model that reads a [`FileTree`] on demand, line by line.

use std::{cell::RefCell, rc::Rc};

use crate::view::Model;

use crate::tree::{FileTree, Line};

pub struct TreeModel<T> {
    pub tree: Rc<RefCell<FileTree>>,
    make: Box<dyn Fn(&Line) -> T>,
}

impl<T> TreeModel<T> {
    pub fn new(make: impl Fn(&Line) -> T + 'static) -> Self {
        Self {
            tree: Rc::default(),
            make: Box::new(make),
        }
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
        self.tree.try_borrow().map_or(0, |t| t.line_count())
    }

    fn row_data(&self, row: usize) -> Option<T> {
        let t = self.tree.try_borrow().ok()?;
        t.line(row).map(|l| (self.make)(&l))
    }
}
