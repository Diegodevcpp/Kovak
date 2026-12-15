//! CPU budgets for concurrent frame recording and streaming work.
//! Explicit application overrides are resolved by the caller.

/// Leave CPU capacity for audio, title workers, and submission.
pub fn recording_workers(logical: usize) -> usize {
    match logical {
        0..=12 => 6,
        13..=14 => 7,
        _ => 8,
    }
}

/// Respect dedicated background CPUs and the caller's memory-based cap.
pub fn streaming_workers(base: usize, logical: usize, background: usize) -> usize {
    let base = base.max(1);
    if background >= 4 {
        base.min(background)
    } else if logical <= 16 {
        base.min(2)
    } else {
        base
    }
}

/// Avoid extra submission overhead on CPUs where recording is already busy.
pub fn submission_min_weight(frame_threads: usize) -> u64 {
    if frame_threads <= 16 { 512 } else { 256 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_boundaries_preserve_audio_and_submission_capacity() {
        for (threads, record, stream, weight) in [
            (0, 6, 2, 512),
            (4, 6, 2, 512),
            (8, 6, 2, 512),
            (12, 6, 2, 512),
            (13, 7, 2, 512),
            (14, 7, 2, 512),
            (15, 8, 2, 512),
            (16, 8, 2, 512),
            (17, 8, 12, 256),
            (32, 8, 12, 256),
        ] {
            assert_eq!(recording_workers(threads), record);
            assert_eq!(streaming_workers(12, threads, 0), stream);
            assert_eq!(submission_min_weight(threads), weight);
        }
    }
    #[test]
    fn background_placement_and_memory_caps_remain_effective() {
        for threads in 0..=128 {
            for base in 0..=24 {
                for background in 0..=16 {
                    let actual = streaming_workers(base, threads, background);
                    assert!((1..=base.max(1)).contains(&actual));
                    if background >= 4 {
                        assert!(actual <= background);
                    } else if threads <= 16 {
                        assert!(actual <= 2);
                    }
                }
            }
        }
        assert_eq!(streaming_workers(1, 16, 8), 1);
        assert_eq!(streaming_workers(12, 12, 6), 6);
    }
}
