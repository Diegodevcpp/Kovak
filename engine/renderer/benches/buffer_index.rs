//! CPU-only comparison of the exact HostHeap index backends.
//! rustc -O --edition 2024 engine/renderer/benches/buffer_index.rs -o target/buffer-index-bench.exe
#[path = "../src/descriptor/buffer_index.rs"]
#[allow(dead_code)]
mod buffer_index;
use buffer_index::BufferIndex;
use std::hint::black_box;
use std::time::{Duration, Instant};
const SLOTS: u32 = 131072;

fn sample(atomic: bool, case: &str) -> (Duration, u64) {
    let index = BufferIndex::new(SLOTS, atomic);
    if matches!(case, "lookup" | "snapshot") {
        for i in (0..SLOTS).step_by(7) {
            index.note(i, true);
        }
        index.drain();
    }
    let mut checksum = 0u64;
    let start = Instant::now();
    match case {
        "empty_frames" => {
            for _ in 0..1_000_000 {
                checksum += black_box(&index).drain().len() as u64;
            }
        }
        "lookup" => {
            for i in 0..1_000_000u32 {
                checksum +=
                    u64::from(black_box(&index).contains(black_box(i.wrapping_mul(7919) % SLOTS)));
            }
        }
        "updates" => {
            for i in 0..300_000u32 {
                index.note(
                    black_box(i.wrapping_mul(7919) % SLOTS),
                    black_box(i % 7 != 0),
                );
                if i % 4096 == 0 {
                    checksum = checksum
                        .wrapping_add(index.drain().into_iter().map(u64::from).sum::<u64>());
                }
            }
        }
        "sparse_frames" => {
            for frame in 0..1000u32 {
                for slot in 0..16 {
                    index.note((frame.wrapping_mul(7919) + slot * 67) % SLOTS, true);
                }
                checksum =
                    checksum.wrapping_add(index.drain().into_iter().map(u64::from).sum::<u64>());
            }
        }
        "snapshot" => {
            for _ in 0..128 {
                checksum = checksum.wrapping_add(
                    black_box(&index)
                        .snapshot(black_box(0), usize::MAX)
                        .into_iter()
                        .map(u64::from)
                        .sum::<u64>(),
                );
            }
        }
        "parallel_updates" => {
            let barrier = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                let index = &index;
                let barrier = &barrier;
                for worker in 0..8u32 {
                    scope.spawn(move || {
                        barrier.wait();
                        for i in 0..80000u32 {
                            index.note(
                                worker * (SLOTS / 8) + (i.wrapping_mul(7919) % (SLOTS / 8)),
                                i % 7 != 0,
                            );
                        }
                    });
                }
            });
        }
        _ => unreachable!(),
    }
    checksum = checksum.wrapping_add(index.drain().into_iter().map(u64::from).sum::<u64>());
    checksum = checksum.wrapping_add(
        index
            .snapshot(0, usize::MAX)
            .into_iter()
            .map(u64::from)
            .sum::<u64>(),
    );
    (start.elapsed(), black_box(checksum))
}
fn main() {
    println!("case,locked_ms,atomic_ms,speedup,checksum");
    for case in [
        "empty_frames",
        "lookup",
        "updates",
        "sparse_frames",
        "snapshot",
        "parallel_updates",
    ] {
        let mut times = [Vec::new(), Vec::new()];
        let mut check = None;
        // Alternate backend order to reduce order/temperature bias.
        for round in 0..6 {
            for backend in [round % 2, (round + 1) % 2] {
                let (time, sum) = sample(backend == 1, case);
                assert_eq!(
                    *check.get_or_insert(sum),
                    sum,
                    "backend result mismatch: {case}"
                );
                if round > 0 {
                    times[backend].push(time);
                }
            }
        }
        times.iter_mut().for_each(|v| v.sort_unstable());
        let old = times[0][2].as_secs_f64() * 1000.;
        let new = times[1][2].as_secs_f64() * 1000.;
        println!(
            "{case},{old:.3},{new:.3},{:.2},{}",
            old / new,
            check.unwrap()
        );
    }
}
