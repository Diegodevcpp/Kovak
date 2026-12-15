//! Bounded, frame-sealed detile arenas. A GPU lease is the reuse fence:
//! an arena can reset only when the pool owns its last strong reference.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) const SCRATCH_BYTES: u64 = 16 << 20;
const IDLE: Duration = Duration::from_secs(5);

pub(super) struct Scratch<T> {
    pub(super) buffer: T,
}
struct Arena<T> {
    hold: Arc<Scratch<T>>,
    used: u64,
    frame: u64,
    touched: Instant,
}
pub(super) struct ScratchPool<T> {
    arenas: Vec<Arena<T>>,
    creating: bool,
}
impl<T> ScratchPool<T> {
    pub(super) const fn new() -> Self {
        Self {
            arenas: Vec::new(),
            creating: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) arenas: usize,
    pub(super) create: bool,
}
impl Limits {
    pub(super) fn for_budget(figures: Option<(u64, u64)>, pressure: bool) -> Self {
        let room = figures.map(|(target, used)| target.saturating_sub(used));
        Self {
            arenas: if figures.is_some_and(|(target, _)| target >= 12 << 30)
                && room.is_some_and(|room| room >= 128 << 20)
            {
                4
            } else {
                2
            },
            create: !pressure && room.is_none_or(|room| room >= SCRATCH_BYTES),
        }
    }
}

// Reset admission even if a driver callback fails or unwinds.
struct Creation<'a, T> {
    pool: &'a Mutex<ScratchPool<T>>,
    active: bool,
}
impl<T> Drop for Creation<'_, T> {
    fn drop(&mut self) {
        if self.active {
            self.pool.lock().unwrap_or_else(|e| e.into_inner()).creating = false;
        }
    }
}

pub(super) fn reserve<T: Clone>(
    scratch: &Mutex<ScratchPool<T>>,
    bytes: u64,
    frame: u64,
    now: Instant,
    limits: Limits,
    make: impl FnOnce(u64) -> Option<T>,
) -> Option<(T, u64, Arc<Scratch<T>>)> {
    let len = bytes.checked_next_multiple_of(512)?;
    if len == 0 || len > SCRATCH_BYTES {
        return None;
    }
    let mut retired = Vec::new();
    let mut pool = scratch.lock().unwrap_or_else(|e| e.into_inner());
    let mut i = 0;
    while i < pool.arenas.len() {
        let arena = &pool.arenas[i];
        let idle = Arc::strong_count(&arena.hold) == 1;
        let stale = now.saturating_duration_since(arena.touched) >= IDLE;
        if idle && (stale || !limits.create || pool.arenas.len() > limits.arenas) {
            retired.push(pool.arenas.swap_remove(i));
        } else {
            i += 1;
        }
    }
    for arena in &mut pool.arenas {
        let idle = Arc::strong_count(&arena.hold) == 1;
        // Do not extend a previous frame's lifetime with new work. Once its
        // leases retire, that entire arena becomes available again.
        if !idle && arena.frame != frame {
            continue;
        }
        let at = if idle { 0 } else { arena.used };
        if at + len > SCRATCH_BYTES {
            continue;
        }
        arena.used = at + len;
        arena.frame = frame;
        arena.touched = now;
        let result = (arena.hold.buffer.clone(), at, arena.hold.clone());
        drop(pool);
        drop(retired); // COM resource destruction must not hold the pool mutex.
        return Some(result);
    }
    if pool.creating || !limits.create || pool.arenas.len() >= limits.arenas {
        drop(pool);
        drop(retired);
        return None; // CPU detile remains the nonblocking overflow path.
    }
    pool.creating = true;
    drop(pool);
    let mut creation = Creation {
        pool: scratch,
        active: true,
    };
    drop(retired);
    let buffer = make(SCRATCH_BYTES)?;
    let hold = Arc::new(Scratch { buffer });
    let mut pool = scratch.lock().unwrap_or_else(|e| e.into_inner());
    pool.arenas.push(Arena {
        hold: hold.clone(),
        used: len,
        frame,
        touched: now,
    });
    pool.creating = false;
    creation.active = false;
    Some((hold.buffer.clone(), 0, hold))
}

#[cfg(test)]
mod tests {
    use super::*;
    const TWO: Limits = Limits {
        arenas: 2,
        create: true,
    };

    #[test]
    fn older_frames_drain_instead_of_being_repeatedly_pinned() {
        let pool = Mutex::new(ScratchPool::new());
        let now = Instant::now();
        let first = reserve(&pool, 512, 1, now, TWO, Some).unwrap();
        let same = reserve(&pool, 512, 1, now, TWO, Some).unwrap();
        assert!(Arc::ptr_eq(&first.2, &same.2));
        assert_eq!(same.1, 512);
        let second = reserve(&pool, 512, 2, now, TWO, Some).unwrap();
        assert!(!Arc::ptr_eq(&first.2, &second.2));
        // Both frames still own leases: no old tail can be reused by frame 3.
        assert!(reserve(&pool, 512, 3, now, TWO, |_| panic!("must fall back")).is_none());
        drop(first);
        drop(same);
        let third = reserve(&pool, 512, 3, now, TWO, |_| panic!("must reuse")).unwrap();
        assert!(!Arc::ptr_eq(&second.2, &third.2));
        assert_eq!(third.1, 0);
    }

