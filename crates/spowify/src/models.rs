//! List models that build each row only when it is shown, so that only visible covers are loaded.

use std::any::Any;
use std::cell::{Ref, RefCell};
use std::rc::Rc;

use slint::{Model, ModelNotify, ModelTracker};

pub struct Rows<T, R> {
    items: RefCell<Vec<Rc<T>>>,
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

    pub fn items(&self) -> Ref<'_, Vec<Rc<T>>> {
        self.items.borrow()
    }

    pub fn get(&self, index: i32) -> Option<Rc<T>> {
        let index = usize::try_from(index).ok()?;
        self.items.borrow().get(index).cloned()
    }

    /// Replaces the items. If new ones were only added at the end, existing rows aren't redrawn.
    pub fn show(&self, items: Vec<Rc<T>>) {
        let before = self.items.borrow().len();
        let grows = items.len() >= before
            && self
                .items
                .borrow()
                .iter()
                .zip(&items)
                .all(|(old, new)| Rc::ptr_eq(old, new));
        let added = items.len().saturating_sub(before);
        *self.items.borrow_mut() = items;
        if !grows {
            self.notify.reset();
        } else if added > 0 {
            self.notify.row_added(before, added);
        }
    }

    /// Redraws the rows whose item matches.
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
        self.items.borrow().get(index).map(|item| (self.row)(item))
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
