//! Dynamic descriptor allocation without a linear scan over occupied words.
//!
//! The leaf bitmap owns slot state. A hierarchy marks words with free bits;
//! changes propagate only when a word becomes full or ceases to be full.
//! Contiguous requests combine boundary runs and bit-parallel matches within
//! each candidate word. Allocation order remains next-fit without heap wrap.

const BITS: usize = u64::BITS as usize;

fn word_mask(lo: usize, hi: usize) -> u64 {
    debug_assert!(lo < hi && hi <= BITS);
    (u64::MAX >> (BITS - (hi - lo))) << lo
}

/// One bit per nonempty word below, ending in a single root word.
struct Available {
    levels: Vec<Box<[u64]>>,
}

impl Available {
    fn new(taken: &[u64]) -> Self {
        let mut level = vec![0; taken.len().div_ceil(BITS)].into_boxed_slice();
        for (index, &word) in taken.iter().enumerate() {
            if word != u64::MAX {
                level[index / BITS] |= 1 << (index % BITS);
            }
        }
        let mut levels = Vec::new();
        while !level.is_empty() {
            let mut parent = vec![0; level.len().div_ceil(BITS)].into_boxed_slice();
            for (index, &word) in level.iter().enumerate() {
                if word != 0 {
                    parent[index / BITS] |= 1 << (index % BITS);
                }
            }
            let root = level.len() == 1;
            levels.push(level);
            if root {
                break;
            }
            level = parent;
        }
        Self { levels }
    }

    #[inline(never)]
    fn change(&mut self, mut index: usize, available: bool) {
        for level in &mut self.levels {
            let word = &mut level[index / BITS];
            let before = *word;
            let bit = 1 << (index % BITS);
            if available {
                *word |= bit;
            } else {
                *word &= !bit;
            }
            if (before == 0) == (*word == 0) {
                break;
            }
            index /= BITS;
        }
    }

    fn first_from(&self, start: usize) -> Option<usize> {
        self.find(0, start)
    }

    fn find(&self, depth: usize, start: usize) -> Option<usize> {
        let level = self.levels.get(depth)?;
        let index = start / BITS;
        let word = level.get(index)? & (u64::MAX << (start % BITS));
        if word != 0 {
            return Some(index * BITS + word.trailing_zeros() as usize);
        }
        let next = self.find(depth + 1, index + 1)?;
        Some(next * BITS + level[next].trailing_zeros() as usize)
    }
}

pub(super) struct DynamicSlots {
    next: usize,
    len: usize,
    words: Box<[u64]>,
    available: Available,
}

impl DynamicSlots {
    pub(super) fn new(len: u32, fixed: u32) -> Self {
        let len = len as usize;
        let fixed = (fixed as usize).min(len);
        let mut words = vec![0; len.div_ceil(BITS)].into_boxed_slice();
        if len % BITS != 0 {
            *words.last_mut().expect("partial last word") = u64::MAX << (len % BITS);
        }
        let available = Available::new(&words);
        let mut slots = Self {
            next: 0,
            len,
            words,
            available,
        };
        slots.set_range(0, fixed);
        slots.next = if fixed == len { 0 } else { fixed };
        slots
    }

    #[inline]
    pub(super) fn take(&mut self, count: usize) -> Option<usize> {
        if count == 0 || count > self.len {
            return None;
        }
        if count == 1 {
            let first = self.find_one()?;
            self.claim_word(first / BITS, 1 << (first % BITS));
            self.next = if first + 1 == self.len { 0 } else { first + 1 };
            return Some(first);
        }
        let current = self.next / BITS;
        let lo = self.next % BITS;
        if (!self.words[current] >> lo).trailing_ones() as usize >= count {
            let first = self.next;
            self.claim_word(current, word_mask(lo, lo + count));
            self.next = if first + count == self.len {
                0
            } else {
                first + count
            };
            return Some(first);
        }
        if self.free_at_cursor(count) {
            let first = self.next;
            self.claim(first, count);
            self.next = if first + count == self.len {
                0
            } else {
                first + count
            };
            return Some(first);
        }
        let first = self.find_run(self.next, self.len, count).or_else(|| {
            // Include starts below the cursor whose runs cross it, while
            // never joining the end of the heap back to its beginning.
            self.find_run(0, (self.next + count - 1).min(self.len), count)
        })?;
        self.claim(first, count);
        self.next = if first + count == self.len {
            0
        } else {
            first + count
        };
        Some(first)
    }

