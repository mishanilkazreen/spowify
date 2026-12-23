//! List models that build a row only when the list view asks for it, so that
//! only the covers on screen are fetched.

use std::any::Any;
use std::cell::{Ref, RefCell};

use slint::{Model, ModelNotify, ModelTracker};

pub struct Rows<T, R> {
    items: RefCell<Vec<T>>,
    row: Box<dyn Fn(&T) -> R>,
    notify: ModelNotify,
}

impl<T: 'static, R: 'static> Rows<T, R> {
    pub fn new(row: impl Fn(&T) -> R + 'static) -> Self {
        Self {
            items: RefCell::default(),
            row: Box::new(row),
            notify: ModelNotify::default(),
        }
    }

    pub fn items(&self) -> Ref<'_, Vec<T>> {
        self.items.borrow()
    }

    pub fn extend(&self, more: Vec<T>) {
        if more.is_empty() {
            return;
        }
        let added = more.len();
        let start = self.items.borrow().len();
        self.items.borrow_mut().extend(more);
        self.notify.row_added(start, added);
    }

    pub fn replace(&self, items: Vec<T>) {
        *self.items.borrow_mut() = items;
        self.notify.reset();
    }

    /// Rebuilds the rows whose item matches.
    pub fn refresh(&self, matches: impl Fn(&T) -> bool) {
        let changed: Vec<usize> = self
            .items
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(index, item)| matches(item).then_some(index))
            .collect();
        for index in changed {
            self.notify.row_changed(index);
        }
    }
}

impl<T: 'static, R: 'static> Model for Rows<T, R> {
    type Data = R;

    fn row_count(&self) -> usize {
        self.items.borrow().len()
    }

    fn row_data(&self, index: usize) -> Option<R> {
        self.items.borrow().get(index).map(&self.row)
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
