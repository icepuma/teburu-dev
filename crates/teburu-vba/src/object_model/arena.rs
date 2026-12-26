//! Slot reclamation and deterministic dictionary index helpers for
//! [`ObjectModelState`].

use std::collections::{BTreeMap, BTreeSet};

use super::{DictIndex, DictionaryState, HostObject, ObjectModelState, Value};

impl ObjectModelState {
    pub(crate) const fn live_object_count(&self) -> usize {
        self.live_objects
    }

    /// Temporarily removes the object at `index` so callers can inspect or
    /// mutate it alongside `&mut self` without cloning heavy payloads.
    pub(crate) fn take_object(&mut self, index: usize) -> Option<HostObject> {
        self.objects.get_mut(index)?.take()
    }

    /// Restores an object previously removed with [`Self::take_object`].
    pub(crate) fn put_object(&mut self, index: usize, object: HostObject) {
        if let Some(slot) = self.objects.get_mut(index) {
            *slot = Some(object);
        }
    }

    /// Releases a strictly-ephemeral host-object slot for immediate reuse.
    pub(crate) fn release(&mut self, index: usize) {
        if let Some(slot) = self.objects.get_mut(index)
            && slot.take().is_some()
        {
            self.live_objects = self.live_objects.saturating_sub(1);
            self.free_slots.push(index);
            self.dict_indexes.remove(&index);
        }
    }

    /// Reclaims host-object slots not in `reachable` (preserving active chart
    /// and `SortField` identity slots).
    pub(crate) fn reclaim_unreachable(&mut self, reachable: &BTreeSet<usize>) {
        let mut keep = reachable.clone();
        if let Some(active) = self.active_chart {
            keep.insert(active);
        }
        for sort in self.sorts.values() {
            keep.extend(sort.field_ids());
        }
        for &id in reachable {
            if let Some(Some(HostObject::SortField { id: origin, .. })) = self.objects.get(id) {
                keep.insert(*origin);
            }
        }
        for (index, slot) in self.objects.iter_mut().enumerate() {
            if slot.is_some() && !keep.contains(&index) {
                *slot = None;
                self.live_objects = self.live_objects.saturating_sub(1);
                self.free_slots.push(index);
                self.dict_indexes.remove(&index);
            }
        }
    }

    pub(crate) const fn enter_dict_slot(&mut self, index: usize) -> Option<usize> {
        let prev = self.active_dict_slot;
        self.active_dict_slot = Some(index);
        prev
    }

    pub(crate) const fn leave_dict_slot(&mut self, prev: Option<usize>) {
        self.active_dict_slot = prev;
    }

    pub(super) fn dict_position(
        &mut self,
        dictionary: &DictionaryState,
        key: &str,
    ) -> Option<usize> {
        let Some(slot) = self.active_dict_slot else {
            return dictionary.position(key);
        };
        let norm_key = if dictionary.compare_mode == 1 {
            key.to_ascii_lowercase()
        } else {
            key.to_string()
        };
        let needs_rebuild = !self.dict_indexes.get(&slot).is_some_and(|index| {
            index.compare_mode == dictionary.compare_mode
                && index.entries_len == dictionary.entries.len()
        });
        if needs_rebuild {
            self.rebuild_dict_index(slot, dictionary);
        }
        let candidate = self
            .dict_indexes
            .get(&slot)
            .and_then(|index| index.positions.get(&norm_key).copied());
        if let Some(pos) = candidate {
            if dictionary
                .entries
                .get(pos)
                .is_some_and(|(existing, _)| dictionary.key_matches(existing, key))
            {
                return Some(pos);
            }
            self.rebuild_dict_index(slot, dictionary);
            return self
                .dict_indexes
                .get(&slot)
                .and_then(|index| index.positions.get(&norm_key).copied());
        }
        None
    }

    fn rebuild_dict_index(&mut self, slot: usize, dictionary: &DictionaryState) {
        let mut positions = BTreeMap::new();
        for (pos, (existing, _)) in dictionary.entries.iter().enumerate() {
            let norm = if dictionary.compare_mode == 1 {
                existing.to_ascii_lowercase()
            } else {
                existing.clone()
            };
            positions.entry(norm).or_insert(pos);
        }
        self.dict_indexes.insert(
            slot,
            DictIndex {
                compare_mode: dictionary.compare_mode,
                entries_len: dictionary.entries.len(),
                positions,
            },
        );
    }

    pub(super) fn dict_record_insert(
        &mut self,
        dictionary: &DictionaryState,
        key: &str,
        pos: usize,
    ) {
        let Some(slot) = self.active_dict_slot else {
            return;
        };
        if let Some(index) = self.dict_indexes.get_mut(&slot)
            && index.compare_mode == dictionary.compare_mode
            && index.entries_len + 1 == dictionary.entries.len()
        {
            let norm = if dictionary.compare_mode == 1 {
                key.to_ascii_lowercase()
            } else {
                key.to_string()
            };
            index.positions.entry(norm).or_insert(pos);
            index.entries_len = dictionary.entries.len();
        } else {
            self.dict_indexes.remove(&slot);
        }
    }

    pub(super) fn dict_invalidate(&mut self) {
        if let Some(slot) = self.active_dict_slot {
            self.dict_indexes.remove(&slot);
        }
    }

    /// Deep-clones the object-model arena, routing values stored in
    /// `Scripting.Dictionary` entries (and child workbooks) through
    /// `clone_value` so snapshot capture/restore never shares mutable
    /// `Array`/`Udt` handles.
    pub(crate) fn deep_clone_with(&self, clone_value: &mut impl FnMut(&Value) -> Value) -> Self {
        let objects = self
            .objects
            .iter()
            .map(|slot| {
                slot.as_ref().map(|object| match object {
                    HostObject::Dictionary(dictionary) => {
                        let entries = dictionary
                            .entries
                            .iter()
                            .map(|(key, value)| (key.clone(), clone_value(value)))
                            .collect();
                        HostObject::Dictionary(DictionaryState {
                            entries,
                            compare_mode: dictionary.compare_mode,
                            max_entries: dictionary.max_entries,
                        })
                    }
                    other => other.clone(),
                })
            })
            .collect();
        Self {
            books: self.books.deep_clone_with(clone_value),
            services: self.services.clone(),
            output: self.output.clone(),
            enabled: self.enabled,
            host: self.host.clone_box(),
            app: self.app.clone(),
            visible: self.visible,
            window_state: self.window_state,
            active_chart: self.active_chart,
            search: self.search,
            formats: self.formats.clone(),
            sorts: self.sorts.clone(),
            objects,
            free_slots: self.free_slots.clone(),
            live_objects: self.live_objects,
            dict_indexes: self.dict_indexes.clone(),
            active_dict_slot: None,
            forms: self.forms.clone(),
            form_state: self.form_state.clone(),
            form_order: self.form_order.clone(),
            creation_count: self.creation_count,
        }
    }
}