    #[test]
    fn allocations_are_aligned_disjoint_and_bounded_across_threads() {
        use std::sync::Barrier;
        let pool = Mutex::new(ScratchPool::new());
        let barrier = Barrier::new(8);
        let now = Instant::now();
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        let mut leases = Vec::new();
                        for _ in 0..128 {
                            if let Some(lease) = reserve(&pool, 513, 1, now, TWO, Some) {
                                leases.push(lease);
                            }
                        }
                        barrier.wait(); // Keep all reservations alive through every allocation.
                        leases
                    })
                })
                .collect();
            let leases: Vec<_> = handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect();
            assert!(!leases.is_empty());
            let mut ranges: Vec<_> = leases
                .iter()
                .map(|(_, at, hold)| (Arc::as_ptr(hold) as usize, *at))
                .collect();
            ranges.sort_unstable();
            assert!(
                ranges
                    .windows(2)
                    .all(|p| p[0].0 != p[1].0 || p[0].1 + 1024 <= p[1].1)
            );
            assert!(
                ranges
                    .iter()
                    .all(|(_, at)| at % 512 == 0 && at + 1024 <= SCRATCH_BYTES)
            );
            assert!(pool.lock().unwrap().arenas.len() <= 2);
        });
    }

    #[test]
    fn creation_failure_and_unwind_restore_admission_without_locking_the_driver() {
        let pool = Mutex::new(ScratchPool::<u64>::new());
        let now = Instant::now();
        let attempt = || {
            reserve(&pool, 512, 1, now, TWO, |_| {
                assert!(pool.try_lock().is_ok());
                assert!(reserve(&pool, 512, 1, now, TWO, |_| panic!("nested creation")).is_none());
                None
            })
        };
        assert!(attempt().is_none());
        let panic = std::panic::catch_unwind(|| {
            reserve(&pool, 512, 1, now, TWO, |_| panic!("driver callback"))
        });
        assert!(panic.is_err());
        assert!(reserve(&pool, 512, 1, now, TWO, Some).is_some());
    }

    #[test]
    fn memory_pressure_never_releases_live_leases_or_grows_the_pool() {
        let pool = Mutex::new(ScratchPool::new());
        let now = Instant::now();
        let first = reserve(&pool, SCRATCH_BYTES, 1, now, TWO, Some).unwrap();
        let pressure = Limits::for_budget(Some((1 << 30, 2 << 30)), true);
        assert!(!pressure.create);
        assert!(
            reserve(&pool, 512, 2, now, pressure, |_| panic!(
                "pressure allocation"
            ))
            .is_none()
        );
        assert_eq!(pool.lock().unwrap().arenas.len(), 1);
        drop(first);
        assert!(
            reserve(&pool, 512, 2, now, pressure, |_| panic!(
                "pressure allocation"
            ))
            .is_none()
        );
        assert!(pool.lock().unwrap().arenas.is_empty());
    }

    #[test]
    fn stale_arenas_are_released_outside_the_mutex_when_streaming_resumes() {
        struct Probe {
            pool: Arc<Mutex<ScratchPool<Arc<Probe>>>>,
        }
        impl Drop for Probe {
            fn drop(&mut self) {
                assert!(self.pool.try_lock().is_ok());
            }
        }
        let pool = Arc::new(Mutex::new(ScratchPool::new()));
        let now = Instant::now();
        let lease = reserve(&pool, 512, 1, now, TWO, |_| {
            Some(Arc::new(Probe { pool: pool.clone() }))
        })
        .unwrap();
        drop(lease);
        assert!(reserve(&pool, 512, 2, now + IDLE, TWO, |_| None).is_none());
        assert!(pool.lock().unwrap().arenas.is_empty());
    }

    #[test]
    fn arena_limits_follow_headroom_and_support_a_full_4k_bc7_mip() {
        assert_eq!(SCRATCH_BYTES, 4096 * 4096); // BC7: 1024x1024 blocks, 16 bytes each.
        assert_eq!(Limits::for_budget(None, false).arenas, 2);
        assert_eq!(
            Limits::for_budget(Some((16 << 30, 8 << 30)), false).arenas,
            4
        );
        assert_eq!(
            Limits::for_budget(Some((8 << 30, 4 << 30)), false).arenas,
            2
        );
        assert!(!Limits::for_budget(Some((8 << 30, (8 << 30) - 1)), false).create);
        let pool = Mutex::new(ScratchPool::new());
        assert!(reserve(&pool, SCRATCH_BYTES, 1, Instant::now(), TWO, Some).is_some());
        for bytes in [0, SCRATCH_BYTES + 1, u64::MAX] {
            assert!(
                reserve(&pool, bytes, 1, Instant::now(), TWO, |_| panic!(
                    "invalid size"
                ))
                .is_none()
            );
        }
    }
}
