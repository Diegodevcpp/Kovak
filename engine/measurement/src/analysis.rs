//! Frame selection, statistics, hitch episodes, and bounded timeline aggregation.
use crate::statistics::{Counter, Distribution, Samples};
use crate::{CaptureHeader, Error, Footer, Frame};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnalysisConfig {
    pub skip_us: u64,
    pub duration_us: Option<u64>,
    pub include_startup: bool,
    pub target_fps: f64,
    pub hitch_us: u64,
    pub bucket_us: u64,
    pub max_samples: usize,
    pub max_buckets: usize,
    pub max_hitches: usize,
}

impl Default for AnalysisConfig {
    fn default() -> Self {
        Self {
            skip_us: 0,
            duration_us: None,
            include_startup: false,
            target_fps: 60.0,
            hitch_us: 50_000,
            bucket_us: 1_000_000,
            max_samples: 2_000_000,
            max_buckets: 86_400,
            max_hitches: 10_000,
        }
    }
}

impl AnalysisConfig {
    pub fn validate(self) -> Result<Self, Error> {
        if !self.target_fps.is_finite() || !(1.0..=1000.0).contains(&self.target_fps) {
            return Err(Error::Invalid(
                "target FPS must be finite and between 1 and 1000",
            ));
        }
        if self.duration_us == Some(0)
            || self
                .skip_us
                .checked_add(self.duration_us.unwrap_or(0))
                .is_none()
        {
            return Err(Error::Invalid("invalid analysis time window"));
        }
        if self.bucket_us == 0 || self.hitch_us == 0 {
            return Err(Error::Invalid(
                "bucket and hitch durations must be positive",
            ));
        }
        if self.max_buckets == 0 || self.max_buckets > 1_000_000 || self.max_hitches > 1_000_000 {
            return Err(Error::Invalid("invalid timeline or hitch retention limit"));
        }
        Samples::new(self.max_samples)?;
        Ok(self)
    }

