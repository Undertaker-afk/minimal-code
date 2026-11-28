//! Raw stdout/stderr bytes, split into lines and stamped with the time they completed.
//!
//! Shaping (ANSI strip, compressors, `out://`) belongs to `mc-shape`. This crate
//! only records what the process wrote.

use std::time::Duration;

/// Which pipe a line came from. A PTY has a single stream, reported as stdout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// One line (or a trailing partial flushed when the process exits).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputLine {
    /// Milliseconds since the process started.
    pub at_ms: u64,
    pub stream: Stream,
    /// Raw bytes. A finished line includes its trailing `\n` (and a preceding `\r` when present).
    pub bytes: Vec<u8>,
    /// The process exited (or the buffer was capped) before a newline arrived.
    pub partial: bool,
}

/// Lines in arrival order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub lines: Vec<OutputLine>,
}

impl Output {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn stdout_bytes(&self) -> Vec<u8> {
        self.bytes_of(Stream::Stdout)
    }

    pub fn stderr_bytes(&self) -> Vec<u8> {
        self.bytes_of(Stream::Stderr)
    }

    /// Interleaved raw bytes, in line order.
    pub fn all_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for line in &self.lines {
            out.extend_from_slice(&line.bytes);
        }
        out
    }

    /// Lossy UTF-8 of [`Self::all_bytes`].
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.all_bytes()).into_owned()
    }

    fn bytes_of(&self, stream: Stream) -> Vec<u8> {
        let mut out = Vec::new();
        for line in &self.lines {
            if line.stream == stream {
                out.extend_from_slice(&line.bytes);
            }
        }
        out
    }
}

/// Per-stream line buffer. Not thread-safe; the supervisor owns one of each.
pub struct Assembler {
    stream: Stream,
    buf: Vec<u8>,
}

/// A single partial larger than this is emitted and the buffer resets, so a
/// binary stream without newlines cannot grow without bound.
const MAX_PARTIAL: usize = 1024 * 1024;

impl Assembler {
    pub fn new(stream: Stream) -> Self {
        Self {
            stream,
            buf: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8], elapsed: Duration) -> Vec<OutputLine> {
        self.buf.extend_from_slice(bytes);
        let mut lines = Vec::new();
        while let Some(idx) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=idx).collect();
            lines.push(self.line(line, false, elapsed));
        }
        if self.buf.len() > MAX_PARTIAL {
            let line = std::mem::take(&mut self.buf);
            lines.push(self.line(line, true, elapsed));
        }
        lines
    }

    /// Remaining bytes with no newline. Clears the buffer.
    pub fn flush_partial(&mut self, elapsed: Duration) -> Option<OutputLine> {
        if self.buf.is_empty() {
            None
        } else {
            let line = std::mem::take(&mut self.buf);
            Some(self.line(line, true, elapsed))
        }
    }

    fn line(&self, bytes: Vec<u8>, partial: bool, elapsed: Duration) -> OutputLine {
        OutputLine {
            at_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            stream: self.stream,
            bytes,
            partial,
        }
    }
}

/// Text of a line without a trailing CR/LF, for notify matching.
pub fn line_text(bytes: &[u8]) -> String {
    let mut end = bytes.len();
    if end > 0 && bytes[end - 1] == b'\n' {
        end -= 1;
    }
    if end > 0 && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_across_chunks_and_keeps_crlf() {
        let mut asm = Assembler::new(Stream::Stdout);
        let first = asm.push(b"hel", Duration::from_millis(5));
        assert!(first.is_empty());
        let second = asm.push(b"lo\r\nwor", Duration::from_millis(9));
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].bytes, b"hello\r\n");
        assert!(!second[0].partial);
        assert_eq!(second[0].at_ms, 9);
        assert_eq!(second[0].stream, Stream::Stdout);
        let rest = asm
            .flush_partial(Duration::from_millis(12))
            .expect("partial");
        assert_eq!(rest.bytes, b"wor");
        assert!(rest.partial);
        assert_eq!(rest.at_ms, 12);
    }

    #[test]
    fn stderr_is_labelled() {
        let mut asm = Assembler::new(Stream::Stderr);
        let lines = asm.push(b"err\n", Duration::from_millis(1));
        assert_eq!(lines[0].stream, Stream::Stderr);
    }

    #[test]
    fn output_text_interleaves_in_order() {
        let output = Output {
            lines: vec![
                OutputLine {
                    at_ms: 1,
                    stream: Stream::Stdout,
                    bytes: b"out\n".to_vec(),
                    partial: false,
                },
                OutputLine {
                    at_ms: 2,
                    stream: Stream::Stderr,
                    bytes: b"err\n".to_vec(),
                    partial: false,
                },
            ],
        };
        assert_eq!(output.text(), "out\nerr\n");
        assert_eq!(output.stdout_bytes(), b"out\n");
        assert_eq!(output.stderr_bytes(), b"err\n");
    }
}
