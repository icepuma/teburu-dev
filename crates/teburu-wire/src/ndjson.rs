//! Newline-delimited JSON (NDJSON) streaming helpers.
//!
//! Each record is exactly one canonical JSON value on a single line, terminated by
//! `\n` (LF). The decoder also accepts `\r\n` (CRLF); a final line may omit the trailing
//! newline. Blank or whitespace-only lines, lines longer than
//! [`NdjsonLimits::max_line_bytes`], and malformed JSON are rejected with one-based line
//! numbers. The canonical JSON writer never emits raw line breaks (control characters
//! are escaped), so every encoded record occupies exactly one line.
//!
//! Each line is parsed with [`serde_json`] via [`crate::json::parse_bytes`], so
//! duplicate object keys follow serde_json semantics (the last value wins).

use std::io::{self, BufRead, Write};

use serde::Serialize;

use crate::json::{self, JsonError, JsonLimits, JsonValue};

/// Configurable limits for NDJSON decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NdjsonLimits {
    /// Limits passed to the JSON parser for each line.
    pub json: JsonLimits,
    /// Maximum record length in bytes, excluding the trailing `\n` and an optional `\r`
    /// belonging to a CRLF terminator.
    pub max_line_bytes: usize,
}

impl NdjsonLimits {
    /// Default limits: JSON defaults and a 64 MiB maximum line length.
    pub const DEFAULT: Self = Self {
        json: JsonLimits::DEFAULT,
        max_line_bytes: 64 * 1024 * 1024,
    };
}

impl Default for NdjsonLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// An error encountered while reading or decoding NDJSON.
#[derive(Debug)]
pub enum NdjsonError {
    /// The underlying reader failed while reading a line.
    Io {
        /// One-based NDJSON line number being read when the error occurred.
        line: usize,
        /// The underlying I/O error.
        source: io::Error,
    },
    /// A line exceeded [`NdjsonLimits::max_line_bytes`].
    LineTooLong {
        /// One-based NDJSON line number.
        line: usize,
        /// The configured maximum line length in bytes.
        limit: usize,
    },
    /// A line was empty or contained only JSON whitespace.
    BlankLine {
        /// One-based NDJSON line number.
        line: usize,
    },
    /// A line was not valid JSON within [`NdjsonLimits::json`].
    InvalidJson {
        /// One-based NDJSON line number.
        line: usize,
        /// The JSON error, with offset/column relative to the start of the line.
        source: JsonError,
    },
}

impl NdjsonError {
    /// Returns the one-based NDJSON line number associated with this error.
    #[must_use]
    pub const fn line(&self) -> usize {
        match self {
            Self::Io { line, .. }
            | Self::LineTooLong { line, .. }
            | Self::BlankLine { line }
            | Self::InvalidJson { line, .. } => *line,
        }
    }
}

impl std::fmt::Display for NdjsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { line, source } => {
                write!(f, "I/O error on NDJSON line {line}: {source}")
            }
            Self::LineTooLong { line, limit } => {
                write!(
                    f,
                    "NDJSON line {line} exceeds maximum length of {limit} bytes"
                )
            }
            Self::BlankLine { line } => write!(f, "NDJSON line {line} is blank"),
            Self::InvalidJson { line, source } => {
                write!(f, "invalid JSON on NDJSON line {line}: {source}")
            }
        }
    }
}

impl std::error::Error for NdjsonError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::InvalidJson { source, .. } => Some(source),
            Self::LineTooLong { .. } | Self::BlankLine { .. } => None,
        }
    }
}

/// Streaming NDJSON reader over any [`BufRead`].
///
/// Iteration yields one `Result<JsonValue, NdjsonError>` per record. After an error,
/// the iterator is fused and yields `None` for all subsequent calls.
#[derive(Debug)]
pub struct NdjsonReader<R> {
    reader: R,
    limits: NdjsonLimits,
    next_line: usize,
    finished: bool,
    buffer: Vec<u8>,
}

impl<R: BufRead> NdjsonReader<R> {
    /// Creates a reader using [`NdjsonLimits::DEFAULT`].
    pub fn new(reader: R) -> Self {
        Self::with_limits(reader, NdjsonLimits::DEFAULT)
    }

