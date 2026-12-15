//! Membership portion of pipeline lookahead; no GPU initialization.
#[allow(dead_code)]
#[path = "../src/pipeline/make/inflight.rs"]
mod inflight;
use inflight::StageClaims;
use std::hint::black_box;
use std::time::Instant;

fn median(mut run: impl FnMut() -> usize) -> (f64, usize) {
    let mut times = Vec::new();
    let expected = run();
    for _ in 0..7 {
        let start = Instant::now();
        for _ in 0..2000 {
            assert_eq!(black_box(run()), expected);
        }
        times.push(start.elapsed().as_nanos() as f64 / 2000.0);
    }
    times.sort_by(f64::total_cmp);
    (times[3], expected)
}

fn main() {
    println!("workers,claims,candidates,linear_ns,indexed_ns");
    for workers in [1, 4, 16, 64] {
        let mut index = StageClaims::new();
        let mut linear = Vec::new();
        for worker in 0..workers {
            for stage in 0..3 {
                let key = (worker * 3 + stage) * 16;
                index.insert(worker, key);
                linear.push((worker, key));
            }
        }
        let candidates: Vec<_> = (0..256).map(|n| [n * 16, n * 16 + 1, n * 16 + 2]).collect();
        let (before, a) = median(|| {
            black_box(&candidates)
                .iter()
                .filter(|stages| {
                    !stages.iter().any(|key| {
                        black_box(&linear)
                            .iter()
                            .any(|&(_, current)| current == *key)
                    })
                })
                .count()
        });
        let (after, b) = median(|| {
            if let Some(claims) = black_box(&index).small() {
                return black_box(&candidates)
                    .iter()
                    .filter(|stages| {
                        !stages
                            .iter()
                            .any(|key| claims.iter().any(|&(_, current)| current == *key))
                    })
                    .count();
            }
            black_box(&candidates)
                .iter()
                .filter(|stages| !stages.iter().any(|key| black_box(&index).contains(*key)))
                .count()
        });
        assert_eq!(a, b);
        println!("{workers},{},256,{before:.1},{after:.1}", linear.len());
    }
}
