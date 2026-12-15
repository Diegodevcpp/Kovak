use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, mpsc};

#[test]
fn returned_space_satisfies_a_waiter_while_the_original_creator_still_owns_growth() {
    let refill = Refill::new();
    let pieces = Mutex::new(Vec::new());
    let owner = refill.begin(Duration::ZERO).unwrap();
    let (attempted, attempt) = mpsc::channel();
    let (completed, result) = mpsc::channel();
    thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let answer = refill.get_or_grow(
                Duration::from_secs(5),
                || {
                    let answer = pieces.lock().unwrap().pop().map(Some);
                    attempted.send(()).unwrap();
                    answer
                },
                || panic!("a second creator must not run"),
            );
            completed.send(answer).unwrap();
        });
        attempt.recv_timeout(Duration::from_secs(2)).unwrap();
        pieces.lock().unwrap().push(17);
        refill.notify_space();
        assert_eq!(
            result.recv_timeout(Duration::from_secs(2)).unwrap(),
            Some(17)
        );
        worker.join().unwrap();
        assert!(
            refill.begin(Duration::ZERO).is_none(),
            "the original growth permit must remain owned"
        );
    });
    drop(owner);
    assert!(refill.begin(Duration::ZERO).is_some());
}

#[test]
fn several_waiters_reuse_returned_pieces_without_releasing_the_creator() {
    const N: usize = 8;
    let refill = Refill::new();
    let pieces = Mutex::new(Vec::new());
    let owner = refill.begin(Duration::ZERO).unwrap();
    let (attempted, attempt) = mpsc::channel();
    let (completed, result) = mpsc::channel();
    thread::scope(|scope| {
        let workers: Vec<_> = (0..N)
            .map(|_| {
                scope.spawn(|| {
                    let answer = refill.get_or_grow(
                        Duration::from_secs(5),
                        || {
                            attempted.send(()).unwrap();
                            pieces.lock().unwrap().pop().map(Some)
                        },
                        || panic!("returned pieces should avoid growth"),
                    );
                    completed.send(answer.unwrap()).unwrap();
                })
            })
            .collect();
        for _ in 0..N {
            attempt.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        pieces.lock().unwrap().extend(0..N);
        refill.notify_space();
        let mut values: Vec<_> = (0..N)
            .map(|_| result.recv_timeout(Duration::from_secs(2)).unwrap())
            .collect();
        values.sort_unstable();
        assert_eq!(values, (0..N).collect::<Vec<_>>());
        for worker in workers {
            worker.join().unwrap();
        }
        assert!(refill.begin(Duration::ZERO).is_none());
    });
    drop(owner);
}

#[test]
fn a_wakeup_that_has_no_fitting_space_never_starts_a_second_creator() {
    let refill = Arc::new(Refill::new());
    let started = AtomicUsize::new(0);
    let owner = refill.begin(Duration::ZERO).unwrap();
    thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            refill.get_or_grow(
                Duration::from_millis(30),
                || {
                    started.fetch_add(1, SeqCst);
                    None::<Option<usize>>
                },
                || panic!("spurious wakeup started growth"),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while started.load(SeqCst) == 0 {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        for _ in 0..100 {
            refill.notify_space();
        }
        assert_eq!(waiter.join().unwrap(), None);
        assert!(refill.begin(Duration::ZERO).is_none());
    });
    drop(owner);
}

#[test]
fn the_ownership_handoff_rechecks_returned_space_before_calling_the_driver() {
    let refill = Refill::new();
    let mut attempts = [None, None, Some(Some(29))].into_iter();
    let result = refill.get_or_grow(
        Duration::ZERO,
        || attempts.next().unwrap(),
        || panic!("third check had space"),
    );
    assert_eq!(result, Some(29));
    assert!(refill.begin(Duration::ZERO).is_some());
}

#[test]
fn a_return_published_during_the_final_check_cannot_be_lost_before_sleep() {
    let refill = Refill::new();
    let owner = refill.begin(Duration::ZERO).unwrap();
    let pieces = Mutex::new(Vec::new());
    let checks = AtomicUsize::new(0);
    let (checking, entered_check) = mpsc::channel();
    let (resume, resumed) = mpsc::channel();
    let resumed = Mutex::new(resumed);
    let (completed, result) = mpsc::channel();
    thread::scope(|scope| {
        let waiter = scope.spawn(|| {
            let value = refill.get_or_grow(
                Duration::from_secs(5),
                || {
                    let value = pieces.lock().unwrap().pop().map(Some);
                    if checks.fetch_add(1, SeqCst) == 1 {
                        checking.send(()).unwrap();
                        resumed
                            .lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(2))
                            .unwrap();
                    }
                    value
                },
                || panic!("existing creator remains active"),
            );
            completed.send(value).unwrap();
        });
        entered_check.recv_timeout(Duration::from_secs(2)).unwrap();
        pieces.lock().unwrap().push(83);
        refill.notify_space();
        resume.send(()).unwrap();
        assert_eq!(
            result.recv_timeout(Duration::from_secs(2)).unwrap(),
            Some(83)
        );
        waiter.join().unwrap();
        assert!(refill.begin(Duration::ZERO).is_none());
    });
    drop(owner);
}

#[test]
fn pool_checks_run_without_the_gate_mutex_held() {
    let refill = Refill::new();
    let checks = AtomicUsize::new(0);
    let result = refill.get_or_grow(
        Duration::ZERO,
        || {
            assert!(refill.state.try_lock().is_ok());
            checks.fetch_add(1, SeqCst);
            None
        },
        || {
            assert!(refill.state.try_lock().is_ok());
            Some(71)
        },
    );
    assert_eq!(result, Some(71));
    assert_eq!(checks.load(SeqCst), 3);
}

#[test]
fn a_panicking_creator_releases_the_gate_for_the_next_request() {
    let refill = Refill::new();
    let failed = std::panic::catch_unwind(|| {
        refill.get_or_grow(
            Duration::ZERO,
            || None::<Option<usize>>,
            || panic!("driver wrapper panicked"),
        )
    });
    assert!(failed.is_err());
    assert_eq!(
        refill.get_or_grow(Duration::ZERO, || None, || Some(41)),
        Some(41)
    );
}