    /// Creates a reader with explicit limits.
    pub fn with_limits(reader: R, limits: NdjsonLimits) -> Self {
        Self {
            reader,
            limits,
            next_line: 1,
            finished: false,
            buffer: Vec::new(),
        }
    }

    /// Reads the next JSON value, or returns `Ok(None)` at end of input.
    ///
    /// Once an error is returned, `finished` is set and all later calls return
    /// `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns an [`NdjsonError`] on I/O failure, oversized line, blank line, or invalid
    /// JSON.
    pub fn read_value(&mut self) -> Result<Option<JsonValue>, NdjsonError> {
        match self.read_next() {
            Ok(value) => Ok(value),
            Err(error) => {
                self.finished = true;
                Err(error)
            }
        }
    }

    /// Returns a shared reference to the underlying reader.
    pub fn get_ref(&self) -> &R {
        &self.reader
    }

    /// Returns a mutable reference to the underlying reader.
    pub fn get_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// Consumes the reader and returns the underlying reader.
    pub fn into_inner(self) -> R {
        self.reader
    }

    pub(crate) fn read_typed<T: serde::de::DeserializeOwned>(
        &mut self,
    ) -> Result<Option<T>, NdjsonError> {
        match self.read_next_typed() {
            Ok(value) => Ok(value),
            Err(error) => {
                self.finished = true;
                Err(error)
            }
        }
    }

    fn read_next_typed<T: serde::de::DeserializeOwned>(
        &mut self,
    ) -> Result<Option<T>, NdjsonError> {
        let Some(line) = self.read_next_line()? else {
            return Ok(None);
        };
        let parsed = json::from_slice_direct(&self.buffer, &self.limits.json);
        self.buffer.clear();
        match parsed {
            Ok(value) => {
                self.next_line += 1;
                Ok(Some(value))
            }
            Err(source) => Err(NdjsonError::InvalidJson { line, source }),
        }
    }

    fn read_next_line(&mut self) -> Result<Option<usize>, NdjsonError> {
        if self.finished {
            return Ok(None);
        }
        let line = self.next_line;
        let has_line = if let Some(()) = self.read_line(line)? {
            true
        } else {
            self.finished = true;
            false
        };
        if !has_line {
            return Ok(None);
        }
        if self
            .buffer
            .iter()
            .all(|&byte| matches!(byte, b' ' | b'\t' | b'\r'))
        {
            return Err(NdjsonError::BlankLine { line });
        }
        Ok(Some(line))
    }

    fn read_next(&mut self) -> Result<Option<JsonValue>, NdjsonError> {
        let Some(line) = self.read_next_line()? else {
            return Ok(None);
        };
        let parsed = json::parse_bytes(&self.buffer, &self.limits.json);
        self.buffer.clear();
        match parsed {
            Ok(value) => {
                self.next_line += 1;
                Ok(Some(value))
            }
            Err(source) => Err(NdjsonError::InvalidJson { line, source }),
        }
    }

    /// Reads one physically delimited line into `self.buffer`, stripping a trailing LF
    /// and an optional CR directly before it. Returns `Ok(None)` at clean EOF.
    fn read_line(&mut self, line: usize) -> Result<Option<()>, NdjsonError> {
        self.buffer.clear();
        let limit = self.limits.max_line_bytes;
        let overflow_limit = limit.saturating_add(1);
        loop {
            let available = match self.reader.fill_buf() {
                Ok(buffer) => buffer,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(source) => {
                    return Err(NdjsonError::Io { line, source });
                }
            };
            if available.is_empty() {
                if self.buffer.is_empty() {
                    return Ok(None);
                }
                if self.buffer.len() > limit {
                    return Err(NdjsonError::LineTooLong { line, limit });
                }
                return Ok(Some(()));
            }
            if let Some(newline) = available.iter().position(|&byte| byte == b'\n') {
                let raw_len = self.buffer.len().saturating_add(newline);
                let ends_with_cr = if newline > 0 {
                    available.get(newline - 1) == Some(&b'\r')
                } else {
                    self.buffer.last() == Some(&b'\r')
                };
                let content_len = if ends_with_cr {
                    raw_len.saturating_sub(1)
                } else {
                    raw_len
                };
                if content_len > limit {
                    return Err(NdjsonError::LineTooLong { line, limit });
                }
                let Some(segment) = available.get(..newline) else {
                    return Err(NdjsonError::LineTooLong { line, limit });
                };
                self.buffer.extend_from_slice(segment);
                self.reader.consume(newline + 1);
                if self.buffer.last() == Some(&b'\r') {
                    self.buffer.pop();
                }
                return Ok(Some(()));
            }
            let total = self.buffer.len().saturating_add(available.len());
            if total > overflow_limit {
                return Err(NdjsonError::LineTooLong { line, limit });
            }
            let consume_len = available.len();
            let Some(segment) = available.get(..consume_len) else {
                return Err(NdjsonError::LineTooLong { line, limit });
            };
            self.buffer.extend_from_slice(segment);
            self.reader.consume(consume_len);
        }
    }
}

