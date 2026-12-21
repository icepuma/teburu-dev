//! Shared rich-text collector for shared strings (`si`, `t`, `rPh`) and
//! inline strings (`is`, `t`, `rPh`).
//!
//! Collect base text and phonetic runs separately in document order.

use quick_xml::events::{BytesStart, Event};

use crate::error::{OoxmlError, OoxmlResult};
use crate::xml::{append_xml_text, attribute_local_value};

#[derive(Debug, Default)]
pub(crate) struct RichTextCollector {
    text: String,
    phonetic: String,
    base_byte: usize,
    base_units: usize,
    rph_depth: Option<u32>,
    t_depth: Option<u32>,
    t_start: usize,
}

impl RichTextCollector {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) {
        self.text.clear();
        self.phonetic.clear();
        self.base_byte = 0;
        self.base_units = 0;
        self.rph_depth = None;
        self.t_depth = None;
    }

    pub(crate) fn on_start(
        &mut self,
        part: &str,
        element: &BytesStart<'_>,
        depth: u32,
        position: u64,
    ) -> OoxmlResult<()> {
        match element.local_name().into_inner() {
            "rPh" => {
                let invalid = || OoxmlError::Xml {
                    part: part.into(),
                    offset: position,
                    detail: "Invalid or overlapping phonetic span".into(),
                };
                if self.rph_depth.is_some() {
                    return Err(invalid());
                }
                let offset = |key| {
                    attribute_local_value(part, element, key, position)?
                        .map(|v| v.trim().parse::<usize>().map_err(|_| invalid()))
                        .transpose()
                };
                let (start, end) = match (offset("sb")?, offset("eb")?) {
                    (Some(start), Some(end)) if start < end => (start, end),
                    // Older producers can omit both bounds on a whole-cell guide.
                    (None, None) if self.base_byte == 0 => (0, self.text.encode_utf16().count()),
                    _ => return Err(invalid()),
                };
                let previous = self.base_byte;
                self.advance_to(start).ok_or_else(invalid)?;
                self.phonetic.push_str(&self.text[previous..self.base_byte]);
                self.advance_to(end).ok_or_else(invalid)?;
                self.rph_depth = Some(depth);
            }
            "t" if self.t_depth.is_none() => {
                self.t_depth = Some(depth);
                self.t_start = self.target().len();
            }
            _ => {}
        }
        Ok(())
    }

    // Runs are ordered and disjoint. Walk the base text only once, without
    // building a UTF-16 copy or accepting a boundary inside a surrogate pair.
    fn advance_to(&mut self, target: usize) -> Option<()> {
        while self.base_units < target {
            let ch = self.text[self.base_byte..].chars().next()?;
            self.base_units += ch.len_utf16();
            self.base_byte += ch.len_utf8();
        }
        (self.base_units == target).then_some(())
    }

    pub(crate) fn on_end(&mut self, local: &str, depth: u32) {
        if local == "t" && self.t_depth == Some(depth) {
            self.t_depth = None;
            let start = self.t_start;
            crate::xstring::decode(self.target(), start);
        }
        if local == "rPh" && self.rph_depth == Some(depth) {
            self.rph_depth = None;
        }
    }

    fn target(&mut self) -> &mut String {
        if self.rph_depth.is_some() {
            &mut self.phonetic
        } else {
            &mut self.text
        }
    }

    pub(crate) fn collecting(&self) -> bool {
        self.t_depth.is_some()
    }

    pub(crate) fn append_event(
        &mut self,
        part: &str,
        event: &Event<'_>,
        position: u64,
    ) -> OoxmlResult<()> {
        if self.collecting() {
            append_xml_text(part, event, position, self.target())?;
        }
        Ok(())
    }

    pub(crate) fn take_phonetic(&mut self) -> Option<std::sync::Arc<str>> {
        if self.phonetic.is_empty() {
            return None;
        }
        self.phonetic.push_str(&self.text[self.base_byte..]);
        Some(std::mem::take(&mut self.phonetic).into())
    }

    pub(crate) fn take_text(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}
