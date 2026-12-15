use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Barrier, mpsc};
use std::time::{Duration, Instant};

fn limits(bytes: usize, entries: usize) -> Limits {
    Limits {
        bytes,
        entries,
        flights: 16,
    }
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "test synchronization deadline"
        );
        std::thread::yield_now();
    }
}

#[test]
fn hot_results_do_not_reload_and_return_the_same_shared_value() {
    let memo = Memo::new(limits(1024, 8));
    let a = memo.get_or_load(1u8, || Ok((vec![7; 64], 64))).unwrap();
    let b = memo
        .get_or_load(1, || panic!("hot key must not reload"))
        .unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(
        memo.stats(),
        Stats {
            hits: 1,
            loads: 1,
            bytes: 64,
            entries: 1,
            ..Stats::default()
        }
    );
}

#[test]
fn eviction_is_lru_and_active_readers_keep_their_result() {
    let memo = Memo::new(limits(10, 2));
    let a = memo.get_or_load(1, || Ok(("first", 5))).unwrap();
    memo.get_or_load(2, || Ok(("second", 5))).unwrap();
    memo.get_or_load(1, || panic!()).unwrap();
    memo.get_or_load(3, || Ok(("third", 5))).unwrap();
    assert_eq!(memo.stats().evicted, 1);
    assert_eq!(*memo.get_or_load(1, || panic!()).unwrap(), "first");
    assert_eq!(
        *memo.get_or_load(2, || Ok(("new second", 5))).unwrap(),
        "new second"
    );
    assert_eq!(*a, "first");
    assert_eq!(memo.stats().bytes, 10);
    assert_eq!(memo.stats().entries, 2);
}

#[test]
fn byte_and_entry_limits_apply_independently() {
    let bytes = Memo::new(limits(9, 100));
    bytes.get_or_load(1, || Ok((1, 6))).unwrap();
    bytes.get_or_load(2, || Ok((2, 4))).unwrap();
    assert_eq!(bytes.stats().bytes, 4);
    assert_eq!(bytes.stats().entries, 1);
    let entries = Memo::new(limits(1000, 2));
    for key in 0..10 {
        entries.get_or_load(key, || Ok((key, 0))).unwrap();
    }
    assert_eq!(entries.stats().bytes, 0);
    assert_eq!(entries.stats().entries, 2);
    assert_eq!(entries.stats().evicted, 8);
}

#[test]
fn oversized_results_do_not_evict_small_hot_results() {
    let memo = Memo::new(limits(10, 2));
    memo.get_or_load(1, || Ok((1, 5))).unwrap();
    for _ in 0..3 {
        assert_eq!(*memo.get_or_load(2, || Ok((2, 11))).unwrap(), 2);
    }
    assert_eq!(*memo.get_or_load(1, || panic!()).unwrap(), 1);
    assert_eq!(memo.stats().entries, 1);
    assert_eq!(memo.stats().bytes, 5);
    assert_eq!(memo.stats().loads, 4);
    assert_eq!(memo.stats().evicted, 0);
}

#[test]
fn disabled_memo_never_retains_or_joins_work() {
    for limits in [
        Limits::disabled(),
        limits(0, 8),
        limits(8, 0),
        Limits {
            flights: 0,
            ..limits(8, 8)
        },
    ] {
        let memo = Memo::new(limits);
        for value in 0..10 {
            assert_eq!(*memo.get_or_load(1, || Ok((value, 1))).unwrap(), value);
        }
        assert_eq!(memo.stats().bypassed, 10);
        assert_eq!(memo.stats().entries, 0);
        assert_eq!(memo.stats().flights, 0);
    }
}

#[test]
fn successful_concurrent_misses_run_one_loader() {
    const N: usize = 12;
    let memo = Memo::new(limits(1024, 8));
    let start = Barrier::new(N);
    let loads = AtomicUsize::new(0);
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..N)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    memo.get_or_load(1, || {
                        loads.fetch_add(1, SeqCst);
                        wait_until(|| memo.stats().joined == (N - 1) as u64);
                        Ok((vec![42; 32], 32))
                    })
                    .unwrap()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(loads.load(SeqCst), 1);
    assert!(results.iter().all(|value| Arc::ptr_eq(&results[0], value)));
    assert_eq!(memo.stats().flights, 0);
    assert_eq!(memo.stats().joined, (N - 1) as u64);
}

