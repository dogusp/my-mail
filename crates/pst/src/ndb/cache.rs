//! What was read lately, in bounded memory.

use std::collections::HashMap;
use std::hash::Hash;
use std::mem;

/// Keeps between `size` and `2 * size` of what was used last. When the newer half is full, the older one
/// is forgotten: that is nearly as good as knowing the exact order and costs nothing.
#[derive(Debug)]
pub(crate) struct Cache<K, V> {
    size: usize,
    newer: HashMap<K, V>,
    older: HashMap<K, V>,
}

impl<K: Eq + Hash + Copy, V: Clone> Cache<K, V> {
    pub(crate) fn new(size: usize) -> Self {
        Self {
            size,
            newer: HashMap::new(),
            older: HashMap::new(),
        }
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<V> {
        if let Some(value) = self.newer.get(key) {
            return Some(value.clone());
        }
        let value = self.older.remove(key)?;
        self.put(*key, value.clone());
        Some(value)
    }

    pub(crate) fn put(&mut self, key: K, value: V) {
        if self.newer.len() >= self.size {
            self.older = mem::take(&mut self.newer);
        }
        self.newer.insert(key, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_used_stays_and_the_rest_goes() {
        let mut cache = Cache::new(2);
        cache.put(1, 'a');
        for key in 2..20 {
            cache.put(key, 'b');
            assert_eq!(cache.get(&1), Some('a'));
            assert!(cache.newer.len() + cache.older.len() <= 4);
        }
        assert_eq!(cache.get(&2), None);
        assert_eq!(cache.get(&19), Some('b'));
    }
}
