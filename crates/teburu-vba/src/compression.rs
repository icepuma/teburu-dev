//! MS-OVBA compressed-container decompression and compression (section 2.4.1).
//!
//! The implementation is written from the MS-OVBA specification. A
//! [`CompressedContainer`] starts with the one-byte signature `0x01` followed
//! by one or more [`CompressedChunk`] records. Each chunk starts with a
//! two-byte little-endian header:
//!
//! - bits 0..=11: chunk size minus 3 (total chunk bytes, including header);
//! - bits 12..=14: signature `0b011`;
//! - bit 15: compressed flag (`1` = token sequences, `0` = raw 4096 bytes).
//!
//! Copy tokens use a variable bit split derived from the number of bytes
//! already produced in the current decompressed chunk (CopyToken Help).
//!
//! [`CompressedContainer`]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ovba/546208ab-f2c1-42af-962c-e4c920890c8b
//! [`CompressedChunk`]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-ovba/f1b0ac3a-d6f8-4487-8e96-5c318d0c5462

use std::collections::HashMap;
use std::fmt;

/// Signature byte at the start of every `CompressedContainer`.
pub const CONTAINER_SIGNATURE: u8 = 0x01;

/// Maximum number of decompressed bytes represented by one compressed chunk.
pub const MAX_CHUNK_DECOMPRESSED: usize = 4096;

/// Maximum encoded size of one compressed chunk (header included).
pub const MAX_CHUNK_ENCODED: usize = 4098;

/// Minimum encoded size of one compressed chunk.
pub const MIN_CHUNK_ENCODED: usize = 3;

/// Reason a compressed container was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompressionError {
    /// The input is empty and therefore lacks the `0x01` container signature.
    MissingSignature,
    /// The first byte was not the `0x01` compressed-container signature.
    InvalidSignature {
        /// Byte offset of the offending byte.
        offset: usize,
        /// Byte value found at `offset`.
        found: u8,
    },
    /// Input ended before a two-byte chunk header could be read.
    TruncatedHeader {
        /// Byte offset of the partial header.
        offset: usize,
    },
    /// A chunk header did not carry the required `0b011` signature bits.
    InvalidChunkSignature {
        /// Byte offset of the chunk header.
        offset: usize,
        /// The three signature bits that were found.
        signature: u8,
    },
    /// A raw (uncompressed) chunk did not declare the mandatory full size.
    InvalidRawChunkSize {
        /// Byte offset of the chunk header.
        offset: usize,
        /// Declared total chunk size in bytes.
        chunk_size: usize,
    },
    /// A chunk declared more bytes than remain in the container.
    TruncatedChunk {
        /// Byte offset of the chunk header.
        offset: usize,
        /// Declared chunk size in bytes.
        declared: usize,
        /// Bytes remaining from the chunk header to the end of input.
        available: usize,
    },
    /// A copy token was declared but fewer than two token bytes remained.
    TruncatedCopyToken {
        /// Byte offset of the missing copy token.
        offset: usize,
    },
    /// A copy token referenced bytes before the start of the chunk.
    CopyOffsetOutOfBounds {
        /// Byte offset of the copy token.
        offset: usize,
        /// Decoded copy distance.
        distance: usize,
        /// Number of bytes already produced in the current chunk.
        produced: usize,
    },
    /// A chunk attempted to produce more than 4096 decompressed bytes.
    ChunkOutputExceeded {
        /// Byte offset of the offending chunk or token.
        offset: usize,
        /// Maximum permitted bytes per chunk.
        limit: usize,
    },
    /// The complete decompressed output would exceed the configured limit.
    OutputLimitExceeded {
        /// Requested decompressed size in bytes.
        size: usize,
        /// Configured maximum output size in bytes.
        limit: usize,
    },
}

