//! CPU-only heap metadata benchmark, including allocation and retirement.
//! rustc -O --edition 2024 engine/renderer/benches/page_runs.rs -o target/page-runs-bench.exe
#[allow(dead_code)]
#[path = "../src/page_runs.rs"]
mod page_runs;
use page_runs::{PageRuns, select_heap};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

trait Map: Sized {
    fn new(pages: u32) -> Self;
    fn take(&mut self, start: u32, pages: u32);
    fn release(&mut self, start: u32, pages: u32);
    fn select(heaps: &[Self], pages: u32) -> Option<(usize, u32)>;
    fn chunks(&self) -> u32;
}

// Original heaps.rs behavior: offset-ordered first fit inside the fullest
// fitting heap, followed by predecessor/successor coalescing on retirement.
struct Tree {
    free: BTreeMap<u32, u32>,
    pages: u32,
}
impl Map for Tree {
    fn new(pages: u32) -> Self {
        Self {
            free: [(0, pages)].into(),
            pages,
        }
    }
    fn take(&mut self, start: u32, pages: u32) {
        let n = self.free.remove(&start).unwrap();
        assert!(n >= pages);
        if n > pages {
            self.free.insert(start + pages, n - pages);
        }
        self.pages -= pages;
    }
    fn release(&mut self, mut start: u32, mut pages: u32) {
        self.pages += pages;
        if let Some((&before, &n)) = self.free.range(..start).next_back()
            && before + n == start
        {
            self.free.remove(&before);
            start = before;
            pages += n;
        }
        if let Some(n) = self.free.remove(&(start + pages)) {
            pages += n
        }
        assert!(self.free.insert(start, pages).is_none());
    }
    fn select(heaps: &[Self], pages: u32) -> Option<(usize, u32)> {
        heaps
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let (&at, _) = h.free.iter().find(|&(_, &n)| n >= pages)?;
                Some((h.pages, i, at))
            })
            .min_by_key(|&(free, ..)| free)
            .map(|(_, i, at)| (i, at))
    }
    fn chunks(&self) -> u32 {
        self.free.values().map(|n| n / 512).sum()
    }
}
impl Map for PageRuns {
    fn new(pages: u32) -> Self {
        Self::new(pages)
    }
    fn take(&mut self, start: u32, pages: u32) {
        assert!(self.take_at(start, pages))
    }
    fn release(&mut self, start: u32, pages: u32) {
        assert!(self.release(start, pages))
    }
    fn select(heaps: &[Self], pages: u32) -> Option<(usize, u32)> {
        select_heap(heaps.iter().enumerate(), pages)
    }
    fn chunks(&self) -> u32 {
        self.chunks(512, 2)
    }
}

#[derive(Clone, Copy)]
enum Op {
    Allocate(u32),
    Retire(usize),
}

fn trace(max_live: usize, sizes: &[u32]) -> Vec<Op> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize
    };
    (0..30_000)
        .map(|i| {
            if i >= max_live && next() % 2 == 0 {
                Op::Retire(next() % max_live)
            } else {
                Op::Allocate(sizes[next() % sizes.len()])
            }
        })
        .collect()
}

fn run<M: Map>(
    ops: &[Op],
    slots: usize,
    fragmented: bool,
    count: usize,
    capacity: u32,
) -> Vec<Option<(usize, u32)>> {
    let mut heaps: Vec<M> = (0..count).map(|_| M::new(capacity)).collect();
    if fragmented {
        for h in &mut heaps {
            // Occupy every other page, leaving many isolated holes.
            for page in 0..capacity {
                h.take(page, 1)
            }
            for page in (0..capacity).step_by(2) {
                h.release(page, 1)
            }
        }
    }
    let mut live: Vec<Option<(usize, u32, u32)>> = vec![None; slots];
    let mut cursor = 0;
    let mut results = Vec::with_capacity(ops.len());
    for &op in ops {
        match op {
            Op::Allocate(pages) => {
                let slot = cursor % slots;
                cursor += 1;
                if let Some((i, at, n)) = live[slot].take() {
                    heaps[i].release(at, n)
                }
                let selected = M::select(&heaps, pages);
                if let Some((i, at)) = selected {
                    heaps[i].take(at, pages);
                    live[slot] = Some((i, at, pages));
                }
                results.push(selected);
            }
            Op::Retire(slot) => {
                if let Some((i, at, n)) = live[slot].take() {
                    heaps[i].release(at, n)
                }
            }
        }
    }
    // Force refill capacity queries to remain observable as well.
    black_box(heaps.iter().map(Map::chunks).sum::<u32>());
    results
}

fn median(mut f: impl FnMut()) -> f64 {
    f();
    let mut samples = [0.; 7];
    for sample in &mut samples {
        let start = Instant::now();
        f();
        *sample = start.elapsed().as_secs_f64() * 1000.;
    }
    samples.sort_by(f64::total_cmp);
    samples[3]
}

fn main() {
    println!("case,operations,tree_ms,bitmap_ms");
    for (name, slots, sizes, fragmented, count, capacity) in [
        ("single_heap", 32, &[1, 2, 16][..], false, 1, 1024),
        ("small_buffers", 128, &[1, 2, 4, 8][..], false, 8, 2048),
        (
            "mixed_streaming",
            512,
            &[1, 3, 8, 16, 64, 128, 512][..],
            false,
            8,
            2048,
        ),
        (
            "fragmented_misses",
            128,
            &[2, 16, 64, 512][..],
            true,
            8,
            2048,
        ),
        ("fixed_tile_churn", 1024, &[1, 16][..], false, 32, 64),
    ] {
        let ops = trace(slots, sizes);
        let expected = run::<Tree>(&ops, slots, fragmented, count, capacity);
        assert_eq!(
            expected,
            run::<PageRuns>(&ops, slots, fragmented, count, capacity),
            "{name}"
        );
        let before = median(|| {
            black_box(run::<Tree>(
                black_box(&ops),
                slots,
                fragmented,
                count,
                capacity,
            ));
        });
        let after = median(|| {
            black_box(run::<PageRuns>(
                black_box(&ops),
                slots,
                fragmented,
                count,
                capacity,
            ));
        });
        println!("{name},{},{before:.3},{after:.3}", ops.len());
    }
}
