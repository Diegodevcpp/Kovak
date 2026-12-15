//! Bounded asynchronous writer. Submission never waits for file I/O or queue
//! capacity; completion may wait and is intended for orderly runtime shutdown.
use crate::{CaptureHeader, CaptureWriter, Error, Footer, Frame};
use std::fs::{File, OpenOptions};
use std::io::BufWriter;
use std::path::Path;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
    mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel},
};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct RecorderConfig {
    pub queue_frames: usize,
    pub flush_frames: usize,
}
impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            queue_frames: 4096,
            flush_frames: 128,
        }
    }
}
impl RecorderConfig {
    pub fn validate(self) -> Result<Self, Error> {
        if self.queue_frames == 0
            || self.queue_frames > 65_536
            || self.flush_frames == 0
            || self.flush_frames > 65_536
        {
            return Err(Error::Invalid(
                "recorder queue and flush sizes must be between 1 and 65536",
            ));
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecorderStats {
    pub submitted: u64,
    pub accepted: u64,
    pub written: u64,
    pub dropped: u64,
}

enum Message {
    Frame(Frame),
}

pub struct Recorder {
    sender: Option<SyncSender<Message>>,
    worker: Option<JoinHandle<Result<u64, Error>>>,
    stats: RecorderStats,
    written: Arc<AtomicU64>,
    footer: Arc<OnceLock<Footer>>,
}

impl Recorder {
    /// Creates a new file exclusively. Existing captures are never overwritten.
    pub fn start(
        path: &Path,
        header: CaptureHeader,
        config: RecorderConfig,
    ) -> Result<Self, Error> {
        let config = config.validate()?;
        CaptureHeader::new(header.build.clone())?;
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Self::with_file(file, header, config)
    }

    fn with_file(file: File, header: CaptureHeader, config: RecorderConfig) -> Result<Self, Error> {
        let writer = CaptureWriter::new(BufWriter::with_capacity(64 * 1024, file), &header)?;
        let (sender, receiver) = sync_channel(config.queue_frames);
        let written = Arc::new(AtomicU64::new(0));
        let progress = written.clone();
        let footer = Arc::new(OnceLock::new());
        let final_footer = footer.clone();
        let worker = std::thread::Builder::new()
            .name("kovak-frame-writer".to_owned())
            .spawn(move || {
                write_frames(
                    writer,
                    receiver,
                    progress,
                    final_footer,
                    config.flush_frames,
                )
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
            stats: RecorderStats::default(),
            written,
            footer,
        })
    }

    /// Call from one serialized presentation source. Sequence numbers count
    /// every attempt, so dropped samples remain detectable in the resulting CSV.
    pub fn record(&mut self, mut frame: Frame) -> bool {
        if self.sender.is_none() {
            return false;
        }
        frame.sequence = self.stats.submitted;
        self.stats.submitted += 1;
        let accepted = self.sender.as_ref().is_some_and(|sender| {
            match sender.try_send(Message::Frame(frame)) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
            }
        });
        if accepted {
            self.stats.accepted += 1;
        } else {
            self.stats.dropped += 1;
        }
        accepted
    }

    pub fn stats(&self) -> RecorderStats {
        RecorderStats {
            written: self.written.load(Ordering::Acquire),
            ..self.stats
        }
    }

    /// Stops accepting samples and lets the writer drain and finalize on its
    /// own thread. No queue-space wait or file flush runs on the caller.
    pub fn request_finish(&mut self) {
        if self.sender.is_none() {
            return;
        }
        let _ = self.footer.set(Footer {
            submitted: self.stats.submitted,
            written: self.stats.accepted,
            dropped: self.stats.dropped,
        });
        drop(self.sender.take());
    }

    pub fn is_finished(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|worker| worker.is_finished())
    }

    fn stop(&mut self) -> Result<RecorderStats, Error> {
        let Some(worker) = self.worker.take() else {
            return Ok(self.stats());
        };
        self.request_finish();
        let written = worker
            .join()
            .map_err(|_| Error::Invalid("capture writer panicked"))??;
        self.stats.written = written;
        if written != self.stats.accepted {
            return Err(Error::Invalid(
                "capture writer did not drain accepted frames",
            ));
        }
        Ok(self.stats)
    }

    pub fn finish(mut self) -> Result<RecorderStats, Error> {
        self.stop()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn write_frames<W: std::io::Write>(
    mut writer: CaptureWriter<W>,
    receiver: Receiver<Message>,
    progress: Arc<AtomicU64>,
    footer: Arc<OnceLock<Footer>>,
    flush_frames: usize,
) -> Result<u64, Error> {
    let mut written = 0;
    let mut unflushed = 0;
    loop {
        match receiver.recv_timeout(Duration::from_millis(250)) {
            Ok(Message::Frame(frame)) => {
                writer.frame(frame)?;
                written += 1;
                unflushed += 1;
                progress.store(written, Ordering::Release);
                if unflushed >= flush_frames {
                    writer.flush()?;
                    unflushed = 0;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if unflushed != 0 {
                    writer.flush()?;
                    unflushed = 0;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(footer) = footer.get() {
                    writer.finish(*footer)?;
                } else {
                    writer.flush()?;
                }
                return Ok(written);
            }
        }
    }
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;