impl fmt::Display for CompressionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSignature => {
                formatter.write_str("compressed container is empty (missing 0x01 signature)")
            }
            Self::InvalidSignature { offset, found } => write!(
                formatter,
                "invalid compressed-container signature 0x{found:02X} at offset {offset}"
            ),
            Self::TruncatedHeader { offset } => {
                write!(
                    formatter,
                    "truncated compressed chunk header at offset {offset}"
                )
            }
            Self::InvalidChunkSignature { offset, signature } => write!(
                formatter,
                "invalid compressed chunk signature 0b{signature:03b} at offset {offset}"
            ),
            Self::InvalidRawChunkSize { offset, chunk_size } => write!(
                formatter,
                "raw compressed chunk at offset {offset} has size {chunk_size}, expected 4098"
            ),
            Self::TruncatedChunk {
                offset,
                declared,
                available,
            } => write!(
                formatter,
                "compressed chunk at offset {offset} declares {declared} bytes but only {available} remain"
            ),
            Self::TruncatedCopyToken { offset } => {
                write!(formatter, "truncated copy token at offset {offset}")
            }
            Self::CopyOffsetOutOfBounds {
                offset,
                distance,
                produced,
            } => write!(
                formatter,
                "copy token at offset {offset} references distance {distance} with only {produced} bytes produced"
            ),
            Self::ChunkOutputExceeded { offset, limit } => write!(
                formatter,
                "compressed chunk at offset {offset} exceeds {limit} decompressed bytes"
            ),
            Self::OutputLimitExceeded { size, limit } => {
                write!(formatter, "decompressed size {size} exceeds limit {limit}")
            }
        }
    }
}

impl std::error::Error for CompressionError {}

/// Decompresses an MS-OVBA compressed container with a strict output bound.
///
/// Returns an empty vector for an empty chunk list (`[0x01]`).
///
/// # Errors
///
/// Returns [`CompressionError`] for a missing/invalid signature, malformed or
/// truncated chunk headers/data, invalid copy tokens, chunk output over 4096
/// bytes, or total output exceeding `max_output`.
pub fn decompress(data: &[u8], max_output: usize) -> Result<Vec<u8>, CompressionError> {
    let Some(&signature) = data.first() else {
        return Err(CompressionError::MissingSignature);
    };
    if signature != CONTAINER_SIGNATURE {
        return Err(CompressionError::InvalidSignature {
            offset: 0,
            found: signature,
        });
    }

    let mut output = Vec::new();
    let mut position = 1usize;
    while position < data.len() {
        let chunk_start = position;
        if data.len() - position < 2 {
            return Err(CompressionError::TruncatedHeader {
                offset: chunk_start,
            });
        }
        let header = u16::from_le_bytes([data[position], data[position + 1]]);
        let chunk_size = usize::from(header & 0x0FFF) + 3;
        let signature_bits = ((header >> 12) & 0x7) as u8;
        if signature_bits != 0b011 {
            return Err(CompressionError::InvalidChunkSignature {
                offset: chunk_start,
                signature: signature_bits,
            });
        }
        let compressed_flag = (header >> 15) & 1;
        let available = data.len() - chunk_start;
        if chunk_size > available {
            return Err(CompressionError::TruncatedChunk {
                offset: chunk_start,
                declared: chunk_size,
                available,
            });
        }
        let chunk_end = chunk_start + chunk_size;
        let payload_start = chunk_start + 2;

        if compressed_flag == 0 {
            if chunk_size != MAX_CHUNK_ENCODED {
                return Err(CompressionError::InvalidRawChunkSize {
                    offset: chunk_start,
                    chunk_size,
                });
            }
            let payload_len = chunk_end - payload_start;
            ensure_output_limit(output.len(), payload_len, max_output)?;
            output.extend_from_slice(&data[payload_start..chunk_end]);
        } else {
            let chunk = decompress_compressed_chunk(
                data,
                payload_start,
                chunk_end,
                chunk_start,
                max_output.saturating_sub(output.len()),
            )?;
            ensure_output_limit(output.len(), chunk.len(), max_output)?;
            output.extend_from_slice(&chunk);
        }
        position = chunk_end;
    }

    Ok(output)
}

fn ensure_output_limit(
    current: usize,
    additional: usize,
    limit: usize,
) -> Result<(), CompressionError> {
    let size = current.saturating_add(additional);
    if size > limit {
        return Err(CompressionError::OutputLimitExceeded { size, limit });
    }
    Ok(())
}

