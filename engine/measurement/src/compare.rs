//! Explicit comparison policy. A single capture is not a statistical claim
//! about all gameplay; insufficient or lossy captures are not given a pass.
use crate::{Analysis, Error};

#[derive(Clone, Copy, Debug)]
pub struct ComparisonConfig {
    pub tolerance_percent: f64,
    pub minimum_frames: usize,
    pub minimum_duration_us: u64,
    pub allow_incomplete: bool,
    pub allow_dropped: bool,
}
impl Default for ComparisonConfig {
    fn default() -> Self {
        Self {
            tolerance_percent: 5.0,
            minimum_frames: 300,
            minimum_duration_us: 5_000_000,
            allow_incomplete: false,
            allow_dropped: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Improved,
    Regressed,
    WithinTolerance,
    Inconclusive,
}
impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Self::Improved => "improved",
            Self::Regressed => "regressed",
            Self::WithinTolerance => "within_tolerance",
            Self::Inconclusive => "inconclusive",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetricChange {
    pub metric: &'static str,
    pub baseline: f64,
    pub candidate: f64,
    /// Positive means better, regardless of the metric's direction.
    pub improvement_percent: f64,
    pub verdict: Verdict,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    pub baseline_build: String,
    pub candidate_build: String,
    pub tolerance_percent: f64,
    pub minimum_frames: usize,
    pub minimum_duration_us: u64,
    pub allow_incomplete: bool,
    pub allow_dropped: bool,
    pub baseline_quality: Quality,
    pub candidate_quality: Quality,
    pub verdict: Verdict,
    pub issues: Vec<&'static str>,
    pub metrics: Vec<MetricChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    pub complete: bool,
    pub selected_frames: usize,
    pub sequence_gaps: u64,
    pub writer_dropped: Option<u64>,
}
impl Quality {
    fn of(analysis: &Analysis) -> Self {
        Self {
            complete: analysis.complete(),
            selected_frames: analysis.count(),
            sequence_gaps: analysis.sequence_gaps,
            writer_dropped: analysis.footer.map(|f| f.dropped),
        }
    }
}

fn change(
    name: &'static str,
    before: f64,
    after: f64,
    higher_is_better: bool,
    tolerance: f64,
) -> MetricChange {
    let improvement = (after - before) / before * 100.0 * if higher_is_better { 1.0 } else { -1.0 };
    let verdict = if improvement < -tolerance {
        Verdict::Regressed
    } else if improvement > tolerance {
        Verdict::Improved
    } else {
        Verdict::WithinTolerance
    };
    MetricChange {
        metric: name,
        baseline: before,
        candidate: after,
        improvement_percent: improvement,
        verdict,
    }
}

impl Comparison {
    pub fn between(
        baseline: &Analysis,
        candidate: &Analysis,
        config: ComparisonConfig,
    ) -> Result<Self, Error> {
        if !config.tolerance_percent.is_finite()
            || !(0.0..=100.0).contains(&config.tolerance_percent)
            || config.minimum_frames == 0
        {
            return Err(Error::Invalid("invalid benchmark comparison thresholds"));
        }
        let mut result = Self {
            baseline_build: baseline.header.build.clone(),
            candidate_build: candidate.header.build.clone(),
            tolerance_percent: config.tolerance_percent,
            minimum_frames: config.minimum_frames,
            minimum_duration_us: config.minimum_duration_us,
            allow_incomplete: config.allow_incomplete,
            allow_dropped: config.allow_dropped,
            baseline_quality: Quality::of(baseline),
            candidate_quality: Quality::of(candidate),
            verdict: Verdict::Inconclusive,
            issues: Vec::new(),
            metrics: Vec::new(),
        };
        let comparable_filters = baseline.config.skip_us == candidate.config.skip_us
            && baseline.config.duration_us == candidate.config.duration_us
            && baseline.config.include_startup == candidate.config.include_startup
            && baseline.config.target_fps == candidate.config.target_fps
            && baseline.config.hitch_us == candidate.config.hitch_us;
        if !comparable_filters {
            result.issues.push("analysis filters differ");
        }
        for (analysis, prefix) in [(baseline, false), (candidate, true)] {
            if analysis.count() < config.minimum_frames {
                result.issues.push(if prefix {
                    "candidate has too few frames"
                } else {
                    "baseline has too few frames"
                });
            }
            if analysis
                .statistics
                .as_ref()
                .is_none_or(|s| s.total_us < u128::from(config.minimum_duration_us))
            {
                result.issues.push(if prefix {
                    "candidate measured duration is too short"
                } else {
                    "baseline measured duration is too short"
                });
            }
            if !config.allow_incomplete && !analysis.complete() {
                result.issues.push(if prefix {
                    "candidate is incomplete"
                } else {
                    "baseline is incomplete"
                });
            }
            let lost =
                analysis.footer.is_some_and(|f| f.dropped != 0) || analysis.sequence_gaps != 0;
            if !config.allow_dropped && lost {
                result.issues.push(if prefix {
                    "candidate contains dropped samples"
                } else {
                    "baseline contains dropped samples"
                });
            }
        }
        if let (Some(before), Some(after)) = (&baseline.statistics, &candidate.statistics) {
            result.metrics = vec![
                change(
                    "average_fps",
                    before.average_fps,
                    after.average_fps,
                    true,
                    config.tolerance_percent,
                ),
                change(
                    "low_1_percent_fps",
                    before.low_1_percent_fps,
                    after.low_1_percent_fps,
                    true,
                    config.tolerance_percent,
                ),
                change(
                    "p95_interval_us",
                    before.p95_us as f64,
                    after.p95_us as f64,
                    false,
                    config.tolerance_percent,
                ),
                change(
                    "p99_interval_us",
                    before.p99_us as f64,
                    after.p99_us as f64,
                    false,
                    config.tolerance_percent,
                ),
            ];
            if result.issues.is_empty() {
                result.verdict = if result
                    .metrics
                    .iter()
                    .any(|m| m.verdict == Verdict::Regressed)
                {
                    Verdict::Regressed
                } else if result
                    .metrics
                    .iter()
                    .any(|m| m.verdict == Verdict::Improved)
                {
                    Verdict::Improved
                } else {
                    Verdict::WithinTolerance
                };
            }
        }
        Ok(result)
    }

    /// Suitable for an explicitly requested CI regression gate: an inconclusive
    /// comparison does not silently count as success.
    pub fn passes_gate(&self) -> bool {
        matches!(self.verdict, Verdict::Improved | Verdict::WithinTolerance)
    }
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
