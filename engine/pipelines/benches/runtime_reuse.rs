//! Standalone CPU/I/O comparison, with all input generated locally.
//! rustc -O --edition 2024 engine/pipelines/benches/runtime_reuse.rs -o target/runtime-reuse-bench.exe
extern crate self as kovak_core;
#[allow(dead_code)]
#[path = "../../foundation/src/keyed_queue.rs"]
pub mod keyed_queue;
#[allow(dead_code)]
#[path = "../src/memo.rs"]
mod memo;

use keyed_queue::KeyedQueue;
use memo::{Limits, Memo};
use std::collections::VecDeque;
use std::hint::black_box;
use std::time::Instant;

fn median(mut run: impl FnMut()) -> f64 {
    run();
    let mut samples = [0.; 7];
    for sample in &mut samples {
        let started = Instant::now();
        run();
        *sample = started.elapsed().as_secs_f64() * 1000.;
    }
    samples.sort_by(f64::total_cmp);
    samples[3]
}

// Model the former lazy duplicate entries, including valid-state checks
// at pop. No pipeline is re-enqueued after completion in this benchmark.
fn old_queue(count: usize, bumps: usize) -> (Vec<usize>, usize) {
    let mut lanes: [VecDeque<usize>; 6] = std::array::from_fn(|_| VecDeque::new());
    let mut state = vec![None; count];
    for key in 0..count {
        let lane = 1 + key % 5;
        lanes[lane].push_back(key);
        state[key] = Some(lane);
    }
    for key in (0..count).step_by(3) {
        lanes[0].push_back(key);
        state[key] = Some(0);
    }
    for turn in 0..bumps {
        let key = (turn % count.div_ceil(3)) * 3;
        lanes[0].push_front(key);
    }
    let retained = lanes.iter().map(VecDeque::len).sum();
    let mut out = Vec::new();
    for (lane, items) in lanes.iter_mut().enumerate() {
        while let Some(key) = items.pop_front() {
            if state[key] == Some(lane) {
                state[key] = None;
                out.push(key);
            }
        }
    }
    (out, retained)
}

fn new_queue(count: usize, bumps: usize) -> (Vec<usize>, usize) {
    let mut queue = KeyedQueue::<usize, usize, 6>::new();
    for key in 0..count {
        queue.push_back(1 + key % 5, key, key);
    }
    let hints: Vec<_> = (0..count)
        .map(|key| queue.hint_for(&key).unwrap())
        .collect();
    for key in (0..count).step_by(3) {
        queue.move_with_hint(hints[key], &key, 0, false);
    }
    for turn in 0..bumps {
        let key = (turn % count.div_ceil(3)) * 3;
        queue.move_with_hint(hints[key], &key, 0, true);
    }
    let retained = queue.len();
    let mut out = Vec::new();
    for lane in 0..6 {
        while let Some((_, key)) = queue.pop_front(lane) {
            out.push(key)
        }
    }
    (out, retained)
}

fn validated_read(path: &std::path::Path, expected: u64) -> Vec<u8> {
    let bytes = std::fs::read(path).unwrap();
    // The real shader decoder uses BLAKE3 and validates structured fields.
    // This inexpensive deterministic checksum provides a conservative
    // stand-in; this harness does not measure shader translation or DXIL.
    assert_eq!(
        bytes
            .iter()
            .fold(0u64, |sum, &byte| sum.wrapping_add(u64::from(byte))),
        expected
    );
    bytes
}

struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}

fn main() {
    println!("case,previous_ms,current_ms,previous_references,current_references");
    for (count, bumps) in [(64, 1000), (10_000, 100_000)] {
        let old = old_queue(count, bumps);
        let new = new_queue(count, bumps);
        assert_eq!(old.0, new.0);
        let before = median(|| {
            black_box(old_queue(black_box(count), black_box(bumps)));
        });
        let after = median(|| {
            black_box(new_queue(black_box(count), black_box(bumps)));
        });
        println!("queue_{count},{before:.3},{after:.3},{},{}", old.1, new.1);
    }
    let path = std::env::temp_dir().join(format!("kovak-reuse-bench-{}.bin", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    let scratch = Scratch(path);
    let bytes: Vec<u8> = (0..256 * 1024).map(|n| n as u8).collect();
    use std::io::Write;
    file.write_all(&bytes).unwrap();
    drop(file);
    let sum = bytes.iter().map(|&b| u64::from(b)).sum();
    let memo = Memo::<u8, Vec<u8>>::new(Limits {
        bytes: 1 << 20,
        entries: 8,
        flights: 8,
    });
    let cached = memo
        .get_or_load(1, || Ok((validated_read(&scratch.0, sum), bytes.len())))
        .unwrap();
    assert_eq!(*cached, bytes);
    const READS: usize = 100;
    let disk = median(|| {
        for _ in 0..READS {
            black_box(validated_read(black_box(&scratch.0), sum));
        }
    });
    let hot = median(|| {
        for _ in 0..READS {
            let result = memo
                .get_or_load(black_box(1), || panic!("hot load reached disk"))
                .unwrap();
            // Match the renderer's owned HostShader API: include the payload
            // copy instead of timing only an Arc reference-count operation.
            black_box((*result).clone());
        }
    });
    println!("validated_reads_{READS},{disk:.3},{hot:.3},0,0");
    // Pipeline DXIL reloads can share the immutable allocation directly;
    // report that path separately from the owned payload snapshot above.
    let shared = median(|| {
        for _ in 0..READS {
            let result = memo
                .get_or_load(black_box(1), || panic!("shared hit reached disk"))
                .unwrap();
            assert_eq!(result.len(), bytes.len());
            black_box(result);
        }
    });
    println!("validated_reads_shared_{READS},{disk:.3},{shared:.3},0,0");
}
