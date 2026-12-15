//! CPU-only benchmark of the allocator used by HostHeap. Compile directly with
//! rustc -O --edition 2024 to avoid initializing D3D12 or building dependencies.

#[path = "../src/descriptor/slots.rs"]
#[allow(dead_code)] // HostHeap also uses the bitmap inspection method.
mod slots;

use slots::DynamicSlots;
use std::hint::black_box;
use std::time::{Duration, Instant};

const CAPACITY: usize = 131_072;

#[derive(Clone, Copy)]
enum Case {
    SingleChurn,
    TableChurn,
    NearFull,
    Fragmented,
}

impl Case {
    fn name(self) -> &'static str {
        match self {
            Self::SingleChurn => "single_churn",
            Self::TableChurn => "table_churn",
            Self::NearFull => "near_full",
            Self::Fragmented => "fragmented_miss",
        }
    }

    fn iterations(self) -> usize {
        match self {
            Self::SingleChurn | Self::TableChurn => 1_000_000,
            Self::NearFull => 100_000,
            Self::Fragmented => 1_000,
        }
    }
}

fn sample(case: Case) -> (Duration, u64) {
    let mut slots = DynamicSlots::new(CAPACITY as u32, 0);
    let mut live = vec![None; 1024];
    if matches!(case, Case::NearFull | Case::Fragmented) {
        assert_eq!(slots.take(CAPACITY), Some(0));
    }
    if matches!(case, Case::Fragmented) {
        for slot in (0..CAPACITY).step_by(2) {
            slots.clear_range_count(slot, slot + 1);
        }
    }
    let mut checksum = 0u64;
    let started = Instant::now();
    for step in 0..case.iterations() {
        let found = match case {
            Case::SingleChurn | Case::TableChurn => {
                let entry = &mut live[step % 1024];
                if let Some((start, count)) = entry.take() {
                    slots.clear_range_count(start, start + count);
                }
                let count = if matches!(case, Case::SingleChurn) {
                    1
                } else {
                    [1, 2, 4, 8, 16, 32, 96][step % 7]
                };
                let found = black_box(&mut slots)
                    .take(black_box(count))
                    .expect("free capacity");
                *entry = Some((found, count));
                found
            }
            Case::NearFull => {
                let start = (step * 8191 + 17) % CAPACITY;
                slots.clear_range_count(start, start + 1);
                let found = black_box(&mut slots)
                    .take(black_box(1))
                    .expect("one free slot");
                assert_eq!(found, start);
                found
            }
            Case::Fragmented => {
                let found = black_box(&mut slots).take(black_box(8));
                assert_eq!(found, None);
                0
            }
        };
        checksum = checksum.wrapping_add(found as u64);
    }
    (started.elapsed(), black_box(checksum))
}

fn main() {
    println!("case,median_ns_per_operation,checksum");
    for case in [
        Case::SingleChurn,
        Case::TableChurn,
        Case::NearFull,
        Case::Fragmented,
    ] {
        let _ = sample(case);
        let mut samples = Vec::new();
        let mut checksum = None;
        for _ in 0..7 {
            let (elapsed, sum) = sample(case);
            if let Some(expected) = checksum {
                assert_eq!(sum, expected);
            }
            checksum = Some(sum);
            samples.push(elapsed.as_nanos() as f64 / case.iterations() as f64);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "{},{:.2},{}",
            case.name(),
            samples[samples.len() / 2],
            checksum.unwrap()
        );
    }
}
