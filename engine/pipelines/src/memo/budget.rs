//! Hysteresis for optional retained CPU results. This changes only memo
//! retention, never the runtime's active worker or GPU memory budgets.

use super::Limits;
use std::time::Duration;

/// Rate-limit an optional system query without coupling the policy to an
/// OS clock. Callers can skip acquiring their own lock under contention.
pub struct Poll {
    budget: Budget,
    interval: Duration,
    last: Option<Duration>,
}

impl Poll {
    pub fn new(limits: Limits, interval: Duration) -> Self {
        Self {
            budget: Budget::new(limits),
            interval,
            last: None,
        }
    }

    pub fn paused(&self) -> bool {
        self.budget.paused()
    }

    pub fn sample(
        &mut self,
        now: Duration,
        sample: impl FnOnce() -> Option<(u64, u64)>,
    ) -> Option<Limits> {
        if !self.budget.configured.enabled() {
            return None;
        }
        if let Some(last) = self.last {
            // A reset clock cannot postpone maintenance indefinitely.
            if now >= last && now - last < self.interval {
                return None;
            }
        }
        self.last = Some(now);
        self.budget.update(sample())
    }
}

const MIB: u64 = 1 << 20;

#[derive(Debug)]
pub struct Budget {
    configured: Limits,
    paused: bool,
    pause_below: u64,
    resume_at: u64,
}

impl Budget {
    pub fn new(configured: Limits) -> Self {
        let cost = u64::try_from(configured.bytes).unwrap_or(u64::MAX);
        let pause_below = cost.saturating_mul(4).max(256 * MIB);
        let resume_at = pause_below.saturating_add(256 * MIB);
        Self {
            configured,
            paused: false,
            pause_below,
            resume_at,
        }
    }

