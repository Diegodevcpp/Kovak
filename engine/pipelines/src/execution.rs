//! Bounded work delivery for offline conversion and shader preparation.
//! Budget includes work held by consumers, not just items waiting in the queue.

use std::collections::VecDeque;
use std::ops::Deref;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Normal,
    Interactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Open,
    Draining,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closed;

impl std::fmt::Display for Closed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("shader worker exited during discovery")
    }
}
impl std::error::Error for Closed {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueStats {
    pub submitted: usize,
    pub completed: usize,
    pub cancelled: usize,
    pub active: usize,
    pub waiting: usize,
    pub outstanding_bytes: usize,
    pub peak_bytes: usize,
    pub peak_jobs: usize,
}

struct Entry<T> {
    item: T,
    bytes: usize,
}

struct State<T> {
    phase: Phase,
    normal: VecDeque<Entry<T>>,
    interactive: VecDeque<Entry<T>>,
    burst: u8,
    stats: QueueStats,
}

impl<T> Default for State<T> {
    fn default() -> Self {
        Self {
            phase: Phase::Open,
            normal: VecDeque::new(),
            interactive: VecDeque::new(),
            burst: 0,
            stats: QueueStats::default(),
        }
    }
}

pub struct WorkQueue<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
    space: Condvar,
    max_jobs: usize,
}

impl<T> WorkQueue<T> {
    pub fn new(max_jobs: usize) -> Self {
        assert!(max_jobs != 0, "a work queue needs at least one slot");
        Self {
            state: Mutex::new(State::default()),
            ready: Condvar::new(),
            space: Condvar::new(),
            max_jobs,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One item larger than the byte limit is admitted when the queue is empty.
    /// A count limit independently bounds zero-sized jobs and scheduler overhead.
    pub fn push(
        &self,
        item: T,
        bytes: usize,
        priority: Priority,
        byte_limit: usize,
    ) -> Result<(), Closed> {
        let mut state = self.lock();
        while state.phase == Phase::Open
            && (state.stats.active + state.stats.waiting >= self.max_jobs
                || (state.stats.active + state.stats.waiting != 0
                    && bytes > byte_limit.saturating_sub(state.stats.outstanding_bytes)))
        {
            state = self.space.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        if state.phase != Phase::Open {
            return Err(Closed);
        }
        // Saturation in the admission test never permits accounting overflow.
        state.stats.outstanding_bytes = state
            .stats
            .outstanding_bytes
            .checked_add(bytes)
            .expect("work budget overflow");
        state.stats.submitted += 1;
        state.stats.waiting += 1;
        state.stats.peak_bytes = state.stats.peak_bytes.max(state.stats.outstanding_bytes);
        state.stats.peak_jobs = state
            .stats
            .peak_jobs
            .max(state.stats.active + state.stats.waiting);
        let entry = Entry { item, bytes };
        match priority {
            Priority::Normal => state.normal.push_back(entry),
            Priority::Interactive => state.interactive.push_back(entry),
        }
        self.ready.notify_one();
        Ok(())
    }

    /// Rechecks external throttling on a bounded timeout as well as completions.
    /// Interactive work has priority, with a normal item after eight such jobs
    /// to keep long discovery streams from starving background work.
    pub fn take(&self, slots: &impl Fn() -> usize) -> Option<Lease<'_, T>> {
        let mut state = self.lock();
        loop {
            if state.phase == Phase::Cancelled {
                return None;
            }
            if state.stats.waiting != 0 && state.stats.active < slots().max(1) {
                let urgent =
                    !state.interactive.is_empty() && (state.normal.is_empty() || state.burst < 8);
                let entry = if urgent {
                    state.burst = state.burst.saturating_add(1).min(8);
                    state.interactive.pop_front().unwrap()
                } else {
                    state.burst = 0;
                    state.normal.pop_front().unwrap()
                };
                state.stats.active += 1;
                state.stats.waiting -= 1;
                return Some(Lease {
                    queue: self,
                    entry: Some(entry),
                });
            }
            if state.phase == Phase::Draining && state.stats.waiting == 0 {
                return None;
            }
            state = self
                .ready
                .wait_timeout(state, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    pub fn close(&self) {
        let mut state = self.lock();
        if state.phase == Phase::Open {
            state.phase = Phase::Draining;
        }
        self.ready.notify_all();
        self.space.notify_all();
    }

    /// Cancel only unstarted jobs. Active leases retain their budget until drop.
    pub fn cancel(&self) {
        let mut state = self.lock();
        state.phase = Phase::Cancelled;
        let normal = std::mem::take(&mut state.normal);
        let interactive = std::mem::take(&mut state.interactive);
        let bytes: usize = normal
            .iter()
            .chain(&interactive)
            .map(|entry| entry.bytes)
            .sum();
        state.stats.outstanding_bytes -= bytes;
        state.stats.cancelled += state.stats.waiting;
        state.stats.waiting = 0;
        self.ready.notify_all();
        self.space.notify_all();
        drop(state);
        drop((normal, interactive));
    }

    pub fn stats(&self) -> QueueStats {
        self.lock().stats
    }

    /// Closing on scope exit also handles discovery errors before normal EOF.
    pub fn producer(&self) -> Producer<'_, T> {
        Producer(self)
    }

    /// Also cover worker setup and completion code outside a job lease.
    pub fn worker(&self) -> Worker<'_, T> {
        Worker(self)
    }
}

pub struct Worker<'a, T>(&'a WorkQueue<T>);
impl<T> Drop for Worker<'_, T> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.cancel();
        }
    }
}