    pub fn selects(&self, frame: Frame) -> bool {
        if !self.include_startup && frame.startup() {
            return false;
        }
        let Some(start) = frame.elapsed_us.checked_sub(frame.interval_us) else {
            return false;
        };
        if start < self.skip_us {
            return false;
        }
        self.duration_us
            .is_none_or(|duration| frame.elapsed_us <= self.skip_us + duration)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkCounters {
    pub present: Counter,
    pub prepare: Counter,
    pub gpu_wait: Counter,
    pub pipeline_wait: Counter,
    pub copied: Counter,
    pub copyback: Counter,
    pub draws: Counter,
    pub pipelines: Counter,
}

impl WorkCounters {
    fn add(&mut self, frame: Frame) {
        self.present.add(frame.present_us);
        self.prepare.add(frame.prepare_us);
        self.gpu_wait.add(frame.gpu_wait_us);
        self.pipeline_wait.add(frame.pipeline_wait_us);
        self.copied.add(frame.copied_bytes);
        self.copyback.add(frame.copyback_bytes);
        self.draws.add(frame.draws);
        self.pipelines.add(frame.pipelines);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimelineBucket {
    pub index: u64,
    pub start_us: u64,
    pub frames: u64,
    pub interval_sum_us: u128,
    pub maximum_us: u64,
    pub over_budget: u64,
    pub hitches: u64,
    pub work: WorkCounters,
}

impl TimelineBucket {
    fn new(index: u64, width: u64) -> Self {
        Self {
            index,
            start_us: index * width,
            frames: 0,
            interval_sum_us: 0,
            maximum_us: 0,
            over_budget: 0,
            hitches: 0,
            work: WorkCounters::default(),
        }
    }
    fn add(&mut self, frame: Frame, budget: f64, threshold: u64) {
        self.frames += 1;
        self.interval_sum_us += u128::from(frame.interval_us);
        self.maximum_us = self.maximum_us.max(frame.interval_us);
        self.over_budget += u64::from(frame.interval_us as f64 > budget);
        self.hitches += u64::from(frame.interval_us >= threshold);
        self.work.add(frame);
    }
    pub fn average_fps(&self) -> f64 {
        self.frames as f64 * 1_000_000.0 / self.interval_sum_us as f64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hitch {
    pub first_sequence: u64,
    pub last_sequence: u64,
    pub start_us: u64,
    pub end_us: u64,
    pub frames: u64,
    pub maximum_us: u64,
    pub duration_us: u128,
    pub work: WorkCounters,
}

impl Hitch {
    fn new(frame: Frame) -> Self {
        let mut hitch = Self {
            first_sequence: frame.sequence,
            last_sequence: frame.sequence,
            start_us: frame.elapsed_us - frame.interval_us,
            end_us: frame.elapsed_us,
            frames: 0,
            maximum_us: 0,
            duration_us: 0,
            work: WorkCounters::default(),
        };
        hitch.add(frame);
        hitch
    }
    fn add(&mut self, frame: Frame) {
        self.last_sequence = frame.sequence;
        self.end_us = frame.elapsed_us;
        self.frames += 1;
        self.maximum_us = self.maximum_us.max(frame.interval_us);
        self.duration_us += u128::from(frame.interval_us);
        self.work.add(frame);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub header: CaptureHeader,
    pub footer: Option<Footer>,
    pub config: AnalysisConfig,
    pub read_frames: u64,
    pub excluded_frames: u64,
    pub sequence_gaps: u64,
    pub selected_gaps: u64,
    pub statistics: Option<Distribution>,
    pub work: WorkCounters,
    pub over_budget: [u64; 3],
    pub hitch_frames: u64,
    pub hitch_episodes: u64,
    pub omitted_hitches: u64,
    pub first_us: Option<u64>,
    pub last_us: Option<u64>,
    pub timeline: Vec<TimelineBucket>,
    pub hitches: Vec<Hitch>,
}

impl Analysis {
    pub fn complete(&self) -> bool {
        self.footer.is_some()
    }
    pub fn count(&self) -> usize {
        self.statistics.as_ref().map_or(0, |stats| stats.count)
    }
    pub fn span_us(&self) -> u64 {
        self.last_us
            .zip(self.first_us)
            .map_or(0, |(end, start)| end - start)
    }
    pub fn coverage(&self) -> Option<f64> {
        let span = self.span_us();
        (span != 0).then(|| {
            self.statistics
                .as_ref()
                .map_or(0.0, |s| s.total_us as f64 / span as f64)
        })
    }
}

pub struct Analyzer {
    result: Analysis,
    samples: Samples,
    previous: Option<Frame>,
    previous_selected: Option<Frame>,
    current_hitch: Option<Hitch>,
}

impl Analyzer {
    pub fn new(header: CaptureHeader, config: AnalysisConfig) -> Result<Self, Error> {
        CaptureHeader::new(header.build.clone())?;
        let config = config.validate()?;
        Ok(Self {
            samples: Samples::new(config.max_samples)?,
            previous: None,
            previous_selected: None,
            current_hitch: None,
            result: Analysis {
                header,
                footer: None,
                config,
                read_frames: 0,
                excluded_frames: 0,
                sequence_gaps: 0,
                selected_gaps: 0,
                statistics: None,
                work: WorkCounters::default(),
                over_budget: [0; 3],
                hitch_frames: 0,
                hitch_episodes: 0,
                omitted_hitches: 0,
                first_us: None,
                last_us: None,
                timeline: Vec::new(),
                hitches: Vec::new(),
            },
        })
    }

    pub fn frame(&mut self, frame: Frame) -> Result<(), Error> {
        frame.validate().map_err(Error::Invalid)?;
        if let Some(previous) = self.previous {
            if frame.sequence <= previous.sequence
                || frame.elapsed_us <= previous.elapsed_us
                || frame.interval_us > frame.elapsed_us - previous.elapsed_us
            {
                return Err(Error::Invalid("analysis input is not monotonic"));
            }
            self.result.sequence_gaps += frame.sequence - previous.sequence - 1;
        } else {
            self.result.sequence_gaps = frame.sequence;
        }
        self.previous = Some(frame);
        self.result.read_frames += 1;
        if !self.result.config.selects(frame) {
            self.result.excluded_frames += 1;
            self.end_hitch();
            self.previous_selected = None;
            return Ok(());
        }
        let consecutive = self
            .previous_selected
            .is_none_or(|previous| frame.sequence == previous.sequence + 1);
        if let Some(previous) = self.previous_selected {
            self.result.selected_gaps += frame.sequence - previous.sequence - 1;
        }
        if !consecutive {
            self.end_hitch();
        }
        self.previous_selected = Some(frame);
        self.samples.push(frame.interval_us)?;
        self.result
            .first_us
            .get_or_insert(frame.elapsed_us - frame.interval_us);
        self.result.last_us = Some(frame.elapsed_us);
        self.result.work.add(frame);
        let budget = 1_000_000.0 / self.result.config.target_fps;
        for (index, count) in self.result.over_budget.iter_mut().enumerate() {
            *count += u64::from(frame.interval_us as f64 > budget * (index + 1) as f64);
        }
        let bucket = (frame.elapsed_us - 1) / self.result.config.bucket_us;
        if self
            .result
            .timeline
            .last()
            .is_none_or(|last| last.index != bucket)
        {
            if self.result.timeline.len() == self.result.config.max_buckets {
                return Err(Error::Invalid(
                    "timeline retention limit reached; use larger buckets or a shorter window",
                ));
            }
            self.result
                .timeline
                .push(TimelineBucket::new(bucket, self.result.config.bucket_us));
        }
        self.result
            .timeline
            .last_mut()
            .unwrap()
            .add(frame, budget, self.result.config.hitch_us);
        if frame.interval_us >= self.result.config.hitch_us {
            self.result.hitch_frames += 1;
            if let Some(hitch) = &mut self.current_hitch {
                hitch.add(frame);
            } else {
                self.current_hitch = Some(Hitch::new(frame));
            }
        } else {
            self.end_hitch();
        }
        Ok(())
    }

    fn end_hitch(&mut self) {
        if let Some(hitch) = self.current_hitch.take() {
            self.result.hitch_episodes += 1;
            if self.result.hitches.len() < self.result.config.max_hitches {
                self.result.hitches.push(hitch);
            } else {
                self.result.omitted_hitches += 1;
            }
        }
    }

    pub fn finish(mut self, footer: Option<Footer>) -> Result<Analysis, Error> {
        if let Some(footer) = footer {
            footer.validate().map_err(Error::Invalid)?;
            if footer.written != self.result.read_frames
                || self
                    .previous
                    .is_some_and(|f| f.sequence >= footer.submitted)
            {
                return Err(Error::Invalid("analysis footer does not match its frames"));
            }
        }
        self.end_hitch();
        self.result.statistics = self.samples.finish();
        self.result.footer = footer;
        Ok(self.result)
    }
}

pub fn read<R: std::io::BufRead>(input: R, config: AnalysisConfig) -> Result<Analysis, Error> {
    let mut reader = crate::CaptureReader::new(input)?;
    let mut analyzer = Analyzer::new(reader.header.clone(), config)?;
    while let Some(frame) = reader.next_frame()? {
        analyzer.frame(frame)?;
    }
    analyzer.finish(reader.footer)
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
mod tests;