    /// Return a limit change only at a state transition. Unknown system
    /// figures preserve the previous policy, avoiding repeated clears.
    pub fn update(&mut self, available: Option<(u64, u64)>) -> Option<Limits> {
        if !self.configured.enabled() {
            return None;
        }
        let (commit, physical) = available?;
        let free = commit.min(physical);
        if !self.paused && free < self.pause_below {
            self.paused = true;
            Some(Limits::disabled())
        } else if self.paused && free >= self.resume_at {
            self.paused = false;
            Some(self.configured)
        } else {
            None
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(mb: usize) -> Limits {
        Limits {
            bytes: mb << 20,
            entries: 512,
            flights: 64,
        }
    }

    #[test]
    fn repeated_hits_only_query_system_memory_at_the_poll_interval() {
        let configured = limits(16);
        let mut poll = Poll::new(configured, Duration::from_secs(1));
        let calls = std::cell::Cell::new(0);
        let sample = || {
            calls.set(calls.get() + 1);
            Some((8 << 30, 8 << 30))
        };
        assert_eq!(poll.sample(Duration::ZERO, sample), None);
        for millis in 1..1000 {
            assert_eq!(
                poll.sample(Duration::from_millis(millis), || panic!("early OS query")),
                None
            );
        }
        assert_eq!(calls.get(), 1);
        assert_eq!(poll.sample(Duration::from_secs(1), sample), None);
        assert_eq!(calls.get(), 2);
        assert!(!poll.paused());
    }

    #[test]
    fn unknown_samples_are_rate_limited_as_well_as_successful_samples() {
        let mut poll = Poll::new(limits(16), Duration::from_secs(1));
        assert_eq!(poll.sample(Duration::ZERO, || None), None);
        for millis in 1..1000 {
            assert_eq!(
                poll.sample(Duration::from_millis(millis), || panic!(
                    "unknown result was retried too soon"
                )),
                None
            );
        }
        assert_eq!(
            poll.sample(Duration::from_secs(1), || Some((0, 0))),
            Some(Limits::disabled())
        );
        assert!(poll.paused());
    }

    #[test]
    fn polling_recovers_only_after_both_the_time_and_memory_bands_clear() {
        let configured = limits(16);
        let mut poll = Poll::new(configured, Duration::from_secs(1));
        assert_eq!(
            poll.sample(Duration::ZERO, || Some((0, 0))),
            Some(Limits::disabled())
        );
        assert_eq!(
            poll.sample(Duration::from_millis(999), || panic!(
                "early recovery query"
            )),
            None
        );
        assert_eq!(
            poll.sample(Duration::from_secs(1), || Some((300 * MIB, 8 << 30))),
            None
        );
        assert!(poll.paused());
        assert_eq!(
            poll.sample(Duration::from_secs(2), || Some((512 * MIB, 8 << 30))),
            Some(configured)
        );
        assert!(!poll.paused());
    }

    #[test]
    fn a_reset_clock_allows_an_immediate_sample() {
        let mut poll = Poll::new(limits(16), Duration::from_secs(1));
        poll.sample(Duration::from_secs(100), || Some((8 << 30, 8 << 30)));
        assert_eq!(
            poll.sample(Duration::ZERO, || Some((0, 0))),
            Some(Limits::disabled())
        );
        assert!(poll.paused());
    }

    #[test]
    fn disabled_retention_does_not_issue_an_os_memory_query() {
        let mut poll = Poll::new(Limits::disabled(), Duration::from_secs(1));
        assert_eq!(
            poll.sample(Duration::ZERO, || panic!("disabled cache queried RAM")),
            None
        );
        assert_eq!(
            poll.sample(Duration::MAX, || panic!("disabled cache queried RAM")),
            None
        );
    }

    #[test]
    fn zero_interval_samples_every_call_without_changing_hysteresis() {
        let configured = limits(16);
        let mut poll = Poll::new(configured, Duration::ZERO);
        assert_eq!(
            poll.sample(Duration::ZERO, || Some((0, 0))),
            Some(Limits::disabled())
        );
        assert_eq!(
            poll.sample(Duration::ZERO, || Some((300 * MIB, 8 << 30))),
            None
        );
        assert_eq!(
            poll.sample(Duration::ZERO, || Some((8 << 30, 8 << 30))),
            Some(configured)
        );
    }

    #[test]
    fn low_physical_or_commit_headroom_pauses_once() {
        for sample in [(255 * MIB, 8 << 30), (8 << 30, 255 * MIB), (0, 0)] {
            let mut budget = Budget::new(limits(16));
            assert_eq!(budget.update(Some(sample)), Some(Limits::disabled()));
            assert!(budget.paused());
            assert_eq!(budget.update(Some(sample)), None);
        }
    }

    #[test]
    fn the_resume_band_prevents_repeated_evict_reload_cycles() {
        let configured = limits(16);
        let mut budget = Budget::new(configured);
        budget.update(Some((0, 0)));
        for free in [256 * MIB, 300 * MIB, 511 * MIB, 512 * MIB - 1] {
            for _ in 0..100 {
                assert_eq!(budget.update(Some((free, 8 << 30))), None);
                assert_eq!(budget.update(Some((8 << 30, free))), None);
                assert!(budget.paused());
            }
        }
        assert_eq!(
            budget.update(Some((512 * MIB, 512 * MIB))),
            Some(configured)
        );
        assert!(!budget.paused());
        assert_eq!(budget.update(Some((512 * MIB, 512 * MIB))), None);
    }

    #[test]
    fn an_active_cache_does_not_pause_at_the_exact_floor() {
        let mut budget = Budget::new(limits(16));
        assert_eq!(budget.update(Some((256 * MIB, 256 * MIB))), None);
        assert!(!budget.paused());
        assert_eq!(
            budget.update(Some((256 * MIB - 1, 256 * MIB))),
            Some(Limits::disabled())
        );
    }

    #[test]
    fn larger_requested_caches_leave_proportionally_more_headroom() {
        let configured = limits(256);
        let mut budget = Budget::new(configured);
        assert_eq!(budget.pause_below, 1024 * MIB);
        assert_eq!(budget.resume_at, 1280 * MIB);
        assert_eq!(
            budget.update(Some((1024 * MIB - 1, 8 << 30))),
            Some(Limits::disabled())
        );
        assert_eq!(budget.update(Some((1279 * MIB, 8 << 30))), None);
        assert_eq!(budget.update(Some((1280 * MIB, 8 << 30))), Some(configured));
    }

    #[test]
    fn missing_figures_preserve_both_active_and_paused_states() {
        let mut budget = Budget::new(limits(16));
        assert_eq!(budget.update(None), None);
        assert!(!budget.paused());
        budget.update(Some((0, 0)));
        assert_eq!(budget.update(None), None);
        assert!(budget.paused());
    }

    #[test]
    fn explicitly_disabled_retention_cannot_be_reenabled_by_headroom() {
        for configured in [
            Limits::disabled(),
            limits(0),
            Limits {
                flights: 0,
                ..limits(16)
            },
        ] {
            let mut budget = Budget::new(configured);
            assert_eq!(budget.update(Some((0, 0))), None);
            assert_eq!(budget.update(Some((u64::MAX, u64::MAX))), None);
            assert!(!budget.paused());
        }
    }

    #[test]
    fn budget_transition_evicts_results_and_recovers_through_the_real_memo() {
        let configured = limits(1);
        let memo = super::super::Memo::new(configured);
        let mut budget = Budget::new(configured);
        memo.get_or_load(1, || Ok((7, 100))).unwrap();
        let disabled = budget.update(Some((0, 0))).unwrap();
        memo.set_limits(disabled);
        assert_eq!(memo.stats().entries, 0);
        assert_eq!(memo.stats().bytes, 0);
        memo.get_or_load(1, || Ok((8, 100))).unwrap();
        assert_eq!(memo.stats().entries, 0);
        let restored = budget.update(Some((8 << 30, 8 << 30))).unwrap();
        memo.set_limits(restored);
        memo.get_or_load(1, || Ok((9, 100))).unwrap();
        assert_eq!(*memo.get_or_load(1, || panic!()).unwrap(), 9);
    }

    #[test]
    fn extreme_limits_do_not_wrap_threshold_arithmetic() {
        let mut budget = Budget::new(Limits {
            bytes: usize::MAX,
            entries: 1,
            flights: 1,
        });
        assert_eq!(budget.pause_below, u64::MAX);
        assert_eq!(budget.resume_at, u64::MAX);
        assert_eq!(budget.update(Some((0, 0))), Some(Limits::disabled()));
        assert!(budget.paused());
    }
}
