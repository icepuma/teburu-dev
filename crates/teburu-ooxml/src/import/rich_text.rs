//! Shared rich-text collector for shared strings (`si`, `t`, `rPh`) and
//! inline strings (`is`, `t`, `rPh`).
//!
//! Text inside `<t>` elements is concatenated; phonetic runs wrapped in
//! `<rPh>` are ignored, along with formatting properties.

use quick_xml::events::Event;

use crate::error::OoxmlResult;
use crate::xml::append_xml_text;

#[derive(Debug, Default)]
pub(crate) struct RichTextCollector {
    text: String,
    rph_depth: Option<u32>,
    t_depth: Option<u32>,
}

impl RichTextCollector {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) {
        self.text.clear();
        self.rph_depth = None;
        self.t_depth = None;
    }

    pub(crate) fn on_start(&mut self, local: &str, depth: u32) {
        if local == "rPh" {
            if self.rph_depth.is_none() {
                self.rph_depth = Some(depth);
            }
        } else if local == "t" && self.rph_depth.is_none() && self.t_depth.is_none() {
            self.t_depth = Some(depth);
        }
    }

    pub(crate) fn on_end(&mut self, local: &str, depth: u32) {
        if local == "t" && self.t_depth == Some(depth) {
            self.t_depth = None;
        }
        if local == "rPh" && self.rph_depth == Some(depth) {
            self.rph_depth = None;
        }
    }

    pub(crate) fn collecting(&self) -> bool {
        self.t_depth.is_some() && self.rph_depth.is_none()
    }

    pub(crate) fn append_event(
        &mut self,
        part: &str,
        event: &Event<'_>,
        position: u64,
    ) -> OoxmlResult<()> {
        if self.collecting() {
            append_xml_text(part, event, position, &mut self.text)?;
        }
        Ok(())
    }

    pub(crate) fn take_text(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}