pub struct Producer<'a, T>(&'a WorkQueue<T>);
impl<T> Drop for Producer<'_, T> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.cancel();
        } else {
            self.0.close();
        }
    }
}

/// Completion is tied to ownership. A worker panic cancels pending work and
/// wakes blocked producers before returning its own memory and concurrency slot.
pub struct Lease<'a, T> {
    queue: &'a WorkQueue<T>,
    entry: Option<Entry<T>>,
}
impl<T> Deref for Lease<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.entry.as_ref().unwrap().item
    }
}
impl<T> Drop for Lease<'_, T> {
    fn drop(&mut self) {
        let failed = std::thread::panicking();
        if failed {
            self.queue.cancel();
        }
        let entry = self.entry.take().unwrap();
        // Release the allocation before advertising its budget as reusable.
        let bytes = entry.bytes;
        drop(entry);
        let mut state = self.queue.lock();
        state.stats.active -= 1;
        state.stats.outstanding_bytes -= bytes;
        if failed {
            state.stats.cancelled += 1;
        } else {
            state.stats.completed += 1;
        }
        self.queue.space.notify_all();
        self.queue.ready.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    #[test]
    fn priority_is_fifo_with_bounded_background_starvation() {
        let q = WorkQueue::new(64);
        for value in 0..3 {
            q.push(value, 1, Priority::Normal, 64).unwrap();
        }
        for value in 100..120 {
            q.push(value, 1, Priority::Interactive, 64).unwrap();
        }
        q.close();
        let mut got = Vec::new();
        while let Some(job) = q.take(&|| 1) {
            got.push(*job);
        }
        assert_eq!(&got[..9], &[100, 101, 102, 103, 104, 105, 106, 107, 0]);
        assert_eq!(
            got.iter().copied().filter(|&v| v < 100).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(q.stats().completed, 23);
        assert_eq!(q.stats().outstanding_bytes, 0);
    }

    #[test]
    fn memory_is_held_until_the_consumer_releases_its_lease() {
        let q = WorkQueue::new(10);
        q.push(1, 10, Priority::Normal, 10).unwrap();
        let job = q.take(&|| 1).unwrap();
        std::thread::scope(|scope| {
            let (started, receive) = std::sync::mpsc::channel();
            let queue = &q;
            let producer = scope.spawn(move || {
                started.send(()).unwrap();
                queue.push(2, 10, Priority::Normal, 10).unwrap();
            });
            receive.recv().unwrap();
            assert_eq!(q.stats().outstanding_bytes, 10);
            drop(job);
            producer.join().unwrap();
        });
        q.close();
        assert_eq!(*q.take(&|| 1).unwrap(), 2);
        assert!(q.take(&|| 1).is_none());
    }

    #[test]
    fn cancellation_returns_queued_resources_and_wakes_producers() {
        let q = WorkQueue::new(1);
        q.push(1, 100, Priority::Normal, 1).unwrap();
        std::thread::scope(|scope| {
            let producer = scope.spawn(|| q.push(2, 100, Priority::Normal, 1));
            q.cancel();
            assert!(producer.join().unwrap().is_err());
        });
        assert!(q.take(&|| 1).is_none());
        assert_eq!(q.stats().outstanding_bytes, 0);
        assert_eq!(q.stats().cancelled, 1);
    }

    #[test]
    fn a_panicking_consumer_cancels_without_leaking_its_lease() {
        let q = WorkQueue::new(2);
        q.push(1, 10, Priority::Normal, 20).unwrap();
        q.push(2, 10, Priority::Normal, 20).unwrap();
        std::thread::scope(|scope| {
            assert!(
                scope
                    .spawn(|| {
                        let _job = q.take(&|| 1).unwrap();
                        panic!("worker failed");
                    })
                    .join()
                    .is_err()
            );
        });
        assert!(q.take(&|| 1).is_none());
        assert!(q.push(3, 10, Priority::Normal, 20).is_err());
        assert_eq!(q.stats().cancelled, 2);
        assert_eq!(q.stats().outstanding_bytes, 0);
        assert_eq!(q.stats().active, 0);
    }

    #[test]
    fn a_producer_guard_closes_and_drains_every_job() {
        let q = WorkQueue::new(64);
        let count = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let producer = q.producer();
            for _ in 0..4 {
                scope.spawn(|| {
                    while let Some(job) = q.take(&|| 3) {
                        count.fetch_add(*job, Relaxed);
                    }
                });
            }
            for _ in 0..1000 {
                q.push(1, 1, Priority::Normal, 32).unwrap();
            }
            drop(producer);
        });
        assert_eq!(count.into_inner(), 1000);
        let stats = q.stats();
        assert_eq!(stats.submitted, stats.completed);
        assert_eq!(stats.waiting + stats.active + stats.outstanding_bytes, 0);
        assert!(stats.peak_bytes <= 32 && stats.peak_jobs <= 32);
    }

    #[test]
    fn job_limit_bounds_zero_byte_items() {
        let q = WorkQueue::new(1);
        q.push((), 0, Priority::Normal, 0).unwrap();
        std::thread::scope(|scope| {
            let producer = scope.spawn(|| q.push((), 0, Priority::Normal, 0));
            q.cancel();
            assert!(producer.join().unwrap().is_err());
        });
        assert_eq!(q.stats().peak_jobs, 1);
    }

    #[test]
    fn oversized_items_can_make_progress_without_sharing_the_budget() {
        let q = WorkQueue::new(2);
        q.push((), 1000, Priority::Normal, 100).unwrap();
        assert_eq!(q.stats().peak_bytes, 1000);
        drop(q.take(&|| 0).unwrap());
        q.push((), 1, Priority::Normal, 100).unwrap();
        q.close();
        drop(q.take(&|| 0).unwrap());
        assert!(q.take(&|| 0).is_none());
    }

    #[test]
    fn increasing_an_external_worker_limit_wakes_without_a_completion() {
        let q = WorkQueue::new(2);
        let cap = AtomicUsize::new(1);
        q.push(1, 1, Priority::Normal, 2).unwrap();
        q.push(2, 1, Priority::Normal, 2).unwrap();
        let first = q.take(&|| cap.load(Relaxed)).unwrap();
        std::thread::scope(|scope| {
            let (sent, received) = std::sync::mpsc::channel();
            let queue = &q;
            let limit = &cap;
            scope.spawn(move || {
                let job = queue.take(&|| limit.load(Relaxed)).unwrap();
                sent.send(*job).unwrap();
            });
            cap.store(2, Relaxed);
            let got = received.recv_timeout(Duration::from_secs(2));
            if got.is_err() {
                q.cancel();
            }
            assert_eq!(got.unwrap(), 2);
        });
        drop(first);
        assert_eq!(q.stats().completed, 2);
    }

    #[test]
    fn long_interactive_streams_do_not_overflow_the_fairness_counter() {
        let q = WorkQueue::new(512);
        for n in 0..512 {
            q.push(n, 0, Priority::Interactive, 0).unwrap();
        }
        q.close();
        for n in 0..512 {
            assert_eq!(*q.take(&|| 1).unwrap(), n);
        }
        assert!(q.take(&|| 1).is_none());
    }

    #[test]
    fn panic_before_taking_a_job_still_cancels_a_guarded_worker() {
        let q = WorkQueue::new(1);
        q.push(1, 10, Priority::Normal, 10).unwrap();
        std::thread::scope(|scope| {
            assert!(
                scope
                    .spawn(|| {
                        let _worker = q.worker();
                        panic!("setup failure");
                    })
                    .join()
                    .is_err()
            );
        });
        assert!(q.take(&|| 1).is_none());
        assert_eq!(q.stats().cancelled, 1);
        assert_eq!(q.stats().outstanding_bytes, 0);
    }
}
