//! Fixed-page first-fit allocation for GPU buffer heaps.
//!
//! A set bit is free. Normal heaps contain 1,024 or 2,048 64 KiB pages,
//! so their complete free-space map occupies 128 or 256 bytes. Splitting
//! and joining ranges changes bits in place and never allocates metadata.

#[derive(Debug)]
pub(crate) struct PageRuns {
    words: Box<[u64]>,
    pages: u32,
    free: u32,
}

impl PageRuns {
    pub(crate) fn new(pages: u32) -> Self {
        let mut words = vec![u64::MAX; (pages as usize).div_ceil(64)].into_boxed_slice();
        if let Some(last) = words.last_mut() {
            let remainder = pages % 64;
            if remainder != 0 {
                *last = low_bits(remainder);
            }
        }
        Self {
            words,
            pages,
            free: pages,
        }
    }

    pub(crate) fn free_pages(&self) -> u32 {
        self.free
    }

    /// First page of the lowest-address free run large enough for `pages`.
    /// Carries a word's free suffix into the next word, including requests
    /// larger than 64 pages. Unused tail bits always remain unavailable.
    pub(crate) fn first_fit(&self, pages: u32) -> Option<u32> {
        if pages == 0 || pages > self.free {
            return None;
        }
        let mut suffix = 0;
        for (index, &word) in self.words.iter().enumerate() {
            let base = index as u32 * 64;
            if suffix != 0 && suffix + word.trailing_ones() >= pages {
                return Some(base - suffix);
            }
            if pages <= 64 {
                let starts = run_starts(word, pages);
                if starts != 0 {
                    return Some(base + starts.trailing_zeros());
                }
            }
            suffix = if word == u64::MAX {
                suffix + 64
            } else {
                word.leading_ones()
            };
        }
        None
    }

    /// Reserve an already located run. Rejections leave all bits unchanged.
    pub(crate) fn take_at(&mut self, start: u32, pages: u32) -> bool {
        self.change(start, pages, false)
    }

    /// Return a whole allocation. Adjacent free runs join implicitly.
    /// Overlapping or duplicate returns are rejected before any mutation.
    pub(crate) fn release(&mut self, start: u32, pages: u32) -> bool {
        self.change(start, pages, true)
    }

    fn change(&mut self, start: u32, pages: u32, release: bool) -> bool {
        let Some(end) = start
            .checked_add(pages)
            .filter(|&end| pages != 0 && end <= self.pages)
        else {
            return false;
        };
        let first = start / 64;
        let last = (end - 1) / 64;
        // Check the entire interval before touching it: a partially valid
        // release must never make a live allocation available to another GPU job.
        for index in first..=last {
            let mask = interval_mask(index, start, end);
            let bits = self.words[index as usize] & mask;
            if (release && bits != 0) || (!release && bits != mask) {
                return false;
            }
        }
        for index in first..=last {
            let mask = interval_mask(index, start, end);
            let word = &mut self.words[index as usize];
            if release {
                *word |= mask
            } else {
                *word &= !mask
            }
        }
        if release {
            self.free += pages
        } else {
            self.free -= pages
        }
        true
    }

    /// Number of complete `pages`-sized chunks in the free runs, capped at
    /// `limit`. This is used for speculative upload-heap refill; stop once
    /// enough capacity is known rather than scanning the remaining heaps.
    pub(crate) fn chunks(&self, pages: u32, limit: u32) -> u32 {
        if pages == 0 || limit == 0 {
            return 0;
        }
        let mut run = 0;
        let mut count = 0;
        for &word in &self.words {
            let mut word = word;
            let mut remaining = 64;
            while remaining != 0 {
                let free = word.trailing_ones().min(remaining);
                run += free;
                count += run / pages;
                run %= pages;
                if count >= limit {
                    return limit;
                }
                remaining -= free;
                if remaining == 0 {
                    break;
                }
                word >>= free;
                let occupied = word.trailing_zeros().min(remaining);
                run = 0;
                remaining -= occupied;
                if remaining != 0 {
                    word >>= occupied
                }
            }
        }
        count
    }
}

/// Keep the fullest fitting heap, with the first heap winning ties. Skip
/// maps that cannot beat the current candidate and stop at an exact fill.
pub(crate) fn select_heap<'a>(
    heaps: impl IntoIterator<Item = (usize, &'a PageRuns)>,
    pages: u32,
) -> Option<(usize, u32)> {
    if pages == 0 {
        return None;
    }
    let mut best = None;
    let mut best_free = u32::MAX;
    for (index, heap) in heaps {
        let free = heap.free_pages();
        if free < pages || (best.is_some() && free >= best_free) {
            continue;
        }
        if let Some(start) = heap.first_fit(pages) {
            best = Some((index, start));
            best_free = free;
            if free == pages {
                break;
            }
        }
    }
    best
}