impl<R: BufRead> Iterator for NdjsonReader<R> {
    type Item = Result<JsonValue, NdjsonError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.read_value() {
            Ok(Some(value)) => Some(Ok(value)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }
}

/// Streaming NDJSON writer over any [`Write`].
#[derive(Debug)]
pub struct NdjsonWriter<W> {
    writer: W,
}

impl<W: Write> NdjsonWriter<W> {
    /// Creates a writer around `writer`.
    pub fn new(writer: W) -> Self {
        Self { writer }
    }

    /// Writes one canonical JSON value followed by `\n`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if `value` cannot be serialized as canonical JSON or the
    /// underlying writer fails.
    pub fn write_value<T: Serialize + ?Sized>(&mut self, value: &T) -> io::Result<()> {
        json::write_canonical(value, &mut self.writer).map_err(io::Error::from)?;
        self.writer.write_all(b"\n")
    }

    /// Writes an iterator of values, one per line.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if any value cannot be serialized as canonical JSON or the
    /// underlying writer fails.
    pub fn write_values<'a, I, T>(&mut self, values: I) -> io::Result<()>
    where
        I: IntoIterator<Item = &'a T>,
        T: Serialize + 'a,
    {
        for value in values {
            self.write_value(value)?;
        }
        Ok(())
    }

    /// Flushes the underlying writer.
    ///
    /// # Errors
    ///
    /// Returns any error produced by the underlying writer.
    pub fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }

    /// Returns a shared reference to the underlying writer.
    pub fn get_ref(&self) -> &W {
        &self.writer
    }

    /// Returns a mutable reference to the underlying writer.
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// Consumes the writer and returns the underlying writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

/// Writes the canonical JSON encoding of `value` followed by `\n` to `writer`.
///
/// # Errors
///
/// Returns an I/O error if `value` cannot be serialized as canonical JSON or `writer`
/// fails.
pub fn encode_line<T: Serialize + ?Sized, W: Write + ?Sized>(
    value: &T,
    writer: &mut W,
) -> io::Result<()> {
    json::write_canonical(value, writer).map_err(io::Error::from)?;
    writer.write_all(b"\n")
}

/// Encodes a slice of values as NDJSON bytes (each line terminated by `\n`).
#[must_use]
pub fn encode_lines(values: &[JsonValue]) -> Vec<u8> {
    let mut output = Vec::new();
    for value in values {
        if encode_line(value, &mut output).is_err() {
            return Vec::new();
        }
    }
    output
}

/// Decodes every value from a `BufRead` source using explicit limits.
///
/// # Errors
///
/// Returns the first [`NdjsonError`] encountered.
pub fn decode_all<R: BufRead>(
    reader: R,
    limits: &NdjsonLimits,
) -> Result<Vec<JsonValue>, NdjsonError> {
    NdjsonReader::with_limits(reader, *limits).collect()
}

/// Decodes every value from an in-memory NDJSON byte slice using explicit limits.
///
/// # Errors
///
/// Returns the first [`NdjsonError`] encountered.
pub fn decode_slice(input: &[u8], limits: &NdjsonLimits) -> Result<Vec<JsonValue>, NdjsonError> {
    decode_all(std::io::Cursor::new(input), limits)
}
