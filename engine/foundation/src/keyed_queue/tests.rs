use super::*;
use std::collections::{HashSet, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

fn invariant<K: Copy + Eq + Hash + std::fmt::Debug, V, const N: usize>(
    queue: &KeyedQueue<K, V, N>,
) {
    let mut linked = HashSet::new();
    for (lane, links) in queue.lanes.iter().enumerate() {
        let mut previous = NONE;
        let mut current = links.first;
        let mut len = 0;
        while current != NONE {
            assert!(linked.insert(current), "a slot cannot appear twice");
            let entry = queue.at(current).expect("lane contains a live slot");
            assert_eq!(entry.before, previous);
            assert_eq!(entry.lane, lane);
            assert_eq!(queue.keys.as_ref().unwrap()[&entry.key], current);
            previous = current;
            current = entry.after;
            len += 1;
            assert!(len <= queue.slots.len(), "lane cycle");
        }
        assert_eq!(previous, links.last);
        assert_eq!(len, links.len);
        assert_eq!(queue.iter(lane).count(), len);
    }
    let mut free = HashSet::new();
    let mut current = queue.free;
    while current != NONE {
        assert!(free.insert(current), "free list cycle");
        assert!(!linked.contains(&current));
        assert!(queue.slots[current].entry.is_none());
        current = queue.slots[current].next_free;
    }
    assert_eq!(linked.len(), queue.len());
    assert_eq!(linked.len() + free.len(), queue.slots.len());
    for (key, &slot) in queue.keys.iter().flat_map(|keys| keys.iter()) {
        assert!(linked.contains(&slot));
        assert_eq!(&queue.at(slot).unwrap().key, key);
    }
}

#[test]
fn empty_lanes_and_iterators_are_consistent() {
    let queue = KeyedQueue::<u32, u32, 6>::new();
    assert!(queue.is_empty());
    for lane in 0..6 {
        assert_eq!(queue.front(lane), None);
        assert_eq!(queue.lane_len(lane), 0);
        let mut iterator = queue.iter(lane);
        assert_eq!(iterator.size_hint(), (0, Some(0)));
        assert_eq!(iterator.next(), None);
        assert_eq!(iterator.next(), None);
    }
    invariant(&queue);
}

#[test]
fn lane_fifo_and_middle_removal_keep_other_entries_in_order() {
    let mut queue = KeyedQueue::<u32, u32, 3>::new();
    for lane in 0..3 {
        for i in 0..8 {
            let key = lane as u32 * 8 + i;
            assert_eq!(queue.push_back(lane, key, key * 2), None);
        }
    }
    assert_eq!(queue.remove(&11), Some(22));
    assert_eq!(queue.remove(&8), Some(16));
    assert_eq!(queue.remove(&15), Some(30));
    assert_eq!(
        queue.iter(1).map(|(&key, _)| key).collect::<Vec<_>>(),
        [9, 10, 12, 13, 14]
    );
    assert_eq!(queue.len(), 21);
    invariant(&queue);
    for lane in [2, 0, 1] {
        let expected = queue.iter(lane).map(|(&k, &v)| (k, v)).collect::<Vec<_>>();
        let actual = std::iter::from_fn(|| queue.pop_front(lane)).collect::<Vec<_>>();
        assert_eq!(actual, expected);
        invariant(&queue);
    }
    assert!(queue.is_empty());
}

#[test]
fn promotion_and_bumps_never_duplicate_values_or_slots() {
    let mut queue = KeyedQueue::<u32, u32, 3>::new();
    for i in 0..5 {
        queue.push_back(0, i, i);
    }
    for _ in 0..1000 {
        assert!(queue.move_to(&2, 1, false));
        assert!(queue.move_to(&2, 1, true));
        assert!(queue.move_to(&2, 0, false));
    }
    assert_eq!(queue.len(), 5);
    assert_eq!(queue.slot_capacity(), 5);
    assert_eq!(queue.lane_len(1), 0);
    assert_eq!(queue.lane_of(&2), Some(0));
    assert_eq!(
        queue.iter(0).map(|(&k, _)| k).collect::<Vec<_>>(),
        [0, 1, 3, 4, 2]
    );
    assert_eq!(queue.push_back(2, 2, 200), Some(2));
    assert_eq!(queue.get(&2), Some(&200));
    assert_eq!(queue.lane_of(&2), Some(2));
    assert!(!queue.move_to(&999, 0, true));
    assert_eq!(queue.remove(&999), None);
    invariant(&queue);
}

#[test]
fn retired_slots_are_reused_with_new_keys_and_links() {
    let mut queue = KeyedQueue::<usize, usize, 2>::new();
    for round in 0..100 {
        for item in 0..128 {
            queue.push_back(item % 2, round * 128 + item, item);
        }
        assert_eq!(queue.slot_capacity(), 128);
        for item in (0..128).rev() {
            assert_eq!(queue.remove(&(round * 128 + item)), Some(item));
        }
        assert!(queue.is_empty());
        invariant(&queue);
    }
}

#[test]
fn bounded_lookahead_leaves_skipped_entries_in_place() {
    let mut queue = KeyedQueue::<u32, u32, 1>::new();
    for i in 0..300 {
        queue.push_back(0, i, i);
    }
    assert_eq!(queue.find_key(0, 0, |_| true), None);
    assert_eq!(queue.find_key(0, 256, |v| *v == 256), None);
    assert_eq!(queue.find_key(0, 257, |v| *v == 256), Some(256));
    assert_eq!(queue.find_key(0, 256, |v| *v == 255), Some(255));
    assert_eq!(queue.remove(&255), Some(255));
    assert_eq!(queue.front(0), Some((&0, &0)));
    assert_eq!(queue.find_key(0, 256, |v| *v == 256), Some(256));
    invariant(&queue);
}

#[test]
fn iteration_has_an_exact_remaining_size_and_is_fused() {
    let mut queue = KeyedQueue::<u8, u8, 1>::new();
    for i in 0..10 {
        queue.push_back(0, i, i);
    }
    let mut iter = queue.iter(0);
    for left in (1..=10).rev() {
        assert_eq!(iter.len(), left);
        assert_eq!(iter.size_hint(), (left, Some(left)));
        assert!(iter.next().is_some());
    }
    assert_eq!(iter.len(), 0);
    assert_eq!(iter.next(), None);
    assert_eq!(iter.next(), None);
}

#[test]
fn replaced_and_removed_values_are_returned_without_dropping_under_the_callers_lock() {
    struct Probe(Arc<AtomicUsize>);
    impl Drop for Probe {
        fn drop(&mut self) {
            self.0.fetch_add(1, Relaxed);
        }
    }
    let drops = Arc::new(AtomicUsize::new(0));
    let mut queue = KeyedQueue::<u8, Probe, 2>::new();
    queue.push_back(0, 1, Probe(drops.clone()));
    let old = queue.push_back(1, 1, Probe(drops.clone()));
    assert_eq!(drops.load(Relaxed), 0);
    let removed = queue.remove(&1);
    assert_eq!(drops.load(Relaxed), 0);
    drop((removed, old));
    assert_eq!(drops.load(Relaxed), 2);
    invariant(&queue);
}

#[test]
fn invalid_lane_panics_before_removing_or_replacing_existing_work() {
    let mut queue = KeyedQueue::<u32, u32, 2>::new();
    queue.push_back(0, 7, 8);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| queue.push_back(2, 7, 9)))
            .is_err()
    );
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| queue.move_to(&7, 2, true)))
            .is_err()
    );
    assert_eq!(queue.get(&7), Some(&8));
    invariant(&queue);
}