#[test]
fn unrelated_loaders_run_without_a_global_loader_lock() {
    let memo = Memo::new(limits(1024, 16));
    let rendezvous = Barrier::new(8);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|key| {
                scope.spawn({
                    let memo = &memo;
                    let rendezvous = &rendezvous;
                    move || {
                        memo.get_or_load(key, || {
                            rendezvous.wait();
                            Ok((key, 1))
                        })
                        .unwrap()
                    }
                })
            })
            .collect();
        for (key, handle) in handles.into_iter().enumerate() {
            assert_eq!(*handle.join().unwrap(), key)
        }
    });
    assert_eq!(memo.stats().entries, 8);
    assert_eq!(memo.stats().loads, 8);
}

#[test]
fn errors_are_shared_with_waiters_but_retry_is_allowed() {
    let memo = Memo::<u8, u8>::new(limits(1024, 8));
    let (started, owner_started) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let released = Mutex::new(released);
    std::thread::scope(|scope| {
        let owner = scope.spawn(|| {
            memo.get_or_load(1, || {
                started.send(()).unwrap();
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Err("temporary I/O error".into())
            })
        });
        owner_started.recv_timeout(Duration::from_secs(5)).unwrap();
        let waiter = scope.spawn(|| memo.get_or_load(1, || panic!("waiter loaded")));
        wait_until(|| memo.stats().joined == 1);
        release.send(()).unwrap();
        assert_eq!(owner.join().unwrap().unwrap_err(), "temporary I/O error");
        assert_eq!(waiter.join().unwrap().unwrap_err(), "temporary I/O error");
    });
    assert_eq!(memo.stats().failures, 1);
    assert_eq!(memo.stats().entries, 0);
    assert_eq!(*memo.get_or_load(1, || Ok((9, 1))).unwrap(), 9);
}

#[test]
fn a_panicking_owner_wakes_waiters_and_does_not_poison_later_loads() {
    let memo = Memo::<u8, u8>::new(limits(1024, 8));
    let (started, owner_started) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let released = Mutex::new(released);
    std::thread::scope(|scope| {
        let owner = scope.spawn(|| {
            memo.get_or_load(1, || {
                started.send(()).unwrap();
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                panic!("simulated decoder panic")
            })
        });
        owner_started.recv_timeout(Duration::from_secs(5)).unwrap();
        let waiter = scope.spawn(|| memo.get_or_load(1, || panic!("waiter loaded")));
        wait_until(|| memo.stats().joined == 1);
        release.send(()).unwrap();
        assert!(owner.join().is_err());
        assert_eq!(waiter.join().unwrap().unwrap_err(), "memo loader panicked");
    });
    assert_eq!(memo.stats().flights, 0);
    assert_eq!(*memo.get_or_load(1, || Ok((5, 1))).unwrap(), 5);
}

#[test]
fn recursive_same_key_returns_an_error_instead_of_waiting_on_itself() {
    let memo = Memo::new(limits(1024, 8));
    let value = memo
        .get_or_load(1, || {
            assert_eq!(
                memo.get_or_load(1, || Ok((9, 1))).unwrap_err(),
                "recursive loading of the same memo key"
            );
            assert_eq!(*memo.get_or_load(2, || Ok((7, 1))).unwrap(), 7);
            Ok((8, 1))
        })
        .unwrap();
    assert_eq!(*value, 8);
    assert_eq!(memo.stats().entries, 2);
}

#[test]
fn flight_limit_bypasses_unrelated_misses_without_growing_bookkeeping() {
    let memo = Memo::new(Limits {
        flights: 1,
        ..limits(1024, 8)
    });
    let (started, owner_started) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let released = Mutex::new(released);
    std::thread::scope(|scope| {
        let owner = scope.spawn(|| {
            memo.get_or_load(1, || {
                started.send(()).unwrap();
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Ok((1, 1))
            })
        });
        owner_started.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(*memo.get_or_load(2, || Ok((2, 1))).unwrap(), 2);
        assert_eq!(memo.stats().flights, 1);
        assert_eq!(memo.stats().entries, 0);
        release.send(()).unwrap();
        owner.join().unwrap().unwrap();
    });
    assert_eq!(memo.stats().bypassed, 1);
    assert_eq!(memo.stats().entries, 1);
}

