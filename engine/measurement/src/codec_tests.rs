use super::*;
use std::io::{self, BufReader, Cursor, Read};

fn capture(frames: &[Frame], footer: bool) -> Vec<u8> {
    let mut writer =
        CaptureWriter::new(Vec::new(), &CaptureHeader::new("test-build").unwrap()).unwrap();
    for &frame in frames {
        writer.frame(frame).unwrap();
    }
    if footer {
        let submitted = frames.last().map_or(0, |frame| frame.sequence + 1);
        writer
            .finish(Footer {
                submitted,
                written: frames.len() as u64,
                dropped: submitted - frames.len() as u64,
            })
            .unwrap()
    } else {
        writer.output
    }
}

fn read(bytes: &[u8]) -> Result<(Vec<Frame>, bool), Error> {
    let mut reader = CaptureReader::new(Cursor::new(bytes))?;
    let mut frames = Vec::new();
    while let Some(frame) = reader.next_frame()? {
        frames.push(frame);
    }
    Ok((frames, reader.complete()))
}

#[test]
fn all_counters_roundtrip_without_precision_loss() {
    let mut frames = vec![crate::frame(0, 16_667), crate::frame(1, 16_667)];
    frames[0].present_us = u64::MAX;
    frames[0].copied_bytes = 1 << 60;
    frames[0].copyback_bytes = 1 << 59;
    frames[0].flags = crate::STARTUP;
    frames[1].prepare_us = 90_000;
    frames[1].gpu_wait_us = 120_000; // Overlap may exceed the frame interval.
    frames[1].pipeline_wait_us = 1_000;
    frames[1].draws = 99;
    frames[1].pipelines = 7;
    assert_eq!(read(&capture(&frames, true)).unwrap(), (frames, true));
}

#[test]
fn empty_complete_and_incomplete_captures_are_distinct() {
    assert_eq!(read(&capture(&[], true)).unwrap(), (vec![], true));
    assert_eq!(read(&capture(&[], false)).unwrap(), (vec![], false));
    let frames = [crate::frame(0, 10_000)];
    assert_eq!(
        read(&capture(&frames, false)).unwrap(),
        (frames.to_vec(), false)
    );
}

#[test]
fn sequence_gaps_are_allowed_and_footer_accounts_for_them() {
    let frames = [crate::frame(3, 10_000), crate::frame(9, 10_000)];
    let bytes = capture(&frames, true);
    let mut reader = CaptureReader::new(Cursor::new(bytes)).unwrap();
    assert_eq!(reader.next_frame().unwrap(), Some(frames[0]));
    assert_eq!(reader.next_frame().unwrap(), Some(frames[1]));
    assert!(reader.next_frame().unwrap().is_none());
    assert_eq!(
        reader.footer,
        Some(Footer {
            submitted: 10,
            written: 2,
            dropped: 8
        })
    );
}

#[test]
fn crlf_and_a_complete_final_row_without_newline_are_accepted() {
    let bytes = capture(&[crate::frame(0, 10)], true);
    let text = String::from_utf8(bytes).unwrap().replace('\n', "\r\n");
    assert!(read(text.trim_end().as_bytes()).unwrap().1);
}

#[test]
fn malformed_headers_and_unknown_versions_are_rejected() {
    let valid = String::from_utf8(capture(&[], true)).unwrap();
    for invalid in [
        valid.replace(MAGIC, "# kovak-frame-capture,2"),
        valid.replace(COLUMNS, "elapsed_us,sequence"),
        valid.replace("# build,test-build", "# build,C:/private/path"),
        valid.replace("# build,test-build", "# build,test@example.invalid"),
        valid.replace("# build,test-build", "# build,"),
        valid.replace("# build,test-build", ""),
        format!("\u{feff}{valid}"),
    ] {
        assert!(read(invalid.as_bytes()).is_err(), "invalid header accepted");
    }
    assert!(CaptureHeader::new("x".repeat(97)).is_err());
    assert!(CaptureHeader::new("line\nbreak").is_err());
}

