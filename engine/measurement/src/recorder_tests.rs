use super::*;
use std::io::{self, Cursor};

struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "kovak-metrics-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self) -> std::path::PathBuf {
        self.0.join("capture.csv")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn orderly_shutdown_drains_every_accepted_frame_and_balances_the_footer() {
    let scratch = Scratch::new();
    let mut recorder = Recorder::start(
        &scratch.file(),
        CaptureHeader::new("fixture").unwrap(),
        RecorderConfig {
            queue_frames: 16,
            flush_frames: 7,
        },
    )
    .unwrap();
    for sequence in 0..5000 {
        recorder.record(crate::frame(sequence, 16_667));
    }
    let stats = recorder.finish().unwrap();
    assert_eq!(stats.submitted, 5000);
    assert_eq!(stats.accepted, stats.written);
    assert_eq!(stats.accepted + stats.dropped, stats.submitted);
    let bytes = std::fs::read(scratch.file()).unwrap();
    let mut reader = crate::CaptureReader::new(Cursor::new(bytes)).unwrap();
    let mut count = 0;
    while reader.next_frame().unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, stats.accepted);
    assert_eq!(
        reader.footer,
        Some(Footer {
            submitted: stats.submitted,
            written: count,
            dropped: stats.dropped
        })
    );
}

#[test]
fn a_full_channel_drops_instead_of_waiting_for_a_consumer() {
    let (sender, _receiver) = sync_channel(1);
    let mut recorder = Recorder {
        sender: Some(sender),
        worker: None,
        stats: RecorderStats::default(),
        written: Arc::new(AtomicU64::new(0)),
        footer: Arc::new(OnceLock::new()),
    };
    assert!(recorder.record(crate::frame(0, 10)));
    assert!(!recorder.record(crate::frame(1, 10)));
    assert_eq!(recorder.stats().submitted, 2);
    assert_eq!(recorder.stats().accepted, 1);
    assert_eq!(recorder.stats().dropped, 1);
}

#[test]
fn a_disconnected_writer_is_counted_as_dropped_work() {
    let (sender, receiver) = sync_channel(1);
    drop(receiver);
    let mut recorder = Recorder {
        sender: Some(sender),
        worker: None,
        stats: RecorderStats::default(),
        written: Arc::new(AtomicU64::new(0)),
        footer: Arc::new(OnceLock::new()),
    };
    assert!(!recorder.record(crate::frame(0, 10)));
    assert_eq!(recorder.stats().dropped, 1);
}

#[test]
fn an_existing_capture_is_never_truncated() {
    let scratch = Scratch::new();
    std::fs::write(scratch.file(), b"keep this capture").unwrap();
    assert!(
        Recorder::start(
            &scratch.file(),
            CaptureHeader::new("test").unwrap(),
            RecorderConfig::default()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(scratch.file()).unwrap(), b"keep this capture");
}

#[test]
fn dropping_the_session_finishes_a_valid_empty_capture() {
    let scratch = Scratch::new();
    drop(
        Recorder::start(
            &scratch.file(),
            CaptureHeader::new("test").unwrap(),
            RecorderConfig::default(),
        )
        .unwrap(),
    );
    let mut reader =
        crate::CaptureReader::new(Cursor::new(std::fs::read(scratch.file()).unwrap())).unwrap();
    assert!(reader.next_frame().unwrap().is_none());
    assert!(reader.complete());
}

#[test]
fn worker_validation_errors_reach_the_owner() {
    let scratch = Scratch::new();
    let mut recorder = Recorder::start(
        &scratch.file(),
        CaptureHeader::new("test").unwrap(),
        RecorderConfig::default(),
    )
    .unwrap();
    assert!(recorder.record(Frame::default()));
    assert!(
        recorder
            .finish()
            .unwrap_err()
            .to_string()
            .contains("positive")
    );
}

struct BrokenWrite;
impl io::Write for BrokenWrite {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("simulated disk failure"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("simulated disk failure"))
    }
}

#[test]
fn stream_write_errors_are_not_reported_as_success() {
    assert!(CaptureWriter::new(BrokenWrite, &CaptureHeader::new("test").unwrap()).is_err());
}

#[test]
fn disappearing_producer_leaves_an_incomplete_prefix_without_a_fake_footer() {
    let writer = CaptureWriter::new(Vec::new(), &CaptureHeader::new("test").unwrap()).unwrap();
    let (sender, receiver) = sync_channel(2);
    sender.send(Message::Frame(crate::frame(0, 10))).unwrap();
    drop(sender);
    let progress = Arc::new(AtomicU64::new(0));
    assert_eq!(
        write_frames(
            writer,
            receiver,
            progress.clone(),
            Arc::new(OnceLock::new()),
            1
        )
        .unwrap(),
        1
    );
    assert_eq!(progress.load(Ordering::Acquire), 1);
}

#[test]
fn configuration_limits_prevent_unbounded_channels() {
    for config in [
        RecorderConfig {
            queue_frames: 0,
            flush_frames: 1,
        },
        RecorderConfig {
            queue_frames: 1,
            flush_frames: 0,
        },
        RecorderConfig {
            queue_frames: 65_537,
            flush_frames: 1,
        },
        RecorderConfig {
            queue_frames: 1,
            flush_frames: 65_537,
        },
    ] {
        assert!(config.validate().is_err());
    }
}

#[test]
fn caller_sequence_values_are_replaced_by_attempt_order() {
    let scratch = Scratch::new();
    let mut recorder = Recorder::start(
        &scratch.file(),
        CaptureHeader::new("test").unwrap(),
        RecorderConfig::default(),
    )
    .unwrap();
    recorder.record(Frame {
        sequence: 1000,
        ..crate::frame(0, 10)
    });
    recorder.record(Frame {
        sequence: 3,
        ..crate::frame(1, 10)
    });
    recorder.finish().unwrap();
    let mut reader =
        crate::CaptureReader::new(Cursor::new(std::fs::read(scratch.file()).unwrap())).unwrap();
    assert_eq!(reader.next_frame().unwrap().unwrap().sequence, 0);
    assert_eq!(reader.next_frame().unwrap().unwrap().sequence, 1);
}

#[test]
fn finish_request_writes_a_complete_file_before_the_recorder_is_dropped() {
    let scratch = Scratch::new();
    let mut recorder = Recorder::start(
        &scratch.file(),
        CaptureHeader::new("test").unwrap(),
        RecorderConfig::default(),
    )
    .unwrap();
    recorder.record(crate::frame(0, 10));
    recorder.request_finish();
    recorder.request_finish();
    assert!(!recorder.record(crate::frame(1, 10)));
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !recorder.is_finished() && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(recorder.is_finished());
    let mut reader =
        crate::CaptureReader::new(Cursor::new(std::fs::read(scratch.file()).unwrap())).unwrap();
    assert!(reader.next_frame().unwrap().is_some());
    assert!(reader.next_frame().unwrap().is_none());
    assert!(reader.complete());
    assert_eq!(reader.footer.unwrap().submitted, 1);
    assert_eq!(recorder.finish().unwrap().written, 1);
}