#[test]
fn hash_collisions_do_not_alias_entries() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Key(u32);
    impl Hash for Key {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            0u8.hash(state)
        }
    }
    let mut queue = KeyedQueue::<Key, u32, 2>::new();
    for i in 0..256 {
        queue.push_back(i as usize % 2, Key(i), i);
    }
    for i in 0..256 {
        assert_eq!(queue.get(&Key(i)), Some(&i))
    }
    for i in (0..256).step_by(3) {
        assert_eq!(queue.remove(&Key(i)), Some(i))
    }
    invariant(&queue);
}

#[test]
fn stale_hints_never_move_a_reused_slots_new_owner() {
    let mut queue = KeyedQueue::<u32, u32, 2>::new();
    queue.push_back(0, 1, 10);
    let old = queue.hint_for(&1).unwrap();
    queue.remove(&1);
    queue.push_back(0, 2, 20);
    assert_eq!(queue.hint_for(&2), Some(old));
    assert!(!queue.move_with_hint(old, &1, 1, true));
    assert!(!queue.move_with_hint(usize::MAX, &2, 1, true));
    assert_eq!(queue.lane_of(&2), Some(0));
    assert!(queue.move_with_hint(old, &2, 1, true));
    assert_eq!(queue.lane_of(&2), Some(1));
    invariant(&queue);
}

#[test]
fn randomized_operations_match_independent_fifo_lanes() {
    let mut queue = KeyedQueue::<usize, u64, 6>::new();
    let mut reference: [VecDeque<(usize, u64)>; 6] = std::array::from_fn(|_| VecDeque::new());
    let mut seed = 0xd131_0ba6_98df_b5acu64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for turn in 0..100_000 {
        let value = next();
        let key = value as usize % 512;
        let lane = (value >> 16) as usize % 6;
        let existing = reference
            .iter()
            .enumerate()
            .find_map(|(lane, q)| q.iter().position(|&(k, _)| k == key).map(|at| (lane, at)));
        match (value >> 32) % 6 {
            0 | 1 => {
                let old = existing
                    .and_then(|(lane, at)| reference[lane].remove(at))
                    .map(|(_, v)| v);
                reference[lane].push_back((key, value));
                assert_eq!(queue.push_back(lane, key, value), old);
            }
            2 => {
                let front = value & 1 == 0;
                if let Some((old_lane, at)) = existing {
                    let item = reference[old_lane].remove(at).unwrap();
                    if front {
                        reference[lane].push_front(item)
                    } else {
                        reference[lane].push_back(item)
                    }
                }
                assert_eq!(queue.move_to(&key, lane, front), existing.is_some());
            }
            3 => {
                let old = existing
                    .and_then(|(lane, at)| reference[lane].remove(at))
                    .map(|(_, v)| v);
                assert_eq!(queue.remove(&key), old);
            }
            4 => assert_eq!(queue.pop_front(lane), reference[lane].pop_front()),
            _ => {
                let limit = (value >> 40) as usize % 20;
                let wanted = reference[lane]
                    .iter()
                    .take(limit)
                    .find(|(_, v)| v % 7 == 0)
                    .map(|&(k, _)| k);
                assert_eq!(queue.find_key(lane, limit, |v| v % 7 == 0), wanted);
            }
        }
        assert_eq!(
            queue.lane_of(&key),
            reference
                .iter()
                .position(|q| q.iter().any(|&(k, _)| k == key))
        );
        if turn % 128 == 0 {
            invariant(&queue);
            for lane in 0..6 {
                assert_eq!(
                    queue.iter(lane).map(|(&k, &v)| (k, v)).collect::<Vec<_>>(),
                    reference[lane].iter().copied().collect::<Vec<_>>()
                );
            }
        }
    }
    invariant(&queue);
}