#[test]
fn nondecimal_missing_extra_and_overflowing_counters_are_rejected() {
    let prefix = format!("{MAGIC}\n# build,test\n{COLUMNS}\n");
    for row in [
        "0,10,10,0,0,0,0,0,0,0,0",
        "0,10,10,0,0,0,0,0,0,0,0,0,1",
        "0,10,10,0,0,0,0,0,0,0,0,-1",
        "0,10,10,0,0,0,0,0,0,0,0,+1",
        "0,10,10,0,0,0,0,0,0,0,0,1.0",
        "0,10,10,0,0,0,0,0,0,0,0, 0",
        "0,10,10,0,0,0,0,0,0,0,0,18446744073709551616",
        "0,10,10,0,0,0,0,0,0,0,0,4294967296",
        "0,10,10,0,0,0,0,0,0,0,0,2",
        "0,10,0,0,0,0,0,0,0,0,0,0",
        "0,10,11,0,0,0,0,0,0,0,0,0",
        "0,10,10,0,0,0,0,0,0,0,0,",
    ] {
        assert!(
            read(format!("{prefix}{row}\n").as_bytes()).is_err(),
            "{row}"
        );
    }
}

#[test]
fn out_of_order_duplicate_and_overlapping_frames_are_rejected() {
    let first = crate::frame(1, 10);
    for next in [
        first,
        Frame {
            sequence: 0,
            ..first
        },
        Frame {
            sequence: 2,
            ..first
        },
        Frame {
            sequence: 2,
            elapsed_us: 21,
            ..first
        },
    ] {
        let mut writer =
            CaptureWriter::new(Vec::new(), &CaptureHeader::new("test").unwrap()).unwrap();
        writer.frame(first).unwrap();
        assert!(writer.frame(next).is_err());
    }
}

#[test]
fn footer_must_balance_match_rows_and_end_the_stream() {
    let valid = String::from_utf8(capture(&[crate::frame(0, 10)], true)).unwrap();
    for footer in [
        "# end,1,0,0",
        "# end,0,1,0",
        "# end,2,1,0",
        "# end,1,1,1",
        "# end,1,1",
        "# end,1,1,0,0",
    ] {
        assert!(read(valid.replace("# end,1,1,0", footer).as_bytes()).is_err());
    }
    assert!(read(format!("{valid}\n").as_bytes()).is_err());
    assert!(read(format!("{valid}{}", "0,10,10,0,0,0,0,0,0,0,0,0\n").as_bytes()).is_err());
    assert!(
        Footer {
            submitted: 0,
            written: u64::MAX,
            dropped: 1
        }
        .validate()
        .is_err()
    );
}

#[test]
fn line_limit_bounds_memory_for_unterminated_input() {
    let prefix = format!("{MAGIC}\n# build,test\n{COLUMNS}\n");
    let bytes = format!("{prefix}{}", "9".repeat(MAX_LINE * 10));
    let mut reader = CaptureReader::new(BufReader::with_capacity(13, Cursor::new(bytes))).unwrap();
    assert!(reader.next_frame().is_err());
    assert!(reader.buffer.len() <= MAX_LINE);
}

struct OneByte<R>(R);
impl<R: Read> Read for OneByte<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        self.0.read(&mut out[..1])
    }
}

#[test]
fn arbitrarily_split_reads_do_not_change_the_protocol() {
    let bytes = capture(&[crate::frame(0, 33_333), crate::frame(1, 33_333)], true);
    let mut reader = CaptureReader::new(BufReader::new(OneByte(Cursor::new(bytes)))).unwrap();
    assert_eq!(reader.next_frame().unwrap(), Some(crate::frame(0, 33_333)));
    assert_eq!(reader.next_frame().unwrap(), Some(crate::frame(1, 33_333)));
    assert!(reader.next_frame().unwrap().is_none());
    assert!(reader.complete());
}

#[test]
fn random_valid_captures_roundtrip_at_every_buffer_size() {
    let mut state = 0x7f45_ab34_1245_9911u64;
    let mut frames = Vec::new();
    let mut elapsed = 0;
    for sequence in 0..512 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let interval = state % 100_000 + 1;
        elapsed += interval;
        frames.push(Frame {
            sequence,
            elapsed_us: elapsed,
            interval_us: interval,
            copied_bytes: state,
            flags: (sequence % 2) as u32,
            ..Frame::default()
        });
    }
    let bytes = capture(&frames, true);
    for capacity in [1, 3, 31, 127, 4096] {
        let mut reader =
            CaptureReader::new(BufReader::with_capacity(capacity, Cursor::new(&bytes))).unwrap();
        let mut got = Vec::new();
        while let Some(frame) = reader.next_frame().unwrap() {
            got.push(frame);
        }
        assert_eq!(got, frames);
        assert!(reader.complete());
    }
}

#[test]
fn invalid_utf8_is_reported_without_echoing_the_bad_row() {
    let mut bytes = capture(&[], false);
    bytes.extend([0xff, 0xfe, b'\n']);
    let error = read(&bytes).unwrap_err().to_string();
    assert!(error.contains("not UTF-8"));
    assert!(error.contains("row 4"));
}
