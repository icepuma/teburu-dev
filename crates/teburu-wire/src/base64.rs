//! Strict standard Base64 (RFC 4648) encoding and decoding over the `base64` crate.
//!
//! Encoding and decoding delegate to the `base64` crate's standard padded
//! [`Engine`](::base64::Engine) (`STANDARD`), which uses the RFC 4648 `A–Z`, `a–z`,
//! `0–9`, `+`, `/` alphabet with canonical `=` padding and rejects invalid
//! characters, misplaced or missing padding, whitespace, and non-zero trailing bits.
//! This module adds only the wire crate's resource limits and error types.

use std::fmt;
use std::io::{self, Write};

use ::base64::Engine as _;
use ::base64::engine::general_purpose::STANDARD;
use ::base64::write::EncoderWriter;

/// Resource limits for Base64 decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Base64Limits {
    /// Maximum accepted encoded input length in bytes.
    pub max_encoded_bytes: usize,
    /// Maximum accepted decoded output length in bytes.
    pub max_decoded_bytes: usize,
}

impl Base64Limits {
    /// Default limits: 512 MiB encoded input and 384 MiB decoded output.
    pub const DEFAULT: Self = Self {
        max_encoded_bytes: 512 * 1024 * 1024,
        max_decoded_bytes: 384 * 1024 * 1024,
    };
}

impl Default for Base64Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Error returned when Base64 input exceeds limits or is not canonical Base64.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base64Error {
    /// Encoded input length exceeds [`Base64Limits::max_encoded_bytes`].
    InputTooLarge {
        /// The configured limit that was exceeded.
        limit: usize,
        /// The actual encoded input length in bytes.
        actual: usize,
    },
    /// Decoded output length would exceed [`Base64Limits::max_decoded_bytes`].
    OutputTooLarge {
        /// The configured limit that was exceeded.
        limit: usize,
        /// The decoded output length in bytes.
        actual: usize,
    },
    /// The `base64` crate rejected the input.
    Decode(::base64::DecodeError),
}

impl fmt::Display for Base64Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { limit, actual } => {
                write!(
                    formatter,
                    "encoded input of {actual} bytes exceeds maximum of {limit} bytes"
                )
            }
            Self::OutputTooLarge { limit, actual } => {
                write!(
                    formatter,
                    "decoded output of {actual} bytes exceeds maximum of {limit} bytes"
                )
            }
            Self::Decode(source) => source.fmt(formatter),
        }
    }
}

impl std::error::Error for Base64Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InputTooLarge { .. } | Self::OutputTooLarge { .. } => None,
            Self::Decode(source) => Some(source),
        }
    }
}

impl From<::base64::DecodeError> for Base64Error {
    fn from(source: ::base64::DecodeError) -> Self {
        Self::Decode(source)
    }
}

/// Error from streaming decode to a writer, which may fail with an I/O error.
#[derive(Debug)]
pub enum Base64StreamError {
    /// The input failed Base64 validation before any output was written.
    Base64(Base64Error),
    /// The underlying writer failed.
    Io(io::Error),
}

impl fmt::Display for Base64StreamError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base64(error) => error.fmt(formatter),
            Self::Io(error) => write!(formatter, "failed to write Base64 output: {error}"),
        }
    }
}

impl std::error::Error for Base64StreamError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Base64(error) => Some(error),
            Self::Io(error) => Some(error),
        }
    }
}

impl From<Base64Error> for Base64StreamError {
    fn from(error: Base64Error) -> Self {
        Self::Base64(error)
    }
}

impl From<io::Error> for Base64StreamError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Encodes `input` as standard padded Base64.
#[must_use]
pub fn encode(input: &[u8]) -> String {
    STANDARD.encode(input)
}

/// Streams the standard padded Base64 encoding of `input` into `writer`.
///
/// # Errors
///
/// Returns any error produced by `writer`.
pub fn encode_to_writer<W: Write + ?Sized>(input: &[u8], writer: &mut W) -> io::Result<()> {
    let mut encoder = EncoderWriter::new(writer, &STANDARD);
    encoder.write_all(input)?;
    encoder.finish()?;
    Ok(())
}

/// Decodes standard padded Base64 using [`Base64Limits::DEFAULT`].
///
/// # Errors
///
/// Returns a [`Base64Error`] if `input` is not canonical standard padded Base64 or
/// exceeds the default limits.
pub fn decode(input: &str) -> Result<Vec<u8>, Base64Error> {
    decode_bytes_with_limits(input.as_bytes(), &Base64Limits::DEFAULT)
}

/// Decodes standard padded Base64 using explicit limits.
///
/// # Errors
///
/// Returns a [`Base64Error`] if `input` is not canonical standard padded Base64 or
/// exceeds `limits`.
pub fn decode_with_limits(input: &str, limits: &Base64Limits) -> Result<Vec<u8>, Base64Error> {
    decode_bytes_with_limits(input.as_bytes(), limits)
}

/// Decodes standard padded Base64 from bytes using [`Base64Limits::DEFAULT`].
///
/// # Errors
///
/// Returns a [`Base64Error`] if `input` is not canonical standard padded Base64 or
/// exceeds the default limits.
pub fn decode_bytes(input: &[u8]) -> Result<Vec<u8>, Base64Error> {
    decode_bytes_with_limits(input, &Base64Limits::DEFAULT)
}

/// Decodes standard padded Base64 from bytes using explicit limits.
///
/// # Errors
///
/// Returns a [`Base64Error`] if `input` is not canonical standard padded Base64 or
/// exceeds `limits`.
pub fn decode_bytes_with_limits(
    input: &[u8],
    limits: &Base64Limits,
) -> Result<Vec<u8>, Base64Error> {
    check_decode_limits(input, limits)?;
    STANDARD.decode(input).map_err(Base64Error::Decode)
}

fn check_decode_limits(input: &[u8], limits: &Base64Limits) -> Result<(), Base64Error> {
    if input.len() > limits.max_encoded_bytes {
        return Err(Base64Error::InputTooLarge {
            limit: limits.max_encoded_bytes,
            actual: input.len(),
        });
    }
    let full_quanta = input.len() / 4;
    let remainder = input.len() % 4;
    let decoded_len = if remainder == 0 {
        let padding = input
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'=')
            .count()
            .min(2);
        full_quanta.saturating_mul(3).saturating_sub(padding)
    } else {
        full_quanta.saturating_add(1).saturating_mul(3)
    };
    if decoded_len > limits.max_decoded_bytes {
        return Err(Base64Error::OutputTooLarge {
            limit: limits.max_decoded_bytes,
            actual: decoded_len,
        });
    }
    Ok(())
}

/// Validates and decodes standard padded Base64 from a `str` directly to `writer`.
///
/// Validation completes before the first output byte is written. On success, returns the
/// number of decoded bytes written. If the writer fails, some output may already have
/// been written.
///
/// # Errors
///
/// Returns [`Base64StreamError::Base64`] for invalid input or limit violations, or
/// [`Base64StreamError::Io`] if `writer` fails.
pub fn decode_to_writer<W: Write + ?Sized>(
    input: &str,
    writer: &mut W,
    limits: &Base64Limits,
) -> Result<usize, Base64StreamError> {
    let decoded = decode_with_limits(input, limits)?;
    writer.write_all(&decoded)?;
    Ok(decoded.len())
}
