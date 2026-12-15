use super::*;
use crate::{AnalysisConfig, Analyzer, CaptureHeader, ComparisonConfig, Footer};

fn fixture() -> Analysis {
    let mut analyzer = Analyzer::new(
        CaptureHeader::new("fixture").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap();
    let mut elapsed = 0;
    for (sequence, interval) in [10_000, 60_000, 70_000, 10_000].into_iter().enumerate() {
        elapsed += interval;
        analyzer
            .frame(crate::Frame {
                sequence: sequence as u64,
                elapsed_us: elapsed,
                interval_us: interval,
                copied_bytes: u64::MAX,
                ..crate::Frame::default()
            })
            .unwrap();
    }
    analyzer
        .finish(Some(Footer {
            submitted: 4,
            written: 4,
            dropped: 0,
        }))
        .unwrap()
}

#[test]
fn analysis_json_is_valid_and_preserves_wide_counters_as_decimal_strings() {
    let result = fixture();
    let mut bytes = Vec::new();
    analysis_json(&mut bytes, &result).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["schema"], "kovak-benchmark-1");
    assert_eq!(json["frames_selected"], 4);
    assert_eq!(json["intervals"]["total_us"], "150000");
    assert_eq!(
        json["work_counters"]["copied_bytes"]["sum"],
        (u128::from(u64::MAX) * 4).to_string()
    );
    assert_eq!(json["hitches"].as_array().unwrap().len(), 1);
    assert_eq!(json["counter_timings_overlap"], true);
}

#[test]
fn json_strings_are_escaped_even_when_a_report_object_was_modified() {
    let mut result = fixture();
    result.header.build = "quote\" backslash\\ newline\n\u{1}é".into();
    let mut bytes = Vec::new();
    analysis_json(&mut bytes, &result).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["build"], result.header.build);
}

#[test]
fn empty_report_is_valid_json_without_nan_or_infinity() {
    let result = Analyzer::new(
        CaptureHeader::new("empty").unwrap(),
        AnalysisConfig::default(),
    )
    .unwrap()
    .finish(None)
    .unwrap();
    let mut bytes = Vec::new();
    analysis_json(&mut bytes, &result).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(json["intervals"].is_null());
    assert!(json["footer"].is_null());
    assert_eq!(json["complete"], false);
    let mut text = Vec::new();
    summary_text(&mut text, &result).unwrap();
    assert!(
        String::from_utf8(text)
            .unwrap()
            .contains("No frames matched")
    );
}

#[test]
fn comparison_reports_include_inconclusive_reasons_and_metric_direction() {
    let analysis = fixture();
    let comparison =
        Comparison::between(&analysis, &analysis, ComparisonConfig::default()).unwrap();
    let mut bytes = Vec::new();
    comparison_json(&mut bytes, &comparison).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["verdict"], "inconclusive");
    assert!(!json["issues"].as_array().unwrap().is_empty());
    assert_eq!(json["metrics"][0]["improvement_percent"], 0.0);
    assert_eq!(json["policy"]["allow_incomplete"], false);
    assert_eq!(json["candidate_quality"]["selected_frames"], 4);
    let mut text = Vec::new();
    comparison_text(&mut text, &comparison).unwrap();
    assert!(String::from_utf8(text).unwrap().contains("Inconclusive:"));
}

#[test]
fn csv_reports_have_stable_numeric_columns() {
    let result = fixture();
    let mut timeline = Vec::new();
    timeline_csv(&mut timeline, &result).unwrap();
    let text = String::from_utf8(timeline).unwrap();
    let mut lines = text.lines();
    assert!(lines.next().unwrap().starts_with("bucket,start_us,frames,"));
    for row in lines {
        assert_eq!(row.split(',').count(), 15);
    }
    let mut hitches = Vec::new();
    hitches_csv(&mut hitches, &result).unwrap();
    let text = String::from_utf8(hitches).unwrap();
    assert_eq!(text.lines().count(), 2);
    assert_eq!(text.lines().nth(1).unwrap().split(',').count(), 12);
}

#[test]
fn reports_do_not_add_paths_hostnames_or_account_fields() {
    let mut bytes = Vec::new();
    analysis_json(&mut bytes, &fixture()).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    for forbidden in [
        "hostname",
        "username",
        "computer_name",
        "file_path",
        "email",
        "C:\\Users",
        "USERPROFILE",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn incomplete_text_reports_do_not_invent_a_zero_drop_count() {
    let mut result = fixture();
    result.footer = None;
    let mut bytes = Vec::new();
    summary_text(&mut bytes, &result).unwrap();
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .contains("writer drops: unknown (no footer)")
    );
}