#[test]
fn clear_detaches_old_loads_without_losing_their_waiters() {
    let memo = Memo::new(limits(1024, 8));
    let (started, owner_started) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let released = Mutex::new(released);
    std::thread::scope(|scope| {
        let owner = scope.spawn(|| {
            memo.get_or_load(1, || {
                started.send(()).unwrap();
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Ok(("old epoch", 1))
            })
        });
        owner_started.recv_timeout(Duration::from_secs(5)).unwrap();
        let waiter = scope.spawn(|| memo.get_or_load(1, || panic!()));
        wait_until(|| memo.stats().joined == 1);
        memo.clear();
        assert_eq!(
            *memo.get_or_load(1, || Ok(("new epoch", 1))).unwrap(),
            "new epoch"
        );
        release.send(()).unwrap();
        assert_eq!(*owner.join().unwrap().unwrap(), "old epoch");
        assert_eq!(*waiter.join().unwrap().unwrap(), "old epoch");
    });
    assert_eq!(*memo.get_or_load(1, || panic!()).unwrap(), "new epoch");
    assert_eq!(memo.stats().entries, 1);
}

#[test]
fn limits_shrink_evicts_old_results_and_disable_does_not_retain_new_results() {
    let memo = Memo::new(limits(100, 10));
    for key in 0..10 {
        memo.get_or_load(key, || Ok((key, 10))).unwrap();
    }
    memo.set_limits(limits(30, 2));
    assert_eq!(memo.stats().entries, 2);
    assert_eq!(memo.stats().bytes, 20);
    assert_eq!(*memo.get_or_load(9, || panic!()).unwrap(), 9);
    memo.set_limits(Limits::disabled());
    assert_eq!(memo.stats().entries, 0);
    assert_eq!(memo.stats().bytes, 0);
    assert_eq!(*memo.get_or_load(9, || Ok((99, 1))).unwrap(), 99);
    memo.set_limits(limits(100, 10));
    assert_eq!(*memo.get_or_load(9, || Ok((999, 1))).unwrap(), 999);
}

#[test]
fn eviction_and_clear_destroy_values_after_releasing_the_map_lock() {
    struct Value {
        memo: std::sync::Weak<Memo<u8, Value>>,
        drops: Arc<AtomicUsize>,
    }
    impl Drop for Value {
        fn drop(&mut self) {
            let memo = self.memo.upgrade().unwrap();
            assert!(
                memo.state.try_lock().is_ok(),
                "value destruction under the memo lock"
            );
            self.drops.fetch_add(1, SeqCst);
        }
    }
    let drops = Arc::new(AtomicUsize::new(0));
    let memo = Arc::new(Memo::new(limits(1, 1)));
    let make = || {
        Ok((
            Value {
                memo: Arc::downgrade(&memo),
                drops: drops.clone(),
            },
            1,
        ))
    };
    drop(memo.get_or_load(1, make).unwrap());
    drop(memo.get_or_load(2, make).unwrap());
    assert_eq!(drops.load(SeqCst), 1);
    memo.clear();
    assert_eq!(drops.load(SeqCst), 2);
    drop(memo.get_or_load(3, make).unwrap());
    memo.set_limits(Limits::disabled());
    assert_eq!(drops.load(SeqCst), 3);
}

#[test]
fn randomized_lru_matches_an_independent_ordered_reference() {
    let memo = Memo::new(limits(100, 12));
    let mut reference: Vec<(u8, usize, u64)> = Vec::new();
    let mut seed = 0xa409_3822_299f_31d0u64;
    for turn in 0..30_000u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let key = seed as u8 % 32;
        let cost = ((seed >> 8) % 150) as usize;
        let expected = if let Some(at) = reference.iter().position(|r| r.0 == key) {
            let entry = reference.remove(at);
            reference.push(entry);
            entry.2
        } else {
            if cost <= 100 {
                while reference.len() >= 12
                    || reference.iter().map(|e| e.1).sum::<usize>() > 100 - cost
                {
                    reference.remove(0);
                }
                reference.push((key, cost, turn));
            }
            turn
        };
        assert_eq!(
            *memo.get_or_load(key, || Ok((turn, cost))).unwrap(),
            expected
        );
        let stats = memo.stats();
        assert_eq!(stats.entries, reference.len());
        assert_eq!(stats.bytes, reference.iter().map(|e| e.1).sum::<usize>());
        if turn % 137 == 0 {
            memo.clear();
            reference.clear();
        }
    }
}

