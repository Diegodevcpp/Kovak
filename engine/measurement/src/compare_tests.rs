use super::*;
use crate::{AnalysisConfig, Analyzer, CaptureHeader, Footer};

fn capture(build: &str, duration: u64, complete: bool, dropped: bool) -> Analysis {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new(build).unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    for n in 0..1000 {
        let mut frame = crate::frame(n, duration);
        if dropped {
            frame.sequence += 1;
        }
        analyzer.frame(frame).unwrap();
    }
    analyzer
        .finish(complete.then_some(Footer {
            submitted: 1000 + u64::from(dropped),
            written: 1000,
            dropped: u64::from(dropped),
        }))
        .unwrap()
}

#[test]
fn improvements_and_regressions_use_metric_direction() {
    let baseline = capture("base", 20_000, true, false);
    let faster = capture("faster", 10_000, true, false);
    let slower = capture("slower", 30_000, true, false);
    let a = Comparison::between(&baseline, &faster, ComparisonConfig::default()).unwrap();
    assert_eq!(a.verdict, Verdict::Improved);
    assert!(a.passes_gate());
    assert_eq!(a.metrics[0].improvement_percent, 100.0);
    assert_eq!(a.metrics[2].improvement_percent, 50.0);
    let b = Comparison::between(&baseline, &slower, ComparisonConfig::default()).unwrap();
    assert_eq!(b.verdict, Verdict::Regressed);
    assert!(!b.passes_gate());
    assert!(
        b.metrics
            .iter()
            .all(|metric| metric.improvement_percent < 0.0)
    );
}

#[test]
fn equal_captures_are_within_tolerance() {
    let baseline = capture("base", 20_000, true, false);
    let result = Comparison::between(&baseline, &baseline, ComparisonConfig::default()).unwrap();
    assert_eq!(result.verdict, Verdict::WithinTolerance);
    assert!(
        result
            .metrics
            .iter()
            .all(|metric| metric.improvement_percent == 0.0)
    );
}

#[test]
fn incomplete_or_lossy_captures_cannot_pass_by_default() {
    let baseline = capture("base", 20_000, true, false);
    for candidate in [
        capture("incomplete", 10_000, false, false),
        capture("lossy", 10_000, true, true),
    ] {
        let result =
            Comparison::between(&baseline, &candidate, ComparisonConfig::default()).unwrap();
        assert_eq!(result.verdict, Verdict::Inconclusive);
        assert!(!result.passes_gate());
        assert!(!result.issues.is_empty());
    }
}

#[test]
fn explicit_quality_overrides_remain_visible_in_input_reports() {
    let baseline = capture("base", 20_000, true, false);
    let candidate = capture("candidate", 10_000, false, true);
    let result = Comparison::between(
        &baseline,
        &candidate,
        ComparisonConfig {
            allow_incomplete: true,
            allow_dropped: true,
            ..ComparisonConfig::default()
        },
    )
    .unwrap();
    assert_eq!(result.verdict, Verdict::Improved);
    assert!(!candidate.complete());
    assert_ne!(candidate.sequence_gaps, 0);
}

#[test]
fn insufficient_samples_durations_or_filter_mismatches_are_inconclusive() {
    let baseline = capture("base", 20_000, true, false);
    let mut candidate = capture("candidate", 10_000, true, false);
    for config in [
        ComparisonConfig {
            minimum_frames: 1001,
            ..ComparisonConfig::default()
        },
        ComparisonConfig {
            minimum_duration_us: 30_000_000,
            ..ComparisonConfig::default()
        },
    ] {
        assert_eq!(
            Comparison::between(&baseline, &candidate, config)
                .unwrap()
                .verdict,
            Verdict::Inconclusive
        );
    }
    candidate.config.skip_us = 1;
    assert_eq!(
        Comparison::between(&baseline, &candidate, ComparisonConfig::default())
            .unwrap()
            .verdict,
        Verdict::Inconclusive
    );
}

#[test]
fn a_tail_regression_is_not_hidden_by_an_average_improvement() {
    let baseline = capture("base", 20_000, true, false);
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("candidate").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    let mut elapsed = 0;
    for sequence in 0..1000 {
        let interval = if sequence % 50 == 0 { 100_000 } else { 10_000 };
        elapsed += interval;
        analyzer
            .frame(crate::Frame {
                sequence,
                elapsed_us: elapsed,
                interval_us: interval,
                ..crate::Frame::default()
            })
            .unwrap();
    }
    let candidate = analyzer
        .finish(Some(Footer {
            submitted: 1000,
            written: 1000,
            dropped: 0,
        }))
        .unwrap();
    let result = Comparison::between(&baseline, &candidate, ComparisonConfig::default()).unwrap();
    assert_eq!(result.metrics[0].verdict, Verdict::Improved);
    assert_eq!(result.verdict, Verdict::Regressed);
}

#[test]
fn invalid_comparison_thresholds_fail_before_evaluating_data() {
    let baseline = capture("base", 20_000, true, false);
    for tolerance_percent in [f64::NAN, f64::INFINITY, -1.0, 101.0] {
        assert!(
            Comparison::between(
                &baseline,
                &baseline,
                ComparisonConfig {
                    tolerance_percent,
                    ..ComparisonConfig::default()
                }
            )
            .is_err()
        );
    }
}