fn low_bits(bits: u32) -> u64 {
    if bits == 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

fn interval_mask(word: u32, start: u32, end: u32) -> u64 {
    let base = word * 64;
    let from = start.saturating_sub(base);
    // u64 arithmetic also handles a final word near u32::MAX pages.
    let to = (u64::from(end) - u64::from(base)).min(64) as u32;
    low_bits(to) & !low_bits(from)
}

/// Compute every start of a free run within one machine word. Doubling
/// covers powers of two; one final intersection covers the remainder.
fn run_starts(mut bits: u64, pages: u32) -> u64 {
    let mut width = 1;
    while width * 2 <= pages {
        bits &= bits >> width;
        width *= 2;
    }
    if pages != width {
        bits &= bits >> (pages - width);
    }
    bits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected(bits: &[bool], pages: usize) -> Option<u32> {
        if pages == 0 {
            return None;
        }
        bits.windows(pages)
            .position(|run| run.iter().all(|&free| free))
            .map(|i| i as u32)
    }

    #[test]
    fn selection_keeps_fullest_first_fit_and_stable_heap_ties() {
        let mut a = PageRuns::new(128);
        let mut b = PageRuns::new(128);
        let mut c = PageRuns::new(128);
        assert!(a.take_at(0, 32));
        assert!(b.take_at(0, 64));
        assert!(c.take_at(0, 64));
        assert_eq!(select_heap([(3, &a), (7, &b), (9, &c)], 16), Some((7, 64)));
        assert_eq!(select_heap([(9, &c), (7, &b)], 16), Some((9, 64)));
        assert_eq!(select_heap([(3, &a), (7, &b)], 96), Some((3, 32)));
        assert_eq!(select_heap([(3, &a)], 0), None);
        // More total free pages need not mean a large contiguous run.
        for page in (0..64).step_by(2) {
            assert!(b.release(page, 1));
        }
        assert!(b.take_at(64, 64));
        assert_eq!(select_heap([(7, &b), (3, &a)], 16), Some((3, 32)));
    }

    #[test]
    fn every_small_fragmentation_pattern_has_the_same_first_fit() {
        for mask in 0..1u32 << 16 {
            let mut map = PageRuns::new(16);
            let bits: Vec<_> = (0..16).map(|i| mask & (1 << i) != 0).collect();
            for (i, &free) in bits.iter().enumerate() {
                if !free {
                    assert!(map.take_at(i as u32, 1))
                }
            }
            assert_eq!(map.free_pages(), mask.count_ones());
            for pages in 1..=16 {
                assert_eq!(
                    map.first_fit(pages),
                    expected(&bits, pages as usize),
                    "{mask:016b}, {pages}"
                );
            }
        }
    }

    #[test]
    fn cross_word_runs_are_found_before_later_internal_runs() {
        for start in 0..130 {
            for pages in 1..=140 {
                let mut map = PageRuns::new(320);
                assert!(map.take_at(0, 320));
                assert!(map.release(start, pages));
                assert_eq!(map.first_fit(pages), Some(start));
                assert_eq!(map.first_fit(pages + 1), None);
                assert!(map.take_at(start, pages));
                assert_eq!(map.free_pages(), 0);
            }
        }
        let mut map = PageRuns::new(256);
        assert!(map.take_at(0, 256));
        assert!(map.release(60, 10));
        assert!(map.release(128, 64));
        assert_eq!(map.first_fit(8), Some(60));
    }

    #[test]
    fn invalid_changes_are_atomic_and_tail_pages_never_escape() {
        for capacity in [0, 1, 63, 64, 65, 127, 128, 129, 2048] {
            let mut map = PageRuns::new(capacity);
            assert_eq!(map.first_fit(0), None);
            assert_eq!(map.first_fit(capacity + 1), None);
            assert!(!map.take_at(capacity, 1));
            assert!(!map.release(u32::MAX, 2));
            assert!(!map.take_at(0, 0));
            assert!(!map.release(0, 0));
            if capacity == 0 {
                continue;
            }
            assert!(!map.release(0, 1));
            assert!(map.take_at(0, capacity));
            let words = map.words.clone();
            assert!(!map.take_at(0, capacity));
            assert_eq!(map.words, words);
            assert_eq!(map.first_fit(1), None);
            assert!(map.release(0, capacity));
            assert_eq!(map.first_fit(capacity), Some(0));
            assert_eq!(map.free_pages(), capacity);
        }
        let mut map = PageRuns::new(130);
        assert!(map.take_at(0, 129));
        let before = map.words.clone();
        assert!(!map.release(60, 70)); // Last page is already free.
        assert_eq!(map.words, before);
        assert_eq!(map.free_pages(), 1);
    }

    #[test]
    fn repeated_allocation_and_retirement_match_a_page_oracle() {
        let mut seed = 0x243f_6a88_85a3_08d3u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as u32
        };
        for capacity in [17, 63, 65, 129, 1024, 2048] {
            let mut map = PageRuns::new(capacity);
            let mut bits = vec![true; capacity as usize];
            let mut live = Vec::new();
            for _ in 0..20_000 {
                if !live.is_empty() && next() % 3 == 0 {
                    let (start, pages) = live.swap_remove(next() as usize % live.len());
                    assert!(map.release(start, pages));
                    bits[start as usize..(start + pages) as usize].fill(true);
                } else {
                    let pages = 1 + next() % capacity.min(512);
                    let wanted = expected(&bits, pages as usize);
                    assert_eq!(map.first_fit(pages), wanted);
                    if let Some(start) = wanted {
                        assert!(map.take_at(start, pages));
                        bits[start as usize..(start + pages) as usize].fill(false);
                        live.push((start, pages));
                    }
                }
                assert_eq!(
                    map.free_pages() as usize,
                    bits.iter().filter(|&&b| b).count()
                );
                for pages in [1, 3, 64, 128, 512] {
                    let chunks = bits
                        .split(|&free| !free)
                        .map(|run| run.len() / pages)
                        .sum::<usize>();
                    assert_eq!(map.chunks(pages as u32, 2), chunks.min(2) as u32);
                }
            }
        }
    }
}
