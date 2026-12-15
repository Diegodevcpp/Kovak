//! Frame intervals recorded at the runtime's present-counting boundary.
//! These are application presentation intervals, not GPU execution timings or
//! a count of frames synthesized by an external frame-generation runtime.

pub mod analysis;
pub mod codec;
pub mod compare;
pub mod recorder;
pub mod report;
pub mod statistics;

pub use analysis::{Analysis, AnalysisConfig, Analyzer, Hitch, TimelineBucket};
pub use codec::{CaptureHeader, CaptureReader, CaptureWriter, Footer};
pub use compare::{Comparison, ComparisonConfig, Verdict};
pub use recorder::{Recorder, RecorderConfig, RecorderStats};

/// The phase flag marks startup work so reports can exclude it explicitly.
pub const STARTUP: u32 = 1;
pub const KNOWN_FLAGS: u32 = STARTUP;

/// All durations are integer microseconds; copy counts are bytes.
/// Counters from different threads may overlap and must never be summed into
/// a fabricated frame-time breakdown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub sequence: u64,
    pub elapsed_us: u64,
    pub interval_us: u64,
    pub present_us: u64,
    pub prepare_us: u64,
    pub gpu_wait_us: u64,
    pub pipeline_wait_us: u64,
    pub copied_bytes: u64,
    pub copyback_bytes: u64,
    pub draws: u64,
    pub pipelines: u64,
    pub flags: u32,
}

impl Frame {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.interval_us == 0 {
            return Err("frame interval must be positive");
        }
        if self.interval_us > self.elapsed_us {
            return Err("frame interval extends before capture origin");
        }
        if self.flags & !KNOWN_FLAGS != 0 {
            return Err("unknown frame flags");
        }
        Ok(())
    }

    pub fn startup(&self) -> bool {
        self.flags & STARTUP != 0
    }

    pub fn values(&self) -> [u64; 12] {
        [
            self.sequence,
            self.elapsed_us,
            self.interval_us,
            self.present_us,
            self.prepare_us,
            self.gpu_wait_us,
            self.pipeline_wait_us,
            self.copied_bytes,
            self.copyback_bytes,
            self.draws,
            self.pipelines,
            u64::from(self.flags),
        ]
    }

    pub fn from_values(values: [u64; 12]) -> Result<Self, &'static str> {
        let frame = Self {
            sequence: values[0],
            elapsed_us: values[1],
            interval_us: values[2],
            present_us: values[3],
            prepare_us: values[4],
            gpu_wait_us: values[5],
            pipeline_wait_us: values[6],
            copied_bytes: values[7],
            copyback_bytes: values[8],
            draws: values[9],
            pipelines: values[10],
            flags: u32::try_from(values[11]).map_err(|_| "frame flags overflow")?,
        };
        frame.validate()?;
        Ok(frame)
    }
}

/// Versioned protocol errors include row numbers, never input paths or contents.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Format { line: u64, reason: &'static str },
    Invalid(&'static str),
}

impl Error {
    pub(crate) fn format(line: u64, reason: &'static str) -> Self {
        Self::Format { line, reason }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "capture I/O: {error}"),
            Self::Format { line, reason } => write!(f, "capture row {line}: {reason}"),
            Self::Invalid(reason) => f.write_str(reason),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

#[cfg(test)]
pub(crate) fn frame(sequence: u64, interval_us: u64) -> Frame {
    Frame {
        sequence,
        elapsed_us: (sequence + 1) * interval_us,
        interval_us,
        ..Frame::default()
    }
}
