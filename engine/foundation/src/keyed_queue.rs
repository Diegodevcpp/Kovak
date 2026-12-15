//! Unique keyed FIFO lanes backed by reusable linked slots.
//!
//! Promotion, removal, and moving an entry to the front never duplicate
//! its value or shift the remaining lane. Keys name live entries only;
//! no public slot handles survive removal or reuse.

use std::collections::HashMap;
use std::hash::Hash;

const NONE: usize = usize::MAX;

struct Entry<K, V> {
    key: K,
    value: V,
    lane: usize,
    before: usize,
    after: usize,
}

struct Slot<K, V> {
    entry: Option<Entry<K, V>>,
    next_free: usize,
}

#[derive(Clone, Copy)]
struct Lane {
    first: usize,
    last: usize,
    len: usize,
}

impl Lane {
    const EMPTY: Self = Self {
        first: NONE,
        last: NONE,
        len: 0,
    };
}

/// Caller synchronization covers an operation; this type owns no locks.
pub struct KeyedQueue<K, V, const LANES: usize> {
    keys: Option<HashMap<K, usize>>,
    slots: Vec<Slot<K, V>>,
    lanes: [Lane; LANES],
    free: usize,
}

impl<K, V, const LANES: usize> Default for KeyedQueue<K, V, LANES> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V, const LANES: usize> KeyedQueue<K, V, LANES> {
    pub const fn new() -> Self {
        Self {
            keys: None,
            slots: Vec::new(),
            lanes: [Lane::EMPTY; LANES],
            free: NONE,
        }
    }

    pub fn len(&self) -> usize {
        self.keys.as_ref().map_or(0, HashMap::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn lane_len(&self, lane: usize) -> usize {
        self.lanes[lane].len
    }

    pub fn front(&self, lane: usize) -> Option<(&K, &V)> {
        self.at(self.lanes[lane].first)
            .map(|entry| (&entry.key, &entry.value))
    }

    pub fn iter(&self, lane: usize) -> Iter<'_, K, V, LANES> {
        Iter {
            queue: self,
            next: self.lanes[lane].first,
            left: self.lanes[lane].len,
        }
    }

    /// Allocated slot count, useful when checking bounded reuse behavior.
    pub fn slot_capacity(&self) -> usize {
        self.slots.len()
    }

    fn at(&self, slot: usize) -> Option<&Entry<K, V>> {
        self.slots.get(slot)?.entry.as_ref()
    }

    fn entry(&mut self, slot: usize) -> &mut Entry<K, V> {
        self.slots[slot]
            .entry
            .as_mut()
            .expect("linked slot is occupied")
    }

    fn detach(&mut self, slot: usize) {
        let entry = self.at(slot).expect("detaching a live slot");
        let (lane, before, after) = (entry.lane, entry.before, entry.after);
        if before == NONE {
            self.lanes[lane].first = after
        } else {
            self.entry(before).after = after
        }
        if after == NONE {
            self.lanes[lane].last = before
        } else {
            self.entry(after).before = before
        }
        self.lanes[lane].len -= 1;
    }

    fn attach(&mut self, slot: usize, lane: usize, front: bool) {
        let old = self.lanes[lane];
        let entry = self.entry(slot);
        entry.lane = lane;
        entry.before = if front { NONE } else { old.last };
        entry.after = if front { old.first } else { NONE };
        if old.len == 0 {
            self.lanes[lane].first = slot;
            self.lanes[lane].last = slot;
        } else if front {
            self.entry(old.first).before = slot;
            self.lanes[lane].first = slot;
        } else {
            self.entry(old.last).after = slot;
            self.lanes[lane].last = slot;
        }
        self.lanes[lane].len += 1;
    }
}

impl<K: Copy + Eq + Hash, V, const LANES: usize> KeyedQueue<K, V, LANES> {
    pub fn get(&self, key: &K) -> Option<&V> {
        let slot = *self.keys.as_ref()?.get(key)?;
        self.at(slot).map(|entry| &entry.value)
    }

