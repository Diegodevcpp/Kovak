//! Synthetic codec, analysis, and submission costs; does not measure game FPS.
use kovak_metrics::{
    AnalysisConfig, CaptureHeader, CaptureWriter, Footer, Frame, Recorder, RecorderConfig,
};
use std::hint::black_box;
use std::io::Cursor;
use std::time::Instant;

fn main() {
    const FRAMES: u64 = 120_000;
    let header = CaptureHeader::new("synthetic-benchmark").unwrap();
    let start = Instant::now();
    let mut writer = CaptureWriter::new(Vec::new(), &header).unwrap();
    for sequence in 0..FRAMES {
        writer
            .frame(Frame {
                sequence,
                elapsed_us: (sequence + 1) * 16_667,
                interval_us: 16_667,
                draws: 100,
                copied_bytes: 1_000_000,
                ..Frame::default()
            })
            .unwrap();
    }
    let bytes = writer
        .finish(Footer {
            submitted: FRAMES,
            written: FRAMES,
            dropped: 0,
        })
        .unwrap();
    let encode_ns = start.elapsed().as_nanos() as f64 / FRAMES as f64;
    let start = Instant::now();
    let analysis =
        kovak_metrics::analysis::read(Cursor::new(black_box(&bytes)), AnalysisConfig::default())
            .unwrap();
    assert_eq!(analysis.count(), FRAMES as usize);
    assert!(analysis.complete());
    let analyze_ns = start.elapsed().as_nanos() as f64 / FRAMES as f64;
    let root = std::env::temp_dir().join(format!(
        "kovak-capture-bench-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("synthetic.csv");
    let mut recorder = Recorder::start(&path, header, RecorderConfig::default()).unwrap();
    let start = Instant::now();
    for sequence in 0..FRAMES {
        recorder.record(black_box(Frame {
            elapsed_us: (sequence + 1) * 16_667,
            interval_us: 16_667,
            ..Frame::default()
        }));
    }
    let submit_ns = start.elapsed().as_nanos() as f64 / FRAMES as f64;
    let finishing = Instant::now();
    let stats = recorder.finish().unwrap();
    assert_eq!(stats.submitted, FRAMES);
    assert_eq!(stats.written + stats.dropped, FRAMES);
    println!("synthetic_frames={FRAMES}");
    println!("encoded_bytes={}", bytes.len());
    println!("encode_ns_per_frame={encode_ns:.2}");
    println!("analyze_ns_per_frame={analyze_ns:.2}");
    println!("try_submit_ns_per_attempt={submit_ns:.2}");
    println!(
        "accepted={} dropped={} finish_ms={:.3}",
        stats.accepted,
        stats.dropped,
        finishing.elapsed().as_secs_f64() * 1000.0
    );
    // A producer running much faster than real presents intentionally overloads
    // the bounded writer. Its rejection cost must not be called recording cost.
    let result = kovak_metrics::analysis::read(
        std::io::BufReader::new(std::fs::File::open(&path).unwrap()),
        AnalysisConfig::default(),
    )
    .unwrap();
    assert!(result.complete());
    assert_eq!(result.count(), stats.accepted as usize);
    std::fs::remove_dir_all(root).unwrap();
}
