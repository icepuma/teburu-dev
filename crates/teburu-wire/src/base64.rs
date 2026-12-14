//! Strict standard Base64 (RFC 4648) encoding and decoding.
//!
//! The codec uses the standard `A–Z`, `a–z`, `0–9`, `+`, `/` alphabet with mandatory
//! `=` padding, and no whitespace or line wrapping. Decoding is strict: invalid
//! characters, misplaced or missing padding, impossible lengths, and non-zero trailing
//! bits are rejected with the byte offset of the problem.
//!
//! Encoding streams through a small fixed-size stack buffer and never allocates
//! intermediate output. Decoding validates the whole input before writing a single
//! output byte, so malformed input never produces partial output (unless an underlying
//! writer fails with an I/O error).

use std::convert::Infallible;
use std::fmt;
use std::io::{self, Write};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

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

/// Category of a Base64 decoding error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base64ErrorKind {
    /// Encoded input length exceeds [`Base64Limits::max_encoded_bytes`].
    InputTooLarge {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// Decoded output length would exceed [`Base64Limits::max_decoded_bytes`].
    OutputTooLarge {
        /// The configured limit that was exceeded.
        limit: usize,
    },
    /// Input length is not a multiple of four.
    InvalidLength,
    /// A byte outside the standard Base64 alphabet and `=` was found.
    InvalidCharacter,
    /// `=` padding appeared in an invalid position or in an invalid quantity.
    InvalidPadding,
    /// The unused low bits of the final data character were not zero.
    TrailingBits,
}

impl fmt::Display for Base64ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { limit } => {
                write!(f, "encoded input exceeds maximum of {limit} bytes")
            }
            Self::OutputTooLarge { limit } => {
                write!(f, "decoded output exceeds maximum of {limit} bytes")
            }
            Self::InvalidLength => f.write_str("encoded input length is not a multiple of 4"),
            Self::InvalidCharacter => f.write_str("invalid Base64 character"),
            Self::InvalidPadding => f.write_str("invalid Base64 padding"),
            Self::TrailingBits => f.write_str("non-zero trailing bits in final Base64 quantum"),
        }
    }
}

/// A strict Base64 decode error with the byte offset of the problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Base64Error {
    kind: Base64ErrorKind,
    offset: usize,
}

impl Base64Error {
    const fn new(kind: Base64ErrorKind, offset: usize) -> Self {
        Self { kind, offset }
    }

    /// Returns the category of the error.
    #[must_use]
    pub const fn kind(&self) -> Base64ErrorKind {
        self.kind
    }

    /// Returns the zero-based byte offset where the error was detected.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for Base64Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte offset {}", self.kind, self.offset)
    }
}

impl std::error::Error for Base64Error {}

/// Error from streaming decode to a writer, which may fail with an I/O error.
#[derive(Debug)]
pub enum Base64StreamError {
    /// The input failed Base64 validation before any output was written.
    Base64(Base64Error),
    /// The underlying writer failed.
    Io(io::Error),
}

impl fmt::Display for Base64StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base64(error) => error.fmt(f),
            Self::Io(error) => write!(f, "failed to write Base64 output: {error}"),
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
    let full = input.len() / 3;
    let remainder = input.len() % 3;
    let capacity = full
        .saturating_mul(4)
        .saturating_add(if remainder == 0 { 0 } else { 4 });
    let mut output = Vec::with_capacity(capacity);
    // Writing into a Vec cannot fail.
    if encode_to_writer(input, &mut output).is_err() {
        return String::new();
    }
    String::from_utf8(output).unwrap_or_default()
}