fn decompress_compressed_chunk(
    data: &[u8],
    payload_start: usize,
    chunk_end: usize,
    chunk_start: usize,
    chunk_limit: usize,
) -> Result<Vec<u8>, CompressionError> {
    let mut chunk = Vec::new();
    let mut position = payload_start;
    while position < chunk_end {
        let flag_byte = data[position];
        position += 1;
        if position >= chunk_end {
            // MS-OVBA's TokenSequence procedure reads the flag byte and then
            // decodes tokens only while bytes remain; a final lone flag byte
            // is tolerated by real-world writers.
            continue;
        }
        for bit in 0..8u8 {
            if position >= chunk_end {
                break;
            }
            if (flag_byte >> bit) & 1 == 0 {
                if chunk.len() >= MAX_CHUNK_DECOMPRESSED {
                    return Err(CompressionError::ChunkOutputExceeded {
                        offset: chunk_start,
                        limit: MAX_CHUNK_DECOMPRESSED,
                    });
                }
                if chunk.len() >= chunk_limit {
                    return Err(CompressionError::OutputLimitExceeded {
                        size: chunk.len() + 1,
                        limit: chunk_limit,
                    });
                }
                chunk.push(data[position]);
                position += 1;
            } else {
                let token_offset = position;
                if chunk_end - position < 2 {
                    return Err(CompressionError::TruncatedCopyToken {
                        offset: token_offset,
                    });
                }
                let token = u16::from_le_bytes([data[position], data[position + 1]]);
                position += 2;
                let produced = chunk.len();
                if produced == 0 {
                    return Err(CompressionError::CopyOffsetOutOfBounds {
                        offset: token_offset,
                        distance: usize::from(token >> 4) + 1,
                        produced,
                    });
                }
                let bit_count = copy_token_bit_count(produced);
                let length_mask = 0xFFFFu16 >> bit_count;
                let offset_mask = !length_mask;
                let length = usize::from(token & length_mask) + 3;
                let offset = usize::from((token & offset_mask) >> (16 - bit_count)) + 1;
                if offset > produced {
                    return Err(CompressionError::CopyOffsetOutOfBounds {
                        offset: token_offset,
                        distance: offset,
                        produced,
                    });
                }
                let new_len = produced.saturating_add(length);
                if new_len > MAX_CHUNK_DECOMPRESSED {
                    return Err(CompressionError::ChunkOutputExceeded {
                        offset: token_offset,
                        limit: MAX_CHUNK_DECOMPRESSED,
                    });
                }
                if new_len > chunk_limit {
                    return Err(CompressionError::OutputLimitExceeded {
                        size: new_len,
                        limit: chunk_limit,
                    });
                }
                for _ in 0..length {
                    let byte = chunk[chunk.len() - offset];
                    chunk.push(byte);
                }
            }
        }
    }
    Ok(chunk)
}

/// Computes the CopyToken bit split (`BitCount`) for a number of produced
/// bytes in the current decompressed chunk.
fn copy_token_bit_count(produced: usize) -> u16 {
    debug_assert!(produced > 0);
    let bits = if produced <= 1 {
        0
    } else {
        (usize::BITS - (produced - 1).leading_zeros()) as u16
    };
    bits.max(4)
}

/// Compresses bytes into a valid MS-OVBA compressed container.
///
/// Compressed chunks use LZ copy tokens where beneficial and fall back to raw
/// chunks (or split final chunks) when token overhead would exceed the
/// container's per-chunk size bound.
#[must_use]
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut output = vec![CONTAINER_SIGNATURE];
    if data.is_empty() {
        return output;
    }
    for chunk in data.chunks(MAX_CHUNK_DECOMPRESSED) {
        compress_chunk(chunk, &mut output);
    }
    output
}

