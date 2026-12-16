//! Worksheet event input. Keep the decompressor and one XML event buffered.
//! ZIP integrity is checked on the original bytes, before any transcoding.

use std::io::{self, BufRead, BufReader, Cursor, Read};

use quick_xml::events::Event;
use quick_xml::reader::Reader;
use teburu_core::Limits;

use super::{XmlEncoding, XmlState, configure};
use crate::error::{OoxmlError, OoxmlResult};

pub(crate) fn read_xml_stream(
    part: &str,
    input: &mut dyn Read,
    limits: &Limits,
    mut on_event: impl FnMut(&Event<'_>, u32, u64, &mut &[u8]) -> OoxmlResult<()>,
) -> OoxmlResult<()> {
    // A ZIP reader may return short reads even inside the BOM.
    let mut prefix = [0; 4];
    let mut n = 0;
    while n < prefix.len() {
        let count = input
            .read(&mut prefix[n..])
            .map_err(|e| xml_error(part, n, e))?;
        if count == 0 {
            break;
        }
        n += count;
    }
    let (encoding, skip) = XmlEncoding::detect(part, &prefix[..n])?;
    let mut raw = prefix[skip..n].chain(input);
    let mut utf16;
    let decoded: &mut dyn Read = if encoding.is_utf16() {
        utf16 = Utf16Reader {
            part,
            base: skip as u64,
            input: raw,
            little: encoding == XmlEncoding::Utf16Le,
            decoded: Cursor::default(),
        };
        &mut utf16
    } else {
        &mut raw
    };
    let mut reader = Reader::from_reader(BufReader::with_capacity(64 * 1024, decoded));
    configure(&mut reader);
    let mut state = XmlState::default();
    let mut buf = Vec::new();
    let mut offset = skip;
    loop {
        buf.clear();
        let start = reader.buffer_position();
        let event = reader.read_event_into(&mut buf).map_err(|e| {
            if let quick_xml::Error::Io(err) = &e
                && let Some(original) = err
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<OoxmlError>())
            {
                return original.clone();
            }
            let at = if encoding.is_utf16() {
                offset
            } else {
                skip + reader.error_position() as usize
            };
            xml_error(part, at, e)
        })?;
        let Some(depth) = state.accept(part, limits, &event, encoding, offset)? else {
            return Ok(());
        };
        // Only offer buffered UTF-8 bytes after a row start or cell end. A handler
        // may consume complete, balanced worksheet cells (two additional levels).
        // BinaryStream keeps quick-xml's byte position in sync.
        if ((depth == 3 && matches!(event, Event::Start(_)))
            || (depth == 4 && matches!(event, Event::End(_))))
            && limits.max_xml_depth >= 5
            && !encoding.is_utf16()
        {
            let mut rest = reader.get_ref().buffer();
            let available = rest.len();
            on_event(&event, depth, offset as u64, &mut rest)?;
            let skipped = available - rest.len();
            reader.stream().consume(skipped);
        } else {
            on_event(&event, depth, offset as u64, &mut &[][..])?;
        }
        let consumed = (reader.buffer_position() - start) as usize;
        offset += if encoding.is_utf16() {
            // Delimiters omitted by quick-xml are ASCII. All multi-byte
            // characters are in the event buffer.
            let text = std::str::from_utf8(&buf).map_err(|e| xml_error(part, offset, e))?;
            (consumed.saturating_sub(buf.len()) + text.encode_utf16().count()) * 2
        } else {
            consumed
        };
    }
}

fn xml_error(part: &str, offset: usize, error: impl std::fmt::Display) -> OoxmlError {
    OoxmlError::Xml {
        part: part.to_owned(),
        offset: offset as u64,
        detail: error.to_string(),
    }
}

struct Utf16Reader<'a, R> {
    part: &'a str,
    base: u64,
    input: R,
    little: bool,
    decoded: Cursor<Vec<u8>>,
}

