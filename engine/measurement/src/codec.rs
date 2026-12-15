//! Strict, bounded, streaming CSV protocol. No free-form machine metadata.
use crate::{Error, Frame};
use std::io::{BufRead, Write};

pub const MAGIC: &str = "# kovak-frame-capture,1";
pub const COLUMNS: &str = "sequence,elapsed_us,interval_us,present_us,prepare_us,gpu_wait_us,pipeline_wait_us,copied_bytes,copyback_bytes,draws,pipelines,flags";
pub const MAX_LINE: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureHeader {
    pub build: String,
}

impl CaptureHeader {
    pub fn new(build: impl Into<String>) -> Result<Self, Error> {
        let build = build.into();
        if build.is_empty()
            || build.len() > 96
            || !build
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
        {
            return Err(Error::Invalid(
                "build ID must be 1..96 ASCII letters, digits, dots, dashes, or underscores",
            ));
        }
        Ok(Self { build })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Footer {
    pub submitted: u64,
    pub written: u64,
    pub dropped: u64,
}

impl Footer {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.written.checked_add(self.dropped) != Some(self.submitted) {
            return Err("footer counts do not balance");
        }
        Ok(())
    }
}

pub struct CaptureWriter<W: Write> {
    output: W,
    previous: Option<Frame>,
    written: u64,
}

impl<W: Write> CaptureWriter<W> {
    pub fn new(mut output: W, header: &CaptureHeader) -> Result<Self, Error> {
        CaptureHeader::new(header.build.clone())?;
        writeln!(output, "{MAGIC}\n# build,{}\n{COLUMNS}", header.build)?;
        Ok(Self {
            output,
            previous: None,
            written: 0,
        })
    }

    pub fn frame(&mut self, frame: Frame) -> Result<(), Error> {
        frame.validate().map_err(Error::Invalid)?;
        validate_order(self.previous, frame).map_err(Error::Invalid)?;
        let values = frame.values();
        for (column, value) in values.iter().enumerate() {
            if column != 0 {
                self.output.write_all(b",")?;
            }
            write!(self.output, "{value}")?;
        }
        self.output.write_all(b"\n")?;
        self.previous = Some(frame);
        self.written += 1;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), Error> {
        self.output.flush().map_err(Error::Io)
    }

    pub fn finish(mut self, footer: Footer) -> Result<W, Error> {
        footer.validate().map_err(Error::Invalid)?;
        if footer.written != self.written {
            return Err(Error::Invalid("footer written count differs from stream"));
        }
        if self
            .previous
            .is_some_and(|frame| frame.sequence >= footer.submitted)
        {
            return Err(Error::Invalid(
                "footer submitted count excludes a frame sequence",
            ));
        }
        writeln!(
            self.output,
            "# end,{},{},{}",
            footer.submitted, footer.written, footer.dropped
        )?;
        self.output.flush()?;
        Ok(self.output)
    }
}

fn validate_order(previous: Option<Frame>, frame: Frame) -> Result<(), &'static str> {
    if let Some(previous) = previous {
        if frame.sequence <= previous.sequence {
            return Err("frame sequence is not increasing");
        }
        if frame.elapsed_us <= previous.elapsed_us {
            return Err("frame timestamp is not increasing");
        }
        if frame.interval_us > frame.elapsed_us - previous.elapsed_us {
            return Err("frame interval overlaps the previous recorded frame");
        }
    }
    Ok(())
}

pub struct CaptureReader<R: BufRead> {
    input: R,
    pub header: CaptureHeader,
    pub footer: Option<Footer>,
    previous: Option<Frame>,
    buffer: Vec<u8>,
    line: u64,
    frames: u64,
    ended: bool,
}

impl<R: BufRead> CaptureReader<R> {
    pub fn new(input: R) -> Result<Self, Error> {
        let mut reader = Self {
            input,
            header: CaptureHeader {
                build: String::new(),
            },
            footer: None,
            previous: None,
            buffer: Vec::new(),
            line: 0,
            frames: 0,
            ended: false,
        };
        if reader.line()? != Some(MAGIC) {
            return Err(Error::format(
                reader.line,
                "unsupported capture signature or version",
            ));
        }
        let build = reader
            .line()?
            .and_then(|line| line.strip_prefix("# build,"))
            .map(str::to_owned)
            .ok_or(Error::format(reader.line, "missing build ID"))?;
        reader.header = CaptureHeader::new(build)?;
        if reader.line()? != Some(COLUMNS) {
            return Err(Error::format(
                reader.line,
                "column schema does not match version 1",
            ));
        }
        Ok(reader)
    }

    fn line(&mut self) -> Result<Option<&str>, Error> {
        self.buffer.clear();
        loop {
            let available = self.input.fill_buf()?;
            if available.is_empty() {
                if self.buffer.is_empty() {
                    return Ok(None);
                }
                break;
            }
            let take = available
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(available.len(), |n| n + 1);
            if self.buffer.len() + take > MAX_LINE {
                return Err(Error::format(self.line + 1, "row exceeds protocol limit"));
            }
            self.buffer.extend_from_slice(&available[..take]);
            self.input.consume(take);
            if self.buffer.last() == Some(&b'\n') {
                break;
            }
        }
        self.line += 1;
        if self.buffer.last() == Some(&b'\n') {
            self.buffer.pop();
        }
        if self.buffer.last() == Some(&b'\r') {
            self.buffer.pop();
        }
        let text = std::str::from_utf8(&self.buffer)
            .map_err(|_| Error::format(self.line, "row is not UTF-8"))?;
        Ok(Some(text))
    }

    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        if self.ended {
            return Ok(None);
        }
        let line_number = self.line + 1;
        let Some(line) = self.line()? else {
            self.ended = true;
            return Ok(None);
        };
        if let Some(values) = line.strip_prefix("# end,") {
            let values = numbers::<3>(values).map_err(|why| Error::format(line_number, why))?;
            let footer = Footer {
                submitted: values[0],
                written: values[1],
                dropped: values[2],
            };
            footer
                .validate()
                .map_err(|why| Error::format(line_number, why))?;
            if footer.written != self.frames
                || self
                    .previous
                    .is_some_and(|frame| frame.sequence >= footer.submitted)
            {
                return Err(Error::format(
                    line_number,
                    "footer disagrees with recorded frames",
                ));
            }
            if self.line()?.is_some() {
                return Err(Error::format(self.line, "data follows capture footer"));
            }
            self.footer = Some(footer);
            self.ended = true;
            return Ok(None);
        }
        let frame =
            Frame::from_values(numbers::<12>(line).map_err(|why| Error::format(line_number, why))?)
                .map_err(|why| Error::format(line_number, why))?;
        validate_order(self.previous, frame).map_err(|why| Error::format(line_number, why))?;
        self.previous = Some(frame);
        self.frames += 1;
        Ok(Some(frame))
    }

    pub fn complete(&self) -> bool {
        self.ended && self.footer.is_some()
    }
    pub fn frames_read(&self) -> u64 {
        self.frames
    }
}

fn numbers<const N: usize>(line: &str) -> Result<[u64; N], &'static str> {
    let mut result = [0; N];
    let mut fields = line.split(',');
    for value in &mut result {
        let text = fields.next().ok_or("too few columns")?;
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err("counter must be an unsigned decimal integer");
        }
        *value = text.parse().map_err(|_| "counter overflows u64")?;
    }
    if fields.next().is_some() {
        return Err("too many columns");
    }
    Ok(result)
}

#[cfg(test)]
#[path = "codec_tests.rs"]
mod tests;
