//! Bounded in-memory results with per-key single-flight loading.
//!
//! The loader runs outside all map locks. Eviction removes only the
//! cache's reference; active readers own their result until they finish.

use kovak_core::keyed_queue::KeyedQueue;
#[path = "memo/budget.rs"]
pub mod budget;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub bytes: usize,
    pub entries: usize,
    pub flights: usize,
}

impl Limits {
    pub const fn disabled() -> Self {
        Self {
            bytes: 0,
            entries: 0,
            flights: 0,
        }
    }
    fn enabled(self) -> bool {
        self.bytes != 0 && self.entries != 0 && self.flights != 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub hits: u64,
    pub joined: u64,
    pub loads: u64,
    pub bypassed: u64,
    pub evicted: u64,
    pub failures: u64,
    pub bytes: usize,
    pub entries: usize,
    pub flights: usize,
}

struct Ready<V> {
    value: Arc<V>,
    cost: usize,
}

enum Outcome<V> {
    Loading(ThreadId),
    Done(Result<Arc<V>, String>),
}

struct Flight<V> {
    outcome: Mutex<Outcome<V>>,
    changed: Condvar,
}

impl<V> Flight<V> {
    fn new() -> Self {
        Self {
            outcome: Mutex::new(Outcome::Loading(std::thread::current().id())),
            changed: Condvar::new(),
        }
    }

    fn wait(&self) -> Result<Arc<V>, String> {
        let mut state = self.outcome.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*state {
                Outcome::Done(result) => return result.clone(),
                Outcome::Loading(owner) if *owner == std::thread::current().id() => {
                    return Err("recursive loading of the same memo key".into());
                }
                Outcome::Loading(_) => {
                    state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
                }
            }
        }
    }

    fn finish(&self, result: Result<Arc<V>, String>) {
        *self.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Outcome::Done(result);
        self.changed.notify_all();
    }
}

struct State<K, V> {
    ready: KeyedQueue<K, Ready<V>, 1>,
    flights: HashMap<K, Arc<Flight<V>>>,
    limits: Limits,
    epoch: u64,
    stats: Stats,
}

/// Payload byte and entry limits bound retained results; the separate
/// flight limit bounds bookkeeping for concurrent misses. Excess misses
/// run uncached instead of blocking unrelated keys or growing the map.
pub struct Memo<K, V> {
    state: Mutex<State<K, V>>,
}

impl<K: Copy + Eq + Hash, V> Memo<K, V> {
    pub fn new(limits: Limits) -> Self {
        Self {
            state: Mutex::new(State {
                ready: KeyedQueue::new(),
                flights: HashMap::new(),
                limits,
                epoch: 0,
                stats: Stats::default(),
            }),
        }
    }

    pub fn stats(&self) -> Stats {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Stats {
            entries: state.ready.len(),
            flights: state.flights.len(),
            ..state.stats
        }
    }

    /// Drop retained results outside the lock and stop old loads from
    /// repopulating it. Existing waiters still receive their load's result.
    pub fn clear(&self) {
        let retired = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.epoch = state.epoch.wrapping_add(1);
            state.stats.bytes = 0;
            let ready = std::mem::take(&mut state.ready);
            let flights = std::mem::take(&mut state.flights);
            (ready, flights)
        };
        drop(retired);
    }

    /// Change both bounds, evicting old entries first. Disabling also
    /// detaches flights so an old owner cannot publish into a new session.
    pub fn set_limits(&self, limits: Limits) {
        let mut retired = Vec::new();
        let detached;
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.limits = limits;
            if !limits.enabled() {
                state.epoch = state.epoch.wrapping_add(1);
                detached = Some(std::mem::take(&mut state.flights));
            } else {
                detached = None;
            }
            while state.stats.bytes > limits.bytes
                || state.ready.len() > limits.entries
                || !limits.enabled()
            {
                let Some((_, entry)) = state.ready.pop_front(0) else {
                    break;
                };
                state.stats.bytes -= entry.cost;
                state.stats.evicted = state.stats.evicted.saturating_add(1);
                retired.push(entry);
            }
        }
        drop((retired, detached));
    }

    /// A successful loader supplies the payload and its full retained cost.
    /// Errors are shared only with current waiters, never negative-cached.
    /// Panics wake waiters before resuming the owner's unwind.
    pub fn get_or_load(
        &self,
        key: K,
        load: impl FnOnce() -> Result<(V, usize), String>,
    ) -> Result<Arc<V>, String> {
        enum Decision<V> {
            Hit(Arc<V>),
            Wait(Arc<Flight<V>>),
            Own(Arc<Flight<V>>, u64),
            Bypass,
        }
        let decision = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.limits.enabled() {
                state.stats.bypassed = state.stats.bypassed.saturating_add(1);
                Decision::Bypass
            } else if let Some(value) = state.ready.get(&key).map(|ready| ready.value.clone()) {
                state.ready.move_to(&key, 0, false);
                state.stats.hits = state.stats.hits.saturating_add(1);
                Decision::Hit(value)
            } else if let Some(flight) = state.flights.get(&key).cloned() {
                state.stats.joined = state.stats.joined.saturating_add(1);
                Decision::Wait(flight)
            } else if state.flights.len() >= state.limits.flights {
                state.stats.bypassed = state.stats.bypassed.saturating_add(1);
                Decision::Bypass
            } else {
                let flight = Arc::new(Flight::new());
                state.flights.insert(key, flight.clone());
                state.stats.loads = state.stats.loads.saturating_add(1);
                Decision::Own(flight, state.epoch)
            }
        };
        let (flight, epoch) = match decision {
            Decision::Hit(value) => return Ok(value),
            Decision::Wait(flight) => return flight.wait(),
            Decision::Bypass => return load().map(|(value, _)| Arc::new(value)),
            Decision::Own(flight, epoch) => (flight, epoch),
        };
        let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load));
        let (value, cost, panic) = match loaded {
            Ok(Ok((value, cost))) => (Ok(Arc::new(value)), cost, None),
            Ok(Err(error)) => (Err(error), 0, None),
            Err(panic) => (Err("memo loader panicked".into()), 0, Some(panic)),
        };
        let mut retired = Vec::new();
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let current = state.epoch == epoch
                && state
                    .flights
                    .get(&key)
                    .is_some_and(|f| Arc::ptr_eq(f, &flight));
            if current {
                // Publish completion while the key still owns its gate. A new
                // reader cannot start a duplicate load between these steps.
                flight.finish(value.clone());
                state.flights.remove(&key);
                if let Ok(value) = &value {
                    let limits = state.limits;
                    if limits.enabled() && cost <= limits.bytes {
                        while state.ready.len() >= limits.entries
                            || state.stats.bytes > limits.bytes - cost
                        {
                            let Some((_, entry)) = state.ready.pop_front(0) else {
                                break;
                            };
                            state.stats.bytes -= entry.cost;
                            state.stats.evicted = state.stats.evicted.saturating_add(1);
                            retired.push(entry);
                        }
                        state.stats.bytes += cost;
                        if let Some(old) = state.ready.push_back(
                            0,
                            key,
                            Ready {
                                value: value.clone(),
                                cost,
                            },
                        ) {
                            state.stats.bytes -= old.cost;
                            retired.push(old);
                        }
                    }
                } else {
                    state.stats.failures = state.stats.failures.saturating_add(1);
                }
            } else {
                flight.finish(value.clone());
            }
        }
        drop(retired);
        if let Some(panic) = panic {
            std::panic::resume_unwind(panic)
        }
        value
    }
}

#[cfg(test)]
#[path = "memo/tests.rs"]
mod tests;