    pub fn lane_of(&self, key: &K) -> Option<usize> {
        let slot = *self.keys.as_ref()?.get(key)?;
        self.at(slot).map(|entry| entry.lane)
    }

    /// A lookup hint, never an ownership handle. Reuse must validate the
    /// key because removed slots may now belong to unrelated work.
    pub fn hint_for(&self, key: &K) -> Option<usize> {
        self.keys.as_ref()?.get(key).copied()
    }

    /// Insert a new entry or replace and move an existing entry to the back.
    /// The old value is returned so callers can destroy it outside their lock.
    pub fn push_back(&mut self, lane: usize, key: K, value: V) -> Option<V> {
        assert!(lane < LANES);
        if let Some(slot) = self.keys.as_ref().and_then(|keys| keys.get(&key)).copied() {
            self.detach(slot);
            let old = std::mem::replace(&mut self.entry(slot).value, value);
            self.attach(slot, lane, false);
            return Some(old);
        }
        let entry = Entry {
            key,
            value,
            lane,
            before: NONE,
            after: NONE,
        };
        let slot = if self.free == NONE {
            self.slots.push(Slot {
                entry: Some(entry),
                next_free: NONE,
            });
            self.slots.len() - 1
        } else {
            let slot = self.free;
            self.free = self.slots[slot].next_free;
            self.slots[slot].entry = Some(entry);
            self.slots[slot].next_free = NONE;
            slot
        };
        self.keys.get_or_insert_with(HashMap::new).insert(key, slot);
        self.attach(slot, lane, false);
        None
    }

    /// Move an existing entry, preserving its value and slot allocation.
    pub fn move_to(&mut self, key: &K, lane: usize, front: bool) -> bool {
        assert!(lane < LANES);
        let Some(slot) = self.keys.as_ref().and_then(|keys| keys.get(key)).copied() else {
            return false;
        };
        self.move_with_hint(slot, key, lane, front)
    }

    /// Avoid repeated hashing for owners that already know their slot.
    /// A stale hint is harmless and can be followed by a normal lookup.
    pub fn move_with_hint(&mut self, slot: usize, key: &K, lane: usize, front: bool) -> bool {
        assert!(lane < LANES);
        if !self.at(slot).is_some_and(|entry| entry.key == *key) {
            return false;
        }
        let entry = self.at(slot).expect("indexed slot is occupied");
        if entry.lane == lane
            && if front {
                entry.before == NONE
            } else {
                entry.after == NONE
            }
        {
            return true;
        }
        self.detach(slot);
        self.attach(slot, lane, front);
        true
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let slot = self.keys.as_mut()?.remove(key)?;
        self.detach(slot);
        let entry = self.slots[slot]
            .entry
            .take()
            .expect("removed slot is occupied");
        self.slots[slot].next_free = self.free;
        self.free = slot;
        Some(entry.value)
    }

    pub fn pop_front(&mut self, lane: usize) -> Option<(K, V)> {
        let key = *self.front(lane)?.0;
        self.remove(&key).map(|value| (key, value))
    }

    /// Select without moving skipped entries or invalidating lane order.
    pub fn find_key(
        &self,
        lane: usize,
        limit: usize,
        mut predicate: impl FnMut(&V) -> bool,
    ) -> Option<K> {
        self.iter(lane)
            .take(limit)
            .find_map(|(key, value)| predicate(value).then_some(*key))
    }
}

pub struct Iter<'a, K, V, const LANES: usize> {
    queue: &'a KeyedQueue<K, V, LANES>,
    next: usize,
    left: usize,
}

impl<'a, K, V, const LANES: usize> Iterator for Iter<'a, K, V, LANES> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        let entry = self
            .queue
            .at(self.next)
            .expect("iterator follows live links");
        self.next = entry.after;
        self.left -= 1;
        Some((&entry.key, &entry.value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<K, V, const LANES: usize> ExactSizeIterator for Iter<'_, K, V, LANES> {}
impl<K, V, const LANES: usize> std::iter::FusedIterator for Iter<'_, K, V, LANES> {}

#[cfg(test)]
#[path = "keyed_queue/tests.rs"]
mod tests;