impl<R: Read> Read for Utf16Reader<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.decoded.position() < self.decoded.get_ref().len() as u64 {
            return self.decoded.read(out);
        }
        let mut bytes = Vec::with_capacity(8194);
        self.input.by_ref().take(8192).read_to_end(&mut bytes)?;
        if bytes.is_empty() {
            return Ok(0);
        }
        // Keep surrogate pairs together even when the input ends a chunk
        // between the two code units.
        if let Some(pair) = bytes.last_chunk::<2>() {
            let last = if self.little {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            };
            if (0xd800..=0xdbff).contains(&last) {
                self.input.by_ref().take(2).read_to_end(&mut bytes)?;
            }
        }
        let text =
            super::decode_utf16(self.part, &bytes, 0, self.little).map_err(|mut error| {
                if let OoxmlError::Xml { offset, .. } = &mut error {
                    *offset += self.base;
                }
                io::Error::new(io::ErrorKind::InvalidData, error)
            })?;
        self.base += bytes.len() as u64;
        self.decoded = Cursor::new(text.into_bytes());
        self.decoded.read(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ShortReads<'a>(&'a [u8]);

    impl Read for ShortReads<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(1);
            self.0.read(&mut out[..n])
        }
    }

    #[test]
    fn short_reads_keep_raw_positions_across_encodings() {
        let start = "<a>é中🚀&amp;<!--ß--><![CDATA[あ]]>";
        let text = format!("{start}<b/></a>");
        for (encoding, bom) in [
            (XmlEncoding::Utf8, &[][..]),
            (XmlEncoding::Utf8Bom, &[0xef, 0xbb, 0xbf]),
            (XmlEncoding::Utf16Le, &[0xff, 0xfe]),
            (XmlEncoding::Utf16Be, &[0xfe, 0xff]),
            (XmlEncoding::Utf16Le, &[]),
            (XmlEncoding::Utf16Be, &[]),
        ] {
            let mut xml = bom.to_vec();
            xml.extend(encoding.encode_str(&text));
            let mut position = None;
            read_xml_stream(
                "sheet",
                &mut ShortReads(&xml),
                &Limits::default(),
                |event, depth, offset, _| {
                    if matches!(event, Event::Empty(_)) {
                        assert_eq!(depth, 2);
                        position = Some(offset);
                    }
                    Ok(())
                },
            )
            .expect("valid XML");
            assert_eq!(
                position,
                Some((bom.len() + encoding.encode_str(start).len()) as u64),
                "{encoding:?}"
            );
        }
    }

    #[test]
    fn malformed_streams_are_rejected_even_outside_cell_values() {
        for bytes in [
            &b"<a/><!--\xff-->"[..],
            b"\xff\xfe<\0a\0/\0>\0\x00",
            b"\xfe\xff\x00<\x00a\x00>\xd8\x00\x00<\x00/\x00a\x00>",
            b"\xff\xfe\x00\x00",
            b"<!DOCTYPE sheet><sheet/>",
            b"<a/><b/>",
            b"<a><b></a>",
        ] {
            assert!(
                read_xml_stream(
                    "sheet",
                    &mut ShortReads(bytes),
                    &Limits::default(),
                    |_, _, _, _| Ok(())
                )
                .is_err()
            );
        }
    }

    #[test]
    fn utf16_chunks_preserve_split_surrogates_and_error_offsets() {
        let text = format!("<a>{}🚀</a>", "x".repeat(4092));
        for encoding in [XmlEncoding::Utf16Le, XmlEncoding::Utf16Be] {
            let mut xml = encoding.encode_str(&text);
            read_xml_stream(
                "sheet",
                &mut xml.as_slice(),
                &Limits::default(),
                |_, _, _, _| Ok(()),
            )
            .expect("split pair");
            xml.push(0);
            let error = read_xml_stream(
                "sheet",
                &mut xml.as_slice(),
                &Limits::default(),
                |_, _, _, _| Ok(()),
            )
            .expect_err("odd size");
            assert!(
                matches!(error, OoxmlError::Xml { part, offset, .. } if part == "sheet" && offset == xml.len() as u64)
            );
        }
    }

    #[test]
    fn text_can_cross_multiple_input_buffers() {
        let value = "水".repeat(50_000);
        let xml = format!("<a>{value}</a>");
        let mut actual = String::new();
        read_xml_stream(
            "sheet",
            &mut xml.as_bytes(),
            &Limits::default(),
            |event, _, _, _| {
                if let Event::Text(text) = event {
                    actual.push_str(text.as_ref());
                }
                Ok(())
            },
        )
        .expect("large event");
        assert_eq!(actual, value);
    }
}
