//! Remembers visited pages for the back and forward buttons.

/// The most pages to remember.
const LIMIT: usize = 50;

pub struct History<T> {
    back: Vec<T>,
    current: T,
    forward: Vec<T>,
}

impl<T: PartialEq> History<T> {
    pub fn new(start: T) -> Self {
        Self {
            back: Vec::new(),
            current: start,
            forward: Vec::new(),
        }
    }

    pub fn current(&self) -> &T {
        &self.current
    }

    /// Opens a page. Returns false if it was already open.
    pub fn visit(&mut self, page: T) -> bool {
        if page == self.current {
            return false;
        }
        self.back.push(std::mem::replace(&mut self.current, page));
        if self.back.len() > LIMIT {
            self.back.remove(0);
        }
        self.forward.clear();
        true
    }

    /// Swaps the open page for another one, without remembering it.
    pub fn replace(&mut self, page: T) {
        self.current = page;
    }

    /// Goes back one page. Returns false if there is none.
    pub fn go_back(&mut self) -> bool {
        let Some(page) = self.back.pop() else {
            return false;
        };
        self.forward
            .push(std::mem::replace(&mut self.current, page));
        true
    }

    /// Goes forward one page. Returns false if there is none.
    pub fn go_forward(&mut self) -> bool {
        let Some(page) = self.forward.pop() else {
            return false;
        };
        self.back.push(std::mem::replace(&mut self.current, page));
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_back_and_forward_until_a_new_page_is_opened() {
        let mut history = History::new("home");
        assert!(!history.go_back());
        history.visit("a");
        assert!(!history.visit("a"), "already there");
        history.visit("b");

        assert!(history.go_back() && history.go_back());
        assert_eq!(*history.current(), "home");
        assert!(!history.can_go_back());
        assert!(history.go_forward());
        assert_eq!(*history.current(), "a");

        history.visit("c");
        assert!(!history.can_go_forward());
        history.go_back();
        assert_eq!(*history.current(), "a");
    }

    #[test]
    fn forgets_the_oldest_pages() {
        let mut history = History::new(0);
        for page in 1..200 {
            history.visit(page);
        }
        while history.go_back() {}

        assert_eq!(*history.current(), 199 - LIMIT);
    }
}