/// Streams the standard padded Base64 encoding of `input` into `writer`.
///
/// Uses a fixed 1024-byte stack buffer and does not allocate.
///
/// # Errors
///
/// Returns any error produced by `writer`.
pub fn encode_to_writer<W: Write + ?Sized>(input: &[u8], writer: &mut W) -> io::Result<()> {
    const CHUNK: usize = 1024;
    let mut buffer = [0u8; CHUNK];
    let mut len = 0usize;
    let (chunks, remainder) = input.as_chunks::<3>();
    for chunk in chunks {
        let [a, b, c] = *chunk;
        let value = (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c);
        let quad = [
            ALPHABET
                .get(((value >> 18) & 0x3F) as usize)
                .copied()
                .unwrap_or(b'A'),
            ALPHABET
                .get(((value >> 12) & 0x3F) as usize)
                .copied()
                .unwrap_or(b'A'),
            ALPHABET
                .get(((value >> 6) & 0x3F) as usize)
                .copied()
                .unwrap_or(b'A'),
            ALPHABET
                .get((value & 0x3F) as usize)
                .copied()
                .unwrap_or(b'A'),
        ];
        if len + 4 > CHUNK {
            writer.write_all(&buffer[..len])?;
            len = 0;
        }
        if let Some(destination) = buffer.get_mut(len..len + 4) {
            destination.copy_from_slice(&quad);
            len += 4;
        }
    }
    if !remainder.is_empty() {
        let first = remainder.first().copied().unwrap_or(0);
        let quad = match remainder.len() {
            1 => [
                ALPHABET
                    .get(usize::from(first >> 2))
                    .copied()
                    .unwrap_or(b'A'),
                ALPHABET
                    .get(usize::from((first & 0x03) << 4))
                    .copied()
                    .unwrap_or(b'A'),
                b'=',
                b'=',
            ],
            _ => {
                let second = remainder.get(1).copied().unwrap_or(0);
                [
                    ALPHABET
                        .get(usize::from(first >> 2))
                        .copied()
                        .unwrap_or(b'A'),
                    ALPHABET
                        .get(usize::from(((first & 0x03) << 4) | (second >> 4)))
                        .copied()
                        .unwrap_or(b'A'),
                    ALPHABET
                        .get(usize::from((second & 0x0F) << 2))
                        .copied()
                        .unwrap_or(b'A'),
                    b'=',
                ]
            }
        };
        if len + 4 > CHUNK {
            writer.write_all(&buffer[..len])?;
            len = 0;
        }
        if let Some(destination) = buffer.get_mut(len..len + 4) {
            destination.copy_from_slice(&quad);
            len += 4;
        }
    }
    if len > 0 {
        writer.write_all(&buffer[..len])?;
    }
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
    let decoded_len = scan_validate(input, limits)?;
    let mut output = Vec::with_capacity(decoded_len);
    let result = decode_chunks(input, |chunk| {
        output.extend_from_slice(chunk);
        Ok::<(), Infallible>(())
    });
    match result {
        Ok(()) => Ok(output),
        Err(never) => match never {},
    }
}

/// Validates and decodes standard padded Base64 from a `str` directly to `writer`.
///
/// Validation completes before the first output byte is written. On success, returns the
/// number of decoded bytes written. If the writer fails, some output may already have
/// been written.
///
/// # Errors
///
/// Returns [`Base64StreamError::Base64`] for invalid input, or
/// [`Base64StreamError::Io`] if `writer` fails.
pub fn decode_to_writer<W: Write + ?Sized>(
    input: &str,
    writer: &mut W,
    limits: &Base64Limits,
) -> Result<usize, Base64StreamError> {
    let bytes = input.as_bytes();
    let decoded_len = scan_validate(bytes, limits)?;
    decode_chunks(bytes, |chunk| {
        writer.write_all(chunk).map_err(Base64StreamError::Io)
    })?;
    Ok(decoded_len)
}

fn sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn sextet_unchecked(byte: u8) -> u8 {
    sextet(byte).unwrap_or(0)
}

fn data_sextet(byte: u8, offset: usize) -> Result<u8, Base64Error> {
    if byte == b'=' {
        return Err(Base64Error::new(Base64ErrorKind::InvalidPadding, offset));
    }
    sextet(byte).ok_or_else(|| Base64Error::new(Base64ErrorKind::InvalidCharacter, offset))
}

