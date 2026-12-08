//! A list model that reads a [`FileTree`] on demand. The list view asks only for the rows
//! it shows, so a torrent with 60,000 files costs a screenful of rows, not 60,000.

use std::{cell::RefCell, rc::Rc};

use slint::{Model, ModelNotify, ModelTracker};

use crate::tree::{FileTree, Line};

pub struct TreeModel<T> {
    pub tree: Rc<RefCell<FileTree>>,
    make: Box<dyn Fn(&Line) -> T>,
    notify: ModelNotify,
}

impl<T> TreeModel<T> {
    pub fn new(make: impl Fn(&Line) -> T + 'static) -> Self {
        Self {
            tree: Rc::default(),
            make: Box::new(make),
            notify: ModelNotify::default(),
        }
    }

    /// The lines themselves changed (new tree, search, folder opened or closed).
    pub fn reset(&self) {
        self.notify.reset();
    }

    /// Same lines, new values (progress, checkboxes).
    pub fn changed(&self) {
        let n = self.tree.borrow().line_count();
        for i in 0..n {
            self.notify.row_changed(i);
        }
    }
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

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}