    #[inline]
    fn find_one(&self) -> Option<usize> {
        let current = self.next / BITS;
        let free = !self.words[current];
        let after = free & (u64::MAX << (self.next % BITS));
        if after != 0 {
            return Some(current * BITS + after.trailing_zeros() as usize);
        }
        let word = self
            .available
            .first_from(current + 1)
            .or_else(|| self.available.first_from(0))?;
        Some(word * BITS + (!self.words[word]).trailing_zeros() as usize)
    }

    /// A table may cross word boundaries even when no search is needed.
    #[inline(never)]
    fn free_at_cursor(&self, count: usize) -> bool {
        if count > self.len - self.next {
            return false;
        }
        let mut pos = self.next;
        let end = pos + count;
        while pos < end {
            let word = pos / BITS;
            let hi = (end - word * BITS).min(BITS);
            if self.words[word] & word_mask(pos % BITS, hi) != 0 {
                return false;
            }
            pos = word * BITS + hi;
        }
        true
    }

    #[inline(never)]
    fn find_run(&self, start: usize, end: usize, count: usize) -> Option<usize> {
        if end - start < count {
            return None;
        }
        let mut from = start / BITS;
        let mut carry = 0;
        while let Some(word) = self.available.first_from(from) {
            let base = word * BITS;
            if base >= end {
                break;
            }
            if word != from {
                carry = 0;
            }
            let lo = start.saturating_sub(base);
            let hi = (end - base).min(BITS);
            let free = !self.words[word] & word_mask(lo, hi);
            let prefix = ((free >> lo).trailing_ones() as usize).min(hi - lo);
            if carry + prefix >= count {
                return Some(base + lo - carry);
            }
            if count <= hi - lo {
                let candidates = run_starts(free, count);
                if candidates != 0 {
                    return Some(base + candidates.trailing_zeros() as usize);
                }
            }
            carry = if prefix == hi - lo {
                carry + prefix
            } else {
                (free << (BITS - hi)).leading_ones() as usize
            };
            from = word + 1;
        }
        None
    }

    pub(super) fn allocated_mask(&self, word: usize, lo: usize, hi: usize) -> u64 {
        self.words[word] & word_mask(lo, hi)
    }

    pub(super) fn set_range(&mut self, start: usize, count: usize) {
        self.claim(start, count);
    }

    #[inline]
    pub(super) fn clear_range_count(&mut self, start: usize, end: usize) -> u32 {
        debug_assert!(start <= end && end <= self.len);
        let mut given = 0;
        let mut pos = start;
        while pos < end {
            let index = pos / BITS;
            let hi = (end - index * BITS).min(BITS);
            let mask = word_mask(pos % BITS, hi);
            let before = self.words[index];
            given += (before & mask).count_ones();
            self.words[index] = before & !mask;
            if before == u64::MAX {
                self.available.change(index, true);
            }
            pos = index * BITS + hi;
        }
        given
    }

    #[inline]
    fn claim_word(&mut self, index: usize, mask: u64) {
        self.words[index] |= mask;
        if self.words[index] == u64::MAX {
            self.available.change(index, false);
        }
    }

    /// Write whole masks and update availability only for words that become full.
    #[inline]
    fn claim(&mut self, start: usize, count: usize) {
        let end = start + count;
        let mut pos = start;
        while pos < end {
            let index = pos / BITS;
            let hi = (end - index * BITS).min(BITS);
            self.claim_word(index, word_mask(pos % BITS, hi));
            pos = index * BITS + hi;
        }
    }
}

