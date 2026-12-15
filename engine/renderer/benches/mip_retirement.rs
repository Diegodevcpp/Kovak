//! CPU-only retirement accounting, with per-frame equality checks.
#[allow(dead_code)]
#[path = "../src/mips/retirement.rs"]
mod retirement;
use retirement::Retirement;
use std::collections::VecDeque;
use std::hint::black_box;
use std::time::Instant;

fn trace(per_frame: usize, disorder: bool) -> Vec<(u64, u64, u64)> {
    (0..1000u64)
        .flat_map(|frame| {
            (0..per_frame).map(move |texture| {
                let at = if disorder && texture % 7 == 0 {
                    frame.saturating_sub(5)
                } else {
                    frame
                };
                (frame, at, 4096 + texture as u64 * 512)
            })
        })
        .collect()
}

fn old(events: &[(u64, u64, u64)], per_frame: usize) -> Vec<u128> {
    let mut waiting = VecDeque::new();
    let mut out = Vec::new();
    for batch in events.chunks(per_frame) {
        waiting.extend(batch.iter().copied());
        let (submitted, frame, _) = *batch.last().unwrap();
        let finished = submitted.saturating_sub(2);
        waiting.retain(|&(at, in_frame, _)| {
            finished < at || frame.checked_sub(in_frame).is_none_or(|age| age < 3)
        });
        out.push(waiting.iter().map(|r| u128::from(r.2)).sum());
    }
    out
}

fn new(events: &[(u64, u64, u64)], per_frame: usize) -> Vec<u128> {
    let mut waiting = Retirement::default();
    let mut out = Vec::new();
    for batch in events.chunks(per_frame) {
        for &(submitted, frame, bytes) in batch {
            waiting.push(submitted, frame, bytes)
        }
        let (submitted, frame, _) = *batch.last().unwrap();
        waiting.advance(submitted.saturating_sub(2), frame, 3);
        out.push(waiting.bytes());
    }
    out
}

fn median(mut run: impl FnMut()) -> f64 {
    run();
    let mut samples = [0.; 7];
    for sample in &mut samples {
        let start = Instant::now();
        run();
        *sample = start.elapsed().as_secs_f64() * 1000.;
    }
    samples.sort_by(f64::total_cmp);
    samples[3]
}

fn main() {
    println!("textures_per_frame,disordered,scan_ms,batch_ms");
    for (textures, disorder) in [(1, false), (64, false), (1024, false), (64, true)] {
        let events = trace(textures, disorder);
        assert_eq!(old(&events, textures), new(&events, textures));
        let before = median(|| {
            black_box(old(black_box(&events), textures));
        });
        let after = median(|| {
            black_box(new(black_box(&events), textures));
        });
        println!("{textures},{disorder},{before:.3},{after:.3}");
    }
}
