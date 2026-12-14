//! Legacy code-page and UTF-16LE decoding helpers for MS-OVBA text.

use encoding_rs::Encoding;

use crate::error::{VbaError, VbaResult};

/// Resolves a Windows code page identifier to an `encoding_rs` encoding.
pub(crate) fn encoding_for(codepage: u16) -> VbaResult<&'static Encoding> {
    codepage::to_encoding(codepage).ok_or(VbaError::UnsupportedCodepage { codepage })
}

/// Decodes MBCS bytes with a project code page, reporting replacement errors.
pub(crate) fn decode_mbcs(codepage: u16, bytes: &[u8]) -> VbaResult<(String, bool)> {
    let encoding = encoding_for(codepage)?;
    let (decoded, _encoding_used, had_errors) = encoding.decode(bytes);
    Ok((decoded.into_owned(), had_errors))
}

/// Encodes text into a legacy code page, rejecting unrepresentable text.
pub(crate) fn encode_mbcs(codepage: u16, text: &str) -> Result<Vec<u8>, VbaError> {
    let encoding = encoding_for(codepage)?;
    let (encoded, _used, had_errors) = encoding.encode(text);
    if had_errors {
        return Err(VbaError::DirParse {
            offset: 0,
            detail: format!("text cannot be represented in code page {codepage}"),
        });
    }
    Ok(encoded.into_owned())
}

/// Decodes a UTF-16LE byte sequence (no BOM required) lossily.
pub(crate) fn decode_utf16le_lossy(bytes: &[u8]) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let pairs = bytes.as_chunks::<2>().0;
    let units = pairs
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    Some(
        char::decode_utf16(units)
            .map(|result| result.unwrap_or('\u{FFFD}'))
            .collect(),
    )
}

/// Encodes text as UTF-16LE bytes without a BOM.
pub(crate) fn encode_utf16le(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len().saturating_mul(2));
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}