fn scan_validate(input: &[u8], limits: &Base64Limits) -> Result<usize, Base64Error> {
    if input.len() > limits.max_encoded_bytes {
        return Err(Base64Error::new(
            Base64ErrorKind::InputTooLarge {
                limit: limits.max_encoded_bytes,
            },
            limits.max_encoded_bytes,
        ));
    }
    let remainder = input.len() % 4;
    if remainder != 0 {
        return Err(Base64Error::new(
            Base64ErrorKind::InvalidLength,
            input.len() - remainder,
        ));
    }
    if input.is_empty() {
        return Ok(0);
    }
    let last_start = input.len() - 4;
    for (offset, &byte) in input.iter().take(last_start).enumerate() {
        if sextet(byte).is_none() {
            let kind = if byte == b'=' {
                Base64ErrorKind::InvalidPadding
            } else {
                Base64ErrorKind::InvalidCharacter
            };
            return Err(Base64Error::new(kind, offset));
        }
    }
    let Some(last) = input.get(last_start..) else {
        return Err(Base64Error::new(Base64ErrorKind::InvalidLength, last_start));
    };
    let Ok(bytes) = <[u8; 4]>::try_from(last) else {
        return Err(Base64Error::new(Base64ErrorKind::InvalidLength, last_start));
    };
    let [c0, c1, c2, c3] = bytes;
    data_sextet(c0, last_start)?;
    let v1 = data_sextet(c1, last_start + 1)?;
    let tail_bytes = if c2 == b'=' {
        if c3 != b'=' {
            return Err(Base64Error::new(
                Base64ErrorKind::InvalidPadding,
                last_start + 2,
            ));
        }
        if (v1 & 0x0F) != 0 {
            return Err(Base64Error::new(
                Base64ErrorKind::TrailingBits,
                last_start + 1,
            ));
        }
        1usize
    } else {
        let v2 = match sextet(c2) {
            Some(value) => value,
            None => {
                return Err(Base64Error::new(
                    Base64ErrorKind::InvalidCharacter,
                    last_start + 2,
                ));
            }
        };
        if c3 == b'=' {
            if (v2 & 0x03) != 0 {
                return Err(Base64Error::new(
                    Base64ErrorKind::TrailingBits,
                    last_start + 2,
                ));
            }
            2usize
        } else {
            if sextet(c3).is_none() {
                return Err(Base64Error::new(
                    Base64ErrorKind::InvalidCharacter,
                    last_start + 3,
                ));
            }
            3usize
        }
    };
    let full_quanta = last_start / 4;
    let full_bytes = full_quanta.checked_mul(3).ok_or_else(|| {
        Base64Error::new(
            Base64ErrorKind::OutputTooLarge {
                limit: limits.max_decoded_bytes,
            },
            0,
        )
    })?;
    let decoded_len = full_bytes.checked_add(tail_bytes).ok_or_else(|| {
        Base64Error::new(
            Base64ErrorKind::OutputTooLarge {
                limit: limits.max_decoded_bytes,
            },
            0,
        )
    })?;
    if decoded_len > limits.max_decoded_bytes {
        return Err(Base64Error::new(
            Base64ErrorKind::OutputTooLarge {
                limit: limits.max_decoded_bytes,
            },
            0,
        ));
    }
    Ok(decoded_len)
}

fn decode_chunks<E>(input: &[u8], mut emit: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
    const OUT_CHUNK: usize = 768;
    let mut buffer = [0u8; OUT_CHUNK];
    let mut len = 0usize;
    let (chunks, _remainder) = input.as_chunks::<4>();
    for chunk in chunks {
        let [c0, c1, c2, c3] = *chunk;
        let v0 = sextet_unchecked(c0);
        let v1 = sextet_unchecked(c1);
        let (first, second, third, count) = if c3 == b'=' {
            if c2 == b'=' {
                (((v0 << 2) | (v1 >> 4)), 0u8, 0u8, 1usize)
            } else {
                let v2 = sextet_unchecked(c2);
                let b0 = (v0 << 2) | (v1 >> 4);
                let b1 = ((v1 & 0x0F) << 4) | (v2 >> 2);
                (b0, b1, 0u8, 2usize)
            }
        } else {
            let v2 = sextet_unchecked(c2);
            let v3 = sextet_unchecked(c3);
            let b0 = (v0 << 2) | (v1 >> 4);
            let b1 = ((v1 & 0x0F) << 4) | (v2 >> 2);
            let b2 = ((v2 & 0x03) << 6) | v3;
            (b0, b1, b2, 3usize)
        };
        if len + count > buffer.len() {
            emit(&buffer[..len])?;
            len = 0;
        }
        let Some(destination) = buffer.get_mut(len..len + count) else {
            continue;
        };
        if count >= 1
            && let Some(slot) = destination.get_mut(0)
        {
            *slot = first;
        }
        if count >= 2
            && let Some(slot) = destination.get_mut(1)
        {
            *slot = second;
        }
        if count >= 3
            && let Some(slot) = destination.get_mut(2)
        {
            *slot = third;
        }
        len += count;
    }
    if len > 0 {
        emit(&buffer[..len])?;
    }
    Ok(())
}
