//! Optional frame capture. Disabled runs perform no sampling allocation or I/O.
use kovak_metrics::{CaptureHeader, Frame, Recorder, RecorderConfig};
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

static ENABLED: AtomicBool = AtomicBool::new(false);
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

struct Session {
    recorder: Recorder,
    origin: Option<Instant>,
    duration_us: Option<u64>,
    last_elapsed: u64,
}

/// Kept by the application while title execution is active. Dropping it stops
/// submission, drains accepted samples, and writes the completion footer.
pub struct CaptureGuard {
    active: bool,
}

impl CaptureGuard {
    pub fn start_from_environment(
        path: Option<&Path>,
        seconds: Option<u64>,
        build: &str,
    ) -> Result<Self, String> {
        let path = path.map(Path::to_path_buf).or_else(|| {
            std::env::var_os("KOVAK_FRAME_CAPTURE")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        });
        let seconds = match seconds {
            Some(value) => Some(value),
            None => std::env::var("KOVAK_CAPTURE_SECONDS")
                .ok()
                .filter(|v| !v.is_empty())
                .map(|v| {
                    v.parse::<u64>()
                        .map_err(|_| "KOVAK_CAPTURE_SECONDS must be an integer".to_owned())
                })
                .transpose()?,
        };
        let Some(path) = path else {
            if seconds.is_some() {
                return Err(
                    "capture duration requires --frame-capture or KOVAK_FRAME_CAPTURE".into(),
                );
            }
            return Ok(Self { active: false });
        };
        let duration_us = seconds
            .map(|seconds| {
                if !(1..=86_400).contains(&seconds) {
                    return Err("capture seconds must be between 1 and 86400".to_owned());
                }
                Ok(seconds * 1_000_000)
            })
            .transpose()?;
        Self::start(&path, duration_us, build)
    }

    fn start(path: &Path, duration_us: Option<u64>, build: &str) -> Result<Self, String> {
        kovak_pipeline::ensure_capture_path(path)?;
        let header = CaptureHeader::new(build).map_err(|error| error.to_string())?;
        let mut current = SESSION.lock().unwrap_or_else(|error| error.into_inner());
        if current.is_some() {
            return Err("a frame capture is already active".into());
        }
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("creating frame-capture directory: {error}"))?;
        }
        let recorder = Recorder::start(path, header, RecorderConfig::default())
            .map_err(|error| error.to_string())?;
        *current = Some(Session {
            recorder,
            origin: None,
            duration_us,
            last_elapsed: 0,
        });
        ENABLED.store(true, Ordering::Release);
        tracing::info!(
            "frame capture enabled; records application present intervals, not generated frames"
        );
        Ok(Self { active: true })
    }
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        ENABLED.store(false, Ordering::Release);
        let session = SESSION.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(session) = session {
            match session.recorder.finish() {
                Ok(stats) => tracing::info!(
                    frames = stats.written,
                    dropped = stats.dropped,
                    "frame capture completed"
                ),
                Err(error) => tracing::warn!(%error, "frame capture could not be completed"),
            }
        }
    }
}

#[inline]
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub(crate) fn frame(now: Instant, mut frame: Frame) {
    if !enabled() || frame.interval_us == 0 {
        return;
    }
    // Sampling and shutdown are the only users of this mutex. The present
    // source is serialized by the renderer; shutdown happens after execution.
    let mut session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    let Some(session) = session.as_mut() else {
        return;
    };
    let origin = *session.origin.get_or_insert_with(|| {
        now.checked_sub(Duration::from_micros(frame.interval_us))
            .unwrap_or(now)
    });
    let elapsed = now
        .saturating_duration_since(origin)
        .as_micros()
        .min(u128::from(u64::MAX)) as u64;
    if session
        .duration_us
        .is_some_and(|duration| elapsed > duration)
    {
        session.recorder.request_finish();
        ENABLED.store(false, Ordering::Relaxed);
        return;
    }
    if elapsed <= session.last_elapsed || frame.interval_us > elapsed - session.last_elapsed {
        // Never emit a timestamp or interval that violates the capture protocol.
        return;
    }
    frame.elapsed_us = elapsed;
    session.last_elapsed = elapsed;
    session.recorder.record(frame);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_capture_writes_present_intervals_and_stops_at_duration() {
        let dir = std::env::temp_dir().join(format!(
            "kovak-present-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("trace.csv");
        let guard = CaptureGuard::start(&path, Some(30_000), "fixture-build").unwrap();
        assert!(CaptureGuard::start(&dir.join("second.csv"), None, "fixture").is_err());
        let now = Instant::now();
        let sample = Frame {
            interval_us: 10_000,
            draws: 10,
            ..Frame::default()
        };
        frame(now, sample);
        frame(now + Duration::from_micros(10_000), sample);
        frame(now + Duration::from_micros(20_000), sample);
        frame(now + Duration::from_micros(30_000), sample);
        assert!(!enabled());
        drop(guard);
        let mut reader = kovak_metrics::CaptureReader::new(std::io::BufReader::new(
            std::fs::File::open(&path).unwrap(),
        ))
        .unwrap();
        let mut count = 0;
        while let Some(sample) = reader.next_frame().unwrap() {
            assert_eq!(sample.interval_us, 10_000);
            assert_eq!(sample.draws, 10);
            count += 1;
        }
        assert_eq!(count, 3);
        assert!(reader.complete());
        assert!(CaptureGuard::start(&path, None, "fixture").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
