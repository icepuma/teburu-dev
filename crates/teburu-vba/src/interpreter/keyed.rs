//! Storage of the VBA `Collection` object: ordered items with optional keys.

use super::{BTreeMap, Rc, Value};

#[derive(Debug, Clone)]
struct CollectionEntry {
    key: Option<Rc<str>>,
    item: Value,
}

/// Ordered items with an index over the case-folded keys.
#[derive(Debug, Clone, Default)]
pub(crate) struct CollectionInstance {
    entries: Vec<CollectionEntry>,
    /// Folded key to the last known position. The key set is always exact. A
    /// position goes stale when an earlier entry is added or removed.
    keys: BTreeMap<Rc<str>, usize>,
}

/// Folds a key. `Add`, `Item` and `Remove` must agree on key equality.
fn fold_key(key: &str) -> String {
    key.to_lowercase()
}

impl CollectionInstance {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn items(&self) -> impl Iterator<Item = &Value> {
        self.entries.iter().map(|entry| &entry.item)
    }

    pub(super) fn item(&self, position: usize) -> &Value {
        &self.entries[position].item
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.keys.contains_key(fold_key(key).as_str())
    }

    /// Finds a key. The search starts at the last known position and moves
    /// outward, so it costs as much as the entry has moved.
    pub(super) fn position(&mut self, key: &str) -> Option<usize> {
        let folded = fold_key(key);
        let (key, &hint) = self.keys.get_key_value(folded.as_str())?;
        let matches = |position: usize| {
            self.entries
                .get(position)
                .and_then(|entry| entry.key.as_ref())
                .is_some_and(|entry| Rc::ptr_eq(entry, key))
        };
        let position = (0..=self.entries.len()).find_map(|distance| {
            let before = hint.checked_sub(distance).filter(|at| matches(*at));
            before.or_else(|| Some(hint + distance).filter(|at| matches(*at)))
        })?;
        if position != hint {
            self.keys.insert(Rc::clone(key), position);
        }
        Some(position)
    }

    pub(super) fn insert(&mut self, position: usize, key: Option<&str>, item: Value) {
        let key = key.map(|key| Rc::from(fold_key(key)));
        if let Some(key) = &key {
            self.keys.insert(Rc::clone(key), position);
        }
        self.entries.insert(position, CollectionEntry { key, item });
    }

    pub(super) fn remove(&mut self, position: usize) {
        if let Some(key) = self.entries.remove(position).key {
            self.keys.remove(&key);
        }
    }

    /// Copies the collection with replaced items. Keys are immutable and stay
    /// shared.
    pub(crate) fn map_items(&self, mut map: impl FnMut(&Value) -> Value) -> Self {
        Self {
            entries: self
                .entries
                .iter()
                .map(|entry| CollectionEntry {
                    key: entry.key.clone(),
                    item: map(&entry.item),
                })
                .collect(),
            keys: self.keys.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_find_their_entries_after_moves() {
        let mut collection = CollectionInstance::default();
        let mut model: Vec<(String, i32)> = Vec::new();
        let mut state = 7usize;
        for id in 0..2000 {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
            if state.is_multiple_of(3) && !model.is_empty() {
                let at = state / 7 % model.len();
                collection.remove(at);
                model.remove(at);
            } else {
                let at = state / 7 % (model.len() + 1);
                collection.insert(at, Some(&format!("Key{id}")), Value::Long(id));
                model.insert(at, (format!("kEY{id}"), id));
            }
            if let Some((key, id)) = model.get(state / 11 % model.len().max(1)) {
                let position = collection.position(key).expect("key");
                assert_eq!(collection.item(position), &Value::Long(*id));
            }
        }
        assert_eq!(collection.len(), model.len());
        for (position, (key, _)) in model.iter().enumerate() {
            assert_eq!(collection.position(key), Some(position));
        }
        assert_eq!(collection.position("key-1"), None);
    }
}
