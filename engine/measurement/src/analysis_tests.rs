use super::*;

pub(crate) fn analyze(intervals: &[u64], config: AnalysisConfig) -> Analysis {
    let mut analyzer = Analyzer::new(CaptureHeader::new("fixture").unwrap(), config).unwrap();
    let mut elapsed = 0;
    for (index, &interval) in intervals.iter().enumerate() {
        elapsed += interval;
        analyzer
            .frame(Frame {
                sequence: index as u64,
                elapsed_us: elapsed,
                interval_us: interval,
                ..Frame::default()
            })
            .unwrap();
    }
    analyzer
        .finish(Some(Footer {
            submitted: intervals.len() as u64,
            written: intervals.len() as u64,
            dropped: 0,
        }))
        .unwrap()
}

#[test]
fn selection_keeps_only_whole_intervals_inside_the_window() {
    let result = analyze(
        &[10_000, 10_000, 10_000, 10_000, 10_000],
        AnalysisConfig {
            skip_us: 15_000,
            duration_us: Some(25_000),
            ..AnalysisConfig::default()
        },
    );
    assert_eq!(result.count(), 2);
    assert_eq!(result.excluded_frames, 3);
    assert_eq!(result.first_us, Some(20_000));
    assert_eq!(result.last_us, Some(40_000));
    assert_eq!(result.span_us(), 20_000);
    assert_eq!(result.coverage(), Some(1.0));
}

#[test]
fn startup_is_excluded_unless_requested() {
    for include_startup in [false, true] {
        let mut analyzer = Analyzer::new(
            CaptureHeader::new("fixture").unwrap(),
            AnalysisConfig {
                include_startup,
                ..AnalysisConfig::default()
            },
        )
        .unwrap();
        analyzer
            .frame(Frame {
                flags: crate::STARTUP,
                ..crate::frame(0, 10)
            })
            .unwrap();
        analyzer.frame(crate::frame(1, 10)).unwrap();
        let result = analyzer.finish(None).unwrap();
        assert_eq!(result.count(), if include_startup { 2 } else { 1 });
        assert_eq!(result.complete(), false);
    }
}

#[test]
fn hitch_episodes_end_on_a_short_frame_and_at_eof() {
    let result = analyze(
        &[10_000, 50_000, 60_000, 10_000, 70_000],
        AnalysisConfig::default(),
    );
    assert_eq!(result.hitch_frames, 3);
    assert_eq!(result.hitch_episodes, 2);
    assert_eq!(result.hitches[0].first_sequence, 1);
    assert_eq!(result.hitches[0].last_sequence, 2);
    assert_eq!(result.hitches[0].duration_us, 110_000);
    assert_eq!(result.hitches[0].start_us, 10_000);
    assert_eq!(result.hitches[0].end_us, 120_000);
    assert_eq!(result.hitches[1].maximum_us, 70_000);
}

#[test]
fn missing_samples_break_hitch_episodes_and_are_not_invented_as_intervals() {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    analyzer.frame(crate::frame(2, 60_000)).unwrap();
    analyzer.frame(crate::frame(5, 60_000)).unwrap();
    let result = analyzer
        .finish(Some(Footer {
            submitted: 6,
            written: 2,
            dropped: 4,
        }))
        .unwrap();
    assert_eq!(result.count(), 2);
    assert_eq!(result.sequence_gaps, 4);
    assert_eq!(result.selected_gaps, 2);
    assert_eq!(result.hitch_episodes, 2);
    assert_eq!(result.statistics.as_ref().unwrap().total_us, 120_000);
    assert_eq!(result.span_us(), 240_000);
}

#[test]
fn timeline_assigns_exact_boundary_to_the_preceding_bucket() {
    let result = analyze(&[500_000, 500_000, 500_000], AnalysisConfig::default());
    assert_eq!(result.timeline.len(), 2);
    assert_eq!(result.timeline[0].start_us, 0);
    assert_eq!(result.timeline[0].frames, 2);
    assert_eq!(result.timeline[1].start_us, 1_000_000);
    assert_eq!(result.timeline[1].frames, 1);
    assert_eq!(result.timeline[0].average_fps(), 2.0);
}