fn compress_chunk(chunk: &[u8], output: &mut Vec<u8>) {
    if chunk.is_empty() {
        return;
    }
    let tokens = encode_tokens(chunk);
    if tokens.len() <= MAX_CHUNK_ENCODED - 2 {
        let size_minus_three = (tokens.len() + 2 - 3) as u16;
        let header = 0xB000u16 | size_minus_three;
        output.extend_from_slice(&header.to_le_bytes());
        output.extend_from_slice(&tokens);
    } else if chunk.len() == MAX_CHUNK_DECOMPRESSED {
        // Uncompressed chunk: mandatory 4098-byte encoding (header 0x3FFF).
        output.extend_from_slice(&0x3FFFu16.to_le_bytes());
        output.extend_from_slice(chunk);
    } else {
        // A partial chunk whose token stream exceeds the 4096-byte bound is
        // split into smaller chunks; decompression concatenates chunks.
        let mid = chunk.len() / 2;
        compress_chunk(&chunk[..mid], output);
        compress_chunk(&chunk[mid..], output);
    }
}

fn encode_tokens(chunk: &[u8]) -> Vec<u8> {
    let mut tokens = Vec::new();
    let mut flag_index = 0usize;
    let mut flag_bit = 0u8;
    let mut positions: HashMap<[u8; 3], Vec<usize>> = HashMap::new();
    let mut position = 0usize;

    while position < chunk.len() {
        let best_match = if position + 2 < chunk.len() {
            let key = [chunk[position], chunk[position + 1], chunk[position + 2]];
            find_match(chunk, position, &key, &positions)
        } else {
            None
        };

        if flag_bit == 0 {
            flag_index = tokens.len();
            tokens.push(0);
        }

        if let Some((match_pos, length)) = best_match {
            let offset = position - match_pos;
            let bit_count = copy_token_bit_count(position);
            let length_mask = 0xFFFFu16 >> bit_count;
            let max_length = (usize::from(length_mask) + 3).min(4095);
            let length = length.min(max_length).min(chunk.len() - position);
            let encoded_length = (length - 3) as u16;
            let encoded_offset = (offset - 1) as u16;
            let token = (encoded_offset << (16 - bit_count)) | encoded_length;
            tokens[flag_index] |= 1 << flag_bit;
            tokens.extend_from_slice(&token.to_le_bytes());
            for step in position..position + length {
                insert_position(chunk, step, &mut positions);
            }
            position += length;
        } else {
            tokens.push(chunk[position]);
            insert_position(chunk, position, &mut positions);
            position += 1;
        }
        flag_bit = (flag_bit + 1) & 7;
    }

    tokens
}

fn find_match(
    chunk: &[u8],
    position: usize,
    key: &[u8; 3],
    positions: &HashMap<[u8; 3], Vec<usize>>,
) -> Option<(usize, usize)> {
    let candidates = positions.get(key)?;
    let bit_count = copy_token_bit_count(position);
    let length_mask = 0xFFFFu16 >> bit_count;
    let max_length = (usize::from(length_mask) + 3)
        .min(4095)
        .min(chunk.len() - position);
    let mut best: Option<(usize, usize)> = None;
    for &candidate in candidates.iter().rev().take(64) {
        if candidate >= position {
            continue;
        }
        let mut length = 0usize;
        while length < max_length
            && candidate + length < chunk.len()
            && chunk[candidate + length] == chunk[position + length]
        {
            length += 1;
        }
        if length >= 3 {
            match best {
                Some((best_pos, best_len))
                    if length > best_len || (length == best_len && candidate > best_pos) =>
                {
                    best = Some((candidate, length));
                }
                None => best = Some((candidate, length)),
                _ => {}
            }
        }
    }
    best
}

