//! Exercise the real CLI without a game, GPU device, or local settings files.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        // Windows' wall clock can return the same timestamp to parallel
        // tests. Add an atomic sequence and never reuse an existing path.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        for _ in 0..128 {
            let dir = std::env::temp_dir().join(format!(
                "kovak-benchmark-cli-{}-{stamp}-{}",
                std::process::id(), NEXT.fetch_add(1, Relaxed)
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("creating CLI fixture: {error}"),
            }
        }
        panic!("cannot reserve a fresh CLI fixture directory");
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn capture(&self, name: &str, interval: u64, count: u64, complete: bool) -> PathBuf {
        let path = self.file(name);
        let mut text = String::from(
            "# kovak-frame-capture,1\n# build,cli-fixture\nsequence,elapsed_us,interval_us,present_us,prepare_us,gpu_wait_us,pipeline_wait_us,copied_bytes,copyback_bytes,draws,pipelines,flags\n",
        );
        for n in 0..count {
            text.push_str(&format!(
                "{n},{},{interval},0,0,0,0,1000,2000,10,0,0\n",
                (n + 1) * interval
            ));
        }
        if complete {
            text.push_str(&format!("# end,{count},{count},0\n"));
        }
        std::fs::write(&path, text).unwrap();
        path
    }
    fn run(&self, arguments: &[&std::ffi::OsStr]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kovak"));
        child.current_dir(&self.0).args(arguments);
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy();
            if name.starts_with("KOVAK_") || name.starts_with("LARP_") {
                child.env_remove(key);
            }
        }
        child.output().unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(value: &str) -> &std::ffi::OsStr {
    std::ffi::OsStr::new(value)
}
fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn summary_exports_machine_readable_statistics_from_the_actual_binary() {
    let scratch = Scratch::new();
    let capture = scratch.capture("source.csv", 20_000, 1000, true);
    let output = scratch.run(&[
        text("benchmark"),
        text("summarize"),
        capture.as_os_str(),
        text("--json"),
    ]);
    assert_success(&output);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["schema"], "kovak-benchmark-1");
    assert_eq!(json["intervals"]["average_fps"], 50.0);
    assert_eq!(json["frames_selected"], 1000);
    assert_eq!(json["complete"], true);
    let source_path = capture.to_string_lossy();
    assert!(
        !String::from_utf8(output.stdout)
            .unwrap()
            .contains(source_path.as_ref())
    );
}

#[test]
fn filters_timeline_and_hitch_exports_work_together() {
    let scratch = Scratch::new();
    let capture = scratch.capture("source.csv", 60_000, 1000, true);
    let timeline = scratch.file("timeline.csv");
    let hitches = scratch.file("hitches.csv");
    let report = scratch.file("report.json");
    let output = scratch.run(&[
        text("benchmark"),
        text("summarize"),
        capture.as_os_str(),
        text("--skip-seconds"),
        text("1.2"),
        text("--duration-seconds"),
        text("1.2"),
        text("--json"),
        text("--output"),
        report.as_os_str(),
        text("--timeline"),
        timeline.as_os_str(),
        text("--hitches"),
        hitches.as_os_str(),
    ]);
    assert_success(&output);
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    assert_eq!(json["frames_selected"], 20);
    assert_eq!(json["hitch_episodes"], 1);
    assert!(
        std::fs::read_to_string(timeline)
            .unwrap()
            .starts_with("bucket,start_us,frames,")
    );
    assert_eq!(std::fs::read_to_string(hitches).unwrap().lines().count(), 2);
}

#[test]
fn comparison_regression_gate_returns_failure_for_slow_or_incomplete_runs() {
    let scratch = Scratch::new();
    let baseline = scratch.capture("baseline.csv", 20_000, 1000, true);
    let faster = scratch.capture("fast.csv", 10_000, 1000, true);
    let slower = scratch.capture("slow.csv", 30_000, 1000, true);
    let partial = scratch.capture("partial.csv", 10_000, 1000, false);
    for (candidate, expected) in [
        (&faster, "improved"),
        (&slower, "regressed"),
        (&partial, "inconclusive"),
    ] {
        let output = scratch.run(&[
            text("benchmark"),
            text("compare"),
            baseline.as_os_str(),
            candidate.as_os_str(),
            text("--json"),
            text("--fail-on-regression"),
        ]);
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(json["verdict"], expected);
        assert_eq!(output.status.success(), expected == "improved");
    }
}

#[test]
fn report_files_and_input_captures_are_never_overwritten() {
    let scratch = Scratch::new();
    let capture = scratch.capture("source.csv", 20_000, 1, true);
    let original = std::fs::read(&capture).unwrap();
    let output = scratch.run(&[
        text("benchmark"),
        text("summarize"),
        capture.as_os_str(),
        text("--json"),
        text("--output"),
        capture.as_os_str(),
    ]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read(&capture).unwrap(), original);
}

#[test]
fn validation_checks_the_entire_file_and_completeness() {
    let scratch = Scratch::new();
    let valid = scratch.capture("valid.csv", 20_000, 2, true);
    let partial = scratch.capture("partial.csv", 20_000, 2, false);
    assert_success(&scratch.run(&[
        text("benchmark"),
        text("validate"),
        valid.as_os_str(),
        text("--require-complete"),
    ]));
    assert_success(&scratch.run(&[text("benchmark"), text("validate"), partial.as_os_str()]));
    assert!(
        !scratch
            .run(&[
                text("benchmark"),
                text("validate"),
                partial.as_os_str(),
                text("--require-complete")
            ])
            .status
            .success()
    );
    let mut bad = std::fs::read(&valid).unwrap();
    bad.extend_from_slice(b"extra\n");
    std::fs::write(&valid, bad).unwrap();
    assert!(
        !scratch
            .run(&[text("benchmark"), text("validate"), valid.as_os_str()])
            .status
            .success()
    );
}

#[test]
fn invalid_analysis_options_and_empty_windows_fail_or_report_empty_explicitly() {
    let scratch = Scratch::new();
    let capture = scratch.capture("source.csv", 20_000, 10, true);
    for (option, value) in [
        ("--target-fps", "NaN"),
        ("--bucket-seconds", "0"),
        ("--max-frames", "0"),
        ("--duration-seconds", "inf"),
    ] {
        assert!(
            !scratch
                .run(&[
                    text("benchmark"),
                    text("summarize"),
                    capture.as_os_str(),
                    text(option),
                    text(value)
                ])
                .status
                .success()
        );
    }
    let output = scratch.run(&[
        text("benchmark"),
        text("summarize"),
        capture.as_os_str(),
        text("--skip-seconds"),
        text("10"),
        text("--json"),
    ]);
    assert_success(&output);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["frames_selected"], 0);
    assert!(json["intervals"].is_null());
}

#[test]
fn capture_options_require_execution_before_any_game_or_capture_file_is_opened() {
    let scratch = Scratch::new();
    let capture = scratch.file("should-not-exist.csv");
    let output = scratch.run(&[
        text("run"),
        Path::new("missing.exe").as_os_str(),
        text("--frame-capture"),
        capture.as_os_str(),
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("requires --execute"));
    assert!(!capture.exists());
}
