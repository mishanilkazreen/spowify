//! Keeps the last opened pages in memory, so that they open at once.

use std::collections::VecDeque;

/// The most pages to keep.
const LIMIT: usize = 20;

pub struct Recent<K, V> {
    /// The newest page comes first.
    pages: VecDeque<(K, V)>,
}

impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Self {
            pages: VecDeque::new(),
        }
    }
}

impl<K: PartialEq, V> Recent<K, V> {
    pub fn put(&mut self, key: K, page: V) {
        self.take(&key);
        self.pages.push_front((key, page));
        self.pages.truncate(LIMIT);
    }

    /// Returns a page and forgets it.
    pub fn take(&mut self, key: &K) -> Option<V> {
        let index = self.pages.iter().position(|(other, _)| other == key)?;
        self.pages.remove(index).map(|(_, page)| page)
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let mut pages = self.pages.iter_mut();
        pages.find(|(other, _)| other == key).map(|(_, page)| page)
    }

    /// Lists the pages, newest first.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.pages.iter().map(|(key, page)| (key, page))
    }

    pub fn clear(&mut self) {
        self.pages.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_limited_number_and_drops_the_oldest() {
        let mut recent = Recent::default();
        for n in 0..LIMIT {
            recent.put(n, n * 10);
        }
        recent.put(0, 5);
        recent.put(LIMIT, 7);

        assert_eq!(recent.pages.len(), LIMIT);
        assert_eq!(recent.take(&0), Some(5));
        assert_eq!(recent.take(&0), None);
        assert_eq!(recent.take(&1), None, "the oldest one");
        assert_eq!(recent.get_mut(&2), Some(&mut 20));

        recent.clear();
        assert_eq!(recent.take(&2), None);
    }
}