#[test]
fn old_completion_cannot_remove_a_newer_still_running_flight_for_the_same_key() {
    let memo = Memo::new(limits(1024, 8));
    let (old_started, old_ready) = mpsc::channel();
    let (old_release, old_wait) = mpsc::channel();
    let old_wait = Mutex::new(old_wait);
    let (new_started, new_ready) = mpsc::channel();
    let (new_release, new_wait) = mpsc::channel();
    let new_wait = Mutex::new(new_wait);
    std::thread::scope(|scope| {
        let old = scope.spawn(|| {
            memo.get_or_load(1, || {
                old_started.send(()).unwrap();
                old_wait
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Ok(("old", 1))
            })
        });
        old_ready.recv_timeout(Duration::from_secs(5)).unwrap();
        memo.clear();
        let new = scope.spawn(|| {
            memo.get_or_load(1, || {
                new_started.send(()).unwrap();
                new_wait
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Ok(("new", 1))
            })
        });
        new_ready.recv_timeout(Duration::from_secs(5)).unwrap();
        old_release.send(()).unwrap();
        assert_eq!(*old.join().unwrap().unwrap(), "old");
        assert_eq!(memo.stats().flights, 1);
        assert_eq!(memo.stats().entries, 0);
        let waiter = scope.spawn(|| memo.get_or_load(1, || panic!("new flight was lost")));
        wait_until(|| memo.stats().joined == 1);
        new_release.send(()).unwrap();
        assert_eq!(*new.join().unwrap().unwrap(), "new");
        assert_eq!(*waiter.join().unwrap().unwrap(), "new");
    });
    assert_eq!(*memo.get_or_load(1, || panic!()).unwrap(), "new");
    assert_eq!(memo.stats().flights, 0);
}

#[test]
fn disabling_retention_wakes_existing_waiters_without_caching_their_completion() {
    let memo = Memo::new(limits(1024, 8));
    let (started, ready) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    std::thread::scope(|scope| {
        let owner = scope.spawn(|| {
            memo.get_or_load(1, || {
                started.send(()).unwrap();
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Ok((77, 1))
            })
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let waiter = scope.spawn(|| memo.get_or_load(1, || panic!()));
        wait_until(|| memo.stats().joined == 1);
        memo.set_limits(Limits::disabled());
        assert_eq!(*memo.get_or_load(1, || Ok((88, 1))).unwrap(), 88);
        release.send(()).unwrap();
        assert_eq!(*owner.join().unwrap().unwrap(), 77);
        assert_eq!(*waiter.join().unwrap().unwrap(), 77);
    });
    assert_eq!(memo.stats().entries, 0);
    assert_eq!(memo.stats().bytes, 0);
    assert_eq!(memo.stats().flights, 0);
}

#[test]
fn maximum_byte_cost_is_accounted_without_overflow() {
    let memo = Memo::new(limits(usize::MAX, 2));
    memo.get_or_load(1, || Ok((1, usize::MAX))).unwrap();
    assert_eq!(memo.stats().bytes, usize::MAX);
    memo.get_or_load(2, || Ok((2, 1))).unwrap();
    assert_eq!(memo.stats().bytes, 1);
    assert_eq!(memo.stats().entries, 1);
    assert_eq!(memo.stats().evicted, 1);
    memo.clear();
    assert_eq!(memo.stats().bytes, 0);
}

#[test]
fn recovering_a_poisoned_metadata_mutex_does_not_lose_ready_entries() {
    let memo = Memo::new(limits(1024, 8));
    memo.get_or_load(1, || Ok((7, 1))).unwrap();
    std::thread::scope(|scope| {
        let poisoned = scope.spawn(|| {
            let _guard = memo.state.lock().unwrap();
            panic!("simulated interruption while holding metadata");
        });
        assert!(poisoned.join().is_err());
    });
    assert_eq!(
        *memo
            .get_or_load(1, || panic!("ready entry was lost"))
            .unwrap(),
        7
    );
    assert_eq!(*memo.get_or_load(2, || Ok((8, 1))).unwrap(), 8);
    assert_eq!(memo.stats().entries, 2);
    memo.clear();
    assert_eq!(memo.stats().entries, 0);
}

#[test]
fn parallel_hot_reads_and_limit_changes_keep_bounds_and_make_progress() {
    let memo = Memo::new(limits(256, 16));
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|worker| {
                scope.spawn({
                    let memo = &memo;
                    move || {
                        for turn in 0..1000 {
                            let key = (turn + worker) % 32;
                            let result = memo.get_or_load(key, || Ok((key, 16))).unwrap();
                            assert_eq!(*result, key);
                            if worker == 0 && turn % 31 == 0 {
                                memo.clear()
                            }
                            if worker == 1 && turn % 29 == 0 {
                                memo.set_limits(limits(128 + (turn % 2) * 128, 16))
                            }
                        }
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap()
        }
    });
    let state = memo.state.lock().unwrap();
    assert!(state.stats.bytes <= state.limits.bytes);
    assert!(state.ready.len() <= state.limits.entries);
    assert!(state.flights.is_empty());
}