#[test]
fn absent_timeline_buckets_are_not_allocated_or_filled_with_fake_samples() {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    analyzer.frame(crate::frame(0, 10_000)).unwrap();
    analyzer
        .frame(Frame {
            sequence: 1,
            elapsed_us: 30_000_000_000,
            interval_us: 10_000,
            ..Frame::default()
        })
        .unwrap();
    let result = analyzer.finish(None).unwrap();
    assert_eq!(result.timeline.len(), 2);
    assert_eq!(result.timeline[1].index, 29_999);
    assert!(result.coverage().unwrap() < 0.001);
}

#[test]
fn over_budget_counters_use_explicit_strict_thresholds() {
    let result = analyze(
        &[10_000, 20_000, 30_000, 30_001],
        AnalysisConfig {
            target_fps: 100.0,
            ..AnalysisConfig::default()
        },
    );
    assert_eq!(result.over_budget, [3, 2, 1]);
}

#[test]
fn overlapping_work_counters_remain_independent() {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    analyzer
        .frame(Frame {
            present_us: 50_000,
            prepare_us: 70_000,
            gpu_wait_us: 90_000,
            draws: 10,
            copied_bytes: 1000,
            ..crate::frame(0, 10_000)
        })
        .unwrap();
    let result = analyzer.finish(None).unwrap();
    assert_eq!(result.statistics.as_ref().unwrap().total_us, 10_000);
    assert_eq!(result.work.prepare.sum, 70_000);
    assert_eq!(result.work.gpu_wait.sum, 90_000);
    assert_eq!(result.timeline[0].work.draws.sum, 10);
}

#[test]
fn retention_limits_fail_explicitly_instead_of_silent_downsampling() {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig {
            max_samples: 1,
            ..AnalysisConfig::default()
        },
    )
    .unwrap();
    analyzer.frame(crate::frame(0, 10_000)).unwrap();
    assert!(analyzer.frame(crate::frame(1, 10_000)).is_err());
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig {
            max_buckets: 1,
            bucket_us: 10_000,
            ..AnalysisConfig::default()
        },
    )
    .unwrap();
    analyzer.frame(crate::frame(0, 10_000)).unwrap();
    assert!(analyzer.frame(crate::frame(1, 10_000)).is_err());
}

#[test]
fn omitted_hitches_are_counted_when_detail_retention_is_full() {
    let result = analyze(
        &[60_000, 10_000, 60_000, 10_000, 60_000],
        AnalysisConfig {
            max_hitches: 1,
            ..AnalysisConfig::default()
        },
    );
    assert_eq!(result.hitches.len(), 1);
    assert_eq!(result.hitch_episodes, 3);
    assert_eq!(result.omitted_hitches, 2);
}

#[test]
fn invalid_configuration_rejects_nonfinite_and_overflowing_values() {
    for target_fps in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1001.0] {
        assert!(
            AnalysisConfig {
                target_fps,
                ..AnalysisConfig::default()
            }
            .validate()
            .is_err()
        );
    }
    for config in [
        AnalysisConfig {
            skip_us: u64::MAX,
            duration_us: Some(1),
            ..AnalysisConfig::default()
        },
        AnalysisConfig {
            duration_us: Some(0),
            ..AnalysisConfig::default()
        },
        AnalysisConfig {
            bucket_us: 0,
            ..AnalysisConfig::default()
        },
        AnalysisConfig {
            hitch_us: 0,
            ..AnalysisConfig::default()
        },
        AnalysisConfig {
            max_buckets: 0,
            ..AnalysisConfig::default()
        },
    ] {
        assert!(config.validate().is_err());
    }
}

#[test]
fn analyzer_independently_rejects_bad_order_and_bad_footer() {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    analyzer.frame(crate::frame(0, 1000)).unwrap();
    assert!(analyzer.frame(crate::frame(0, 1000)).is_err());
    assert!(
        analyzer
            .finish(Some(Footer {
                submitted: 3,
                written: 3,
                dropped: 0
            }))
            .is_err()
    );
}

#[test]
fn streaming_and_direct_analysis_agree() {
    let header = CaptureHeader::new("fixture").unwrap();
    let mut writer = crate::CaptureWriter::new(Vec::new(), &header).unwrap();
    for n in 0..100 {
        writer.frame(crate::frame(n, 16_667)).unwrap();
    }
    let bytes = writer
        .finish(Footer {
            submitted: 100,
            written: 100,
            dropped: 0,
        })
        .unwrap();
    let result = super::read(std::io::Cursor::new(bytes), AnalysisConfig::default()).unwrap();
    let expected = analyze(&[16_667; 100], AnalysisConfig::default());
    assert_eq!(result, expected);
}