fn insert_position(chunk: &[u8], position: usize, positions: &mut HashMap<[u8; 3], Vec<usize>>) {
    if position + 2 < chunk.len() {
        let key = [chunk[position], chunk[position + 1], chunk[position + 2]];
        let entry = positions.entry(key).or_default();
        if entry.len() >= 64 {
            entry.remove(0);
        }
        entry.push(position);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_byte_required() {
        assert_eq!(decompress(&[], 10), Err(CompressionError::MissingSignature));
        assert_eq!(
            decompress(&[0x02], 10),
            Err(CompressionError::InvalidSignature {
                offset: 0,
                found: 0x02
            })
        );
    }

    #[test]
    fn empty_container_roundtrips() {
        let compressed = compress(b"");
        assert_eq!(compressed, vec![CONTAINER_SIGNATURE]);
        assert_eq!(decompress(&compressed, 0), Ok(Vec::new()));
    }

    #[test]
    fn raw_chunk_spec_vector() {
        // Signature 0x01 + uncompressed chunk header 0x3FFF + 4096 raw bytes.
        let mut data = vec![CONTAINER_SIGNATURE, 0xFF, 0x3F];
        let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        data.extend_from_slice(&payload);
        assert_eq!(decompress(&data, 4096), Ok(payload));
        let mut short = data.clone();
        short[2] = 0x3E;
        assert!(matches!(
            decompress(&short, 4096),
            Err(CompressionError::InvalidRawChunkSize { .. })
        ));
    }

    #[test]
    fn known_compressed_chunk_vector() {
        // Hand-encoded chunk: literal "ABC" then a copy of distance 3 length 3
        // ("ABCABC") using the 4-bit offset / 12-bit length split at produced=3.
        // Tokens: literal 0x41, literal 0x42, literal 0x43,
        // copy token: offset-1=2 -> <<12 = 0x2000, length-3=0 -> 0x2000.
        let mut chunk_data = vec![0b0000_1000u8, b'A', b'B', b'C', 0x00, 0x20];
        // Note: flag bit 3 marks the fourth token as a copy token.
        let total_size = chunk_data.len() + 2;
        let header = 0xB000u16 | ((total_size - 3) as u16);
        let mut container = vec![CONTAINER_SIGNATURE];
        container.extend_from_slice(&header.to_le_bytes());
        container.append(&mut chunk_data);
        assert_eq!(decompress(&container, 100), Ok(b"ABCABC".to_vec()));
    }

    #[test]
    fn roundtrip_varied_inputs() {
        let cases: Vec<Vec<u8>> = vec![
            b"Attribute VB_Name = \"Module1\"\r\n".to_vec(),
            b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_vec(),
            vec![0u8; 5000],
            (0..9000u32)
                .map(|i| (i.wrapping_mul(31) % 251) as u8)
                .collect(),
            (0..4096u32).map(|i| (i % 256) as u8).collect(),
        ];
        for case in cases {
            let compressed = compress(&case);
            assert_eq!(decompress(&compressed, case.len()), Ok(case));
        }
    }

    #[test]
    fn rejects_truncated_and_invalid_chunks() {
        let compressed = compress(b"hello hello hello hello hello");
        for end in 0..compressed.len() {
            let _ = decompress(&compressed[..end], 1024);
        }
        let mut bad = compressed.clone();
        bad[1] ^= 0x80;
        assert!(matches!(
            decompress(&bad, 1024),
            Err(CompressionError::InvalidChunkSignature { .. })
                | Err(CompressionError::TruncatedChunk { .. })
                | Err(CompressionError::InvalidRawChunkSize { .. })
        ));
    }

    #[test]
    fn enforces_output_limit() {
        let compressed = compress(b"0123456789abcdef");
        assert_eq!(
            decompress(&compressed, 15),
            Err(CompressionError::OutputLimitExceeded {
                size: 16,
                limit: 15
            })
        );
    }

    #[test]
    fn rejects_out_of_bounds_copy_token() {
        // Literal 'A' followed by copy with distance 2 when only 1 byte exists.
        let total = 2 + 1 + 1 + 2;
        let header = 0xB000u16 | ((total - 3) as u16);
        let mut container = vec![CONTAINER_SIGNATURE];
        container.extend_from_slice(&header.to_le_bytes());
        container.push(0b0000_0010); // token 2 is copy
        container.push(b'A');
        // At produced=1 the split is 4-bit offset / 12-bit length:
        // offset value 1 => distance 2, length field 0 => copy 3 bytes.
        let token = 1u16 << 12;
        container.extend_from_slice(&token.to_le_bytes());
        assert!(matches!(
            decompress(&container, 100),
            Err(CompressionError::CopyOffsetOutOfBounds {
                distance: 2,
                produced: 1,
                ..
            })
        ));
    }

    #[test]
    fn recompresses_repeated_text_compactly() {
        let input = "hello hello hello hello hello hello".as_bytes();
        let compressed = compress(input);
        assert!(compressed.len() < input.len());
        assert_eq!(decompress(&compressed, input.len()), Ok(input.to_vec()));
    }
}
