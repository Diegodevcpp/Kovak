//! Portable capture analysis. Reports include public build IDs and counters,
//! not input filenames or automatically collected machine information.
use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use kovak_metrics::{Analysis, AnalysisConfig, Comparison, ComparisonConfig};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Args)]
pub(crate) struct Selection {
    /// Ignore intervals that begin before this point in the capture.
    #[arg(long, default_value_t = 0.0)]
    skip_seconds: f64,
    /// Select only complete intervals in this many seconds after the skip.
    #[arg(long)]
    duration_seconds: Option<f64>,
    /// Include intervals flagged as pipeline startup.
    #[arg(long)]
    include_startup: bool,
    /// Frame budget used by the over-budget counters.
    #[arg(long, default_value_t = 60.0)]
    target_fps: f64,
    /// Consecutive intervals at least this long form a hitch episode.
    #[arg(long, default_value_t = 50.0)]
    hitch_ms: f64,
    /// Width of timeline buckets.
    #[arg(long, default_value_t = 1.0)]
    bucket_seconds: f64,
    /// Bound exact percentile storage; exceeding the limit is an error.
    #[arg(long, default_value_t = 2_000_000)]
    max_frames: usize,
}

impl Selection {
    fn config(&self) -> Result<AnalysisConfig> {
        Ok(AnalysisConfig {
            skip_us: micros(self.skip_seconds, true)?,
            duration_us: self
                .duration_seconds
                .map(|v| micros(v, false))
                .transpose()?,
            include_startup: self.include_startup,
            target_fps: self.target_fps,
            hitch_us: micros(self.hitch_ms / 1000.0, false)?,
            bucket_us: micros(self.bucket_seconds, false)?,
            max_samples: self.max_frames,
            ..AnalysisConfig::default()
        }
        .validate()?)
    }
}

fn micros(seconds: f64, zero_allowed: bool) -> Result<u64> {
    if !seconds.is_finite()
        || seconds < 0.0
        || seconds > 86_400.0
        || (!zero_allowed && seconds < 0.000001)
    {
        bail!(
            "durations must be finite, at most 86400 seconds, and positive unless used for --skip-seconds"
        );
    }
    Ok((seconds * 1_000_000.0).round() as u64)
}

#[derive(Debug, Subcommand)]
pub(crate) enum BenchmarkCommand {
    /// Analyze frame intervals and export an optional timeline or hitch report.
    Summarize {
        capture: PathBuf,
        #[command(flatten)]
        selection: Selection,
        #[arg(long)]
        json: bool,
        /// Create a new report file instead of writing to stdout.
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        timeline: Option<PathBuf>,
        #[arg(long)]
        hitches: Option<PathBuf>,
        /// Reject a capture that lacks an orderly completion footer.
        #[arg(long)]
        require_complete: bool,
    },
    /// Compare two captures with the same filters and an explicit tolerance.
    Compare {
        baseline: PathBuf,
        candidate: PathBuf,
        #[command(flatten)]
        selection: Selection,
        #[arg(long, default_value_t = 5.0)]
        tolerance_percent: f64,
        #[arg(long, default_value_t = 300)]
        minimum_frames: usize,
        #[arg(long, default_value_t = 5.0)]
        minimum_seconds: f64,
        #[arg(long)]
        allow_incomplete: bool,
        #[arg(long)]
        allow_dropped: bool,
        /// Exit unsuccessfully for a regression or an inconclusive comparison.
        #[arg(long)]
        fail_on_regression: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Check the complete protocol without retaining interval samples.
    Validate {
        capture: PathBuf,
        #[arg(long)]
        require_complete: bool,
    },
}

fn load(path: &Path, config: AnalysisConfig) -> Result<Analysis> {
    let file = File::open(path).context("opening benchmark capture")?;
    kovak_metrics::analysis::read(BufReader::new(file), config)
        .context("analyzing benchmark capture")
}

fn output(path: Option<&Path>) -> Result<Box<dyn Write>> {
    match path {
        Some(path) => {
            kovak_core::ensure_outside_repo(path)?;
            Ok(Box::new(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .context("creating a new report; existing files are never overwritten")?,
            ))
        }
        None => Ok(Box::new(std::io::stdout())),
    }
}

pub(crate) fn run(command: BenchmarkCommand) -> Result<()> {
    use kovak_metrics::report;
    match command {
        BenchmarkCommand::Summarize {
            capture,
            selection,
            json,
            output: target,
            timeline,
            hitches,
            require_complete,
        } => {
            let analysis = load(&capture, selection.config()?)?;
            if require_complete && !analysis.complete() {
                bail!("capture is incomplete");
            }
            if let Some(path) = timeline {
                report::timeline_csv(output(Some(&path))?, &analysis)?;
            }
            if let Some(path) = hitches {
                report::hitches_csv(output(Some(&path))?, &analysis)?;
            }
            let mut writer = output(target.as_deref())?;
            if json {
                report::analysis_json(&mut writer, &analysis)?;
            } else {
                report::summary_text(&mut writer, &analysis)?;
            }
            writer.flush()?;
        }
        BenchmarkCommand::Compare {
            baseline,
            candidate,
            selection,
            tolerance_percent,
            minimum_frames,
            minimum_seconds,
            allow_incomplete,
            allow_dropped,
            fail_on_regression,
            json,
            output: target,
        } => {
            let config = selection.config()?;
            let baseline = load(&baseline, config)?;
            let candidate = load(&candidate, config)?;
            let comparison = Comparison::between(
                &baseline,
                &candidate,
                ComparisonConfig {
                    tolerance_percent,
                    minimum_frames,
                    minimum_duration_us: micros(minimum_seconds, true)?,
                    allow_incomplete,
                    allow_dropped,
                },
            )?;
            let mut writer = output(target.as_deref())?;
            if json {
                report::comparison_json(&mut writer, &comparison)?;
            } else {
                report::comparison_text(&mut writer, &comparison)?;
            }
            writer.flush()?;
            if fail_on_regression && !comparison.passes_gate() {
                bail!("benchmark regression gate did not pass");
            }
        }
        BenchmarkCommand::Validate {
            capture,
            require_complete,
        } => {
            let mut reader = kovak_metrics::CaptureReader::new(BufReader::new(
                File::open(capture).context("opening benchmark capture")?,
            ))?;
            while reader.next_frame()?.is_some() {}
            if require_complete && !reader.complete() {
                bail!("capture is incomplete");
            }
            println!(
                "Valid capture: {} frames, {}",
                reader.frames_read(),
                if reader.complete() {
                    "complete"
                } else {
                    "incomplete"
                }
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durations_reject_nonfinite_negative_and_overflowing_values() {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 86400.1] {
            assert!(micros(invalid, true).is_err());
        }
        assert_eq!(micros(1.25, false).unwrap(), 1_250_000);
        assert_eq!(micros(0.0, true).unwrap(), 0);
        assert!(micros(0.0, false).is_err());
        assert!(micros(0.0000001, false).is_err());
    }
}