/// Bit i remains set exactly when count consecutive free bits start there.
fn run_starts(mut free: u64, count: usize) -> u64 {
    let mut span = 1;
    while span < count {
        let extra = span.min(count - span);
        free &= free >> extra;
        span += extra;
    }
    free
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Model {
        taken: Vec<bool>,
        next: usize,
    }

    impl Model {
        fn new(len: usize, fixed: usize) -> Self {
            let fixed = fixed.min(len);
            let mut taken = vec![false; len];
            taken[..fixed].fill(true);
            Self {
                taken,
                next: if fixed == len { 0 } else { fixed },
            }
        }

        fn take(&mut self, count: usize) -> Option<usize> {
            let len = self.taken.len();
            if count == 0 || count > len {
                return None;
            }
            let start = (self.next..len).chain(0..self.next).find(|&at| {
                at + count <= len && self.taken[at..at + count].iter().all(|&bit| !bit)
            })?;
            self.taken[start..start + count].fill(true);
            self.next = (start + count) % len;
            Some(start)
        }

        fn release(&mut self, start: usize, end: usize) -> u32 {
            let count = self.taken[start..end].iter().filter(|&&bit| bit).count();
            self.taken[start..end].fill(false);
            count as u32
        }
    }

    fn random(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state as usize
    }

    #[test]
    fn empty_and_reserved_heaps_never_allocate_padding() {
        for len in [0, 1, 63, 64, 65, 127, 128, 129] {
            let mut slots = DynamicSlots::new(len, len + 1);
            assert_eq!(slots.take(0), None);
            assert_eq!(slots.take(1), None);
            assert_eq!(slots.take(len as usize + 1), None);
            if len > 0 {
                assert_eq!(slots.clear_range_count(len as usize - 1, len as usize), 1);
                assert_eq!(slots.take(1), Some(len as usize - 1));
                assert_eq!(slots.take(1), None);
            }
        }
    }

    #[test]
    fn randomized_operations_match_a_slot_by_slot_reference() {
        let mut state = 0x6b6f_7661_6b13_cafe;
        for len in [1, 2, 7, 63, 64, 65, 127, 128, 129, 511, 4097] {
            for fixed in [0, 1, len / 2, len] {
                let mut slots = DynamicSlots::new(len as u32, fixed as u32);
                let mut model = Model::new(len, fixed);
                for step in 0..2500 {
                    match random(&mut state) % 5 {
                        0 | 1 => {
                            let start = random(&mut state) % len;
                            let end = (start + random(&mut state) % 130).min(len);
                            assert_eq!(
                                slots.clear_range_count(start, end),
                                model.release(start, end)
                            );
                        }
                        2 => {
                            let start = random(&mut state) % len;
                            let count = (random(&mut state) % 130).min(len - start);
                            slots.set_range(start, count);
                            model.taken[start..start + count].fill(true);
                        }
                        _ => {
                            let count = [0, 1, 2, 3, 4, 7, 16, 63, 64, 65, 129, len, len + 1]
                                [random(&mut state) % 13];
                            assert_eq!(
                                slots.take(count),
                                model.take(count),
                                "len {len}, fixed {fixed}, step {step}, count {count}"
                            );
                        }
                    }
                    assert_eq!(slots.next, model.next);
                    assert_eq!(
                        slots
                            .words
                            .iter()
                            .map(|word| (!word).count_ones() as usize)
                            .sum::<usize>(),
                        model.taken.iter().filter(|&&bit| !bit).count()
                    );
                    for (index, word) in slots.words.iter().enumerate() {
                        let expected = model
                            .taken
                            .iter()
                            .skip(index * BITS)
                            .take(BITS)
                            .enumerate()
                            .fold(0u64, |bits, (bit, &taken)| bits | (u64::from(taken) << bit));
                        let valid = (len - index * BITS).min(BITS);
                        assert_eq!(word & word_mask(0, valid), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn availability_propagates_across_each_summary_level() {
        // More than 4096 leaf words exercises three levels and a partial root.
        let mut taken = vec![u64::MAX; 8193];
        let mut index = Available::new(&taken);
        for word in [0, 63, 64, 4095, 4096, 8192] {
            taken[word] = 0;
            index.change(word, true);
        }
        for from in 0..=taken.len() {
            assert_eq!(
                index.first_from(from),
                taken
                    .iter()
                    .enumerate()
                    .skip(from)
                    .find(|(_, word)| **word != u64::MAX)
                    .map(|(index, _)| index)
            );
        }
        for word in [64, 0, 8192, 4095, 4096, 63] {
            taken[word] = u64::MAX;
            index.change(word, false);
            for from in [0, 63, 64, 65, 4095, 4096, 8192, 8193] {
                assert_eq!(
                    index.first_from(from),
                    taken
                        .iter()
                        .enumerate()
                        .skip(from)
                        .find(|(_, word)| **word != u64::MAX)
                        .map(|(index, _)| index)
                );
            }
        }
    }

    #[test]
    fn parallel_run_search_matches_every_small_bit_pattern() {
        for pattern in 0..=u16::MAX {
            let free = u64::from(pattern);
            for count in 1..=17 {
                let expected = (0..16)
                    .filter(|&start| start + count <= 16)
                    .filter(|&start| {
                        free & word_mask(start, start + count) == word_mask(start, start + count)
                    })
                    .fold(0, |bits, start| bits | (1 << start));
                assert_eq!(run_starts(free, count), expected);
            }
        }
        for count in 1..=64 {
            assert_eq!(run_starts(u64::MAX, count), u64::MAX >> (count - 1));
        }
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn dynamic_slots_single_and_runs_across_words() {
        let mut s = DynamicSlots::new(130, 2);
        // Fixed slots 0..2 are reserved; first allocation starts at 2.
        assert_eq!(s.take(1), Some(2));
        assert_eq!(s.take(62), Some(3)); // fills through bit 64 (word 0 + bit 0 of word 1)
        assert_eq!(s.take(65), Some(65)); // fills 65..130 exactly
        assert_eq!(s.take(1), None); // completely full (tail padding bits must not be allocated)

        // Release a non-contiguous middle run and check non-wrapping + wrap-around.
        assert_eq!(s.clear_range_count(60, 70), 10);
        assert_eq!(s.clear_range_count(60, 70), 0); // double release reports 0
        assert_eq!(s.take(11), None);
        assert_eq!(s.take(10), Some(60));
        assert_eq!(s.take(1), None);

        // Release tail [126, 130) and head [2, 6): a run of 5 must NOT wrap across 130->0.
        assert_eq!(s.clear_range_count(126, 130), 4);
        assert_eq!(s.clear_range_count(2, 6), 4);
        assert_eq!(s.take(5), None);
        assert_eq!(s.take(4), Some(126));
        assert_eq!(s.take(4), Some(2));
        assert_eq!(s.take(1), None);
    }

    #[test]
    fn dynamic_slots_wrap_single() {
        let mut s = DynamicSlots::new(70, 1);
        for expected in 1..70 {
            assert_eq!(s.take(1), Some(expected));
        }
        assert_eq!(s.take(1), None);
        // Advance next to 0, free slot 35, allocate -> 35; free slot 10, allocate -> 10 (wrap in same/earlier word).
        assert_eq!(s.clear_range_count(35, 36), 1);
        assert_eq!(s.take(1), Some(35));
        assert_eq!(s.clear_range_count(10, 11), 1);
        assert_eq!(s.take(1), Some(10));
        // Free slot 3 within word 0 while next == 11 (same word, lower bit).
        assert_eq!(s.clear_range_count(3, 4), 1);
        assert_eq!(s.take(1), Some(3));
        assert_eq!(s.take(1), None);
    }

    #[test]
    fn dynamic_slots_find_a_run_across_next() {
        let mut s = DynamicSlots::new(128, 0);
        assert_eq!(s.take(128), Some(0));
        // [60, 70) free, given back in two parts, the search starting at 64.
        assert_eq!(s.clear_range_count(60, 64), 4);
        assert_eq!(s.clear_range_count(64, 70), 6);
        s.next = 64;
        assert_eq!(s.take(11), None);
        assert_eq!(s.take(10), Some(60));
        assert_eq!(s.next, 70);
        assert_eq!(s.take(1), None);
    }
}
