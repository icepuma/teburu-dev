//! Shared-strings table parsing (`xl/sharedStrings.xml`).
//!
//! Plain `<si><t>...</t></si>` strings and rich-text runs
//! (`<si><r><t>...</t></r>...</si>`) are concatenated in document order;
//! phonetic `<rPh>` runs are stored separately.

use quick_xml::events::Event;
use std::collections::BTreeMap;
use std::sync::Arc;
use teburu_core::{Limits, sheet::SharedText};

use crate::error::{OoxmlError, OoxmlResult};
use crate::import::rich_text::RichTextCollector;
use crate::xml::read_xml_events;

#[derive(Debug, Clone, Default)]
pub(crate) struct SharedStrings {
    pub(crate) entries: SharedText,
    pub(crate) guides: BTreeMap<u64, Arc<str>>,
}

impl SharedStrings {
    pub(crate) fn empty() -> Self {
        Self::default()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn get(&self, index: u64) -> Option<&str> {
        let index = usize::try_from(index).ok()?;
        self.entries.get(index)
    }
}

pub(crate) fn parse_shared_strings(
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<SharedStrings> {
    let mut entries = Vec::new();
    let mut guides = BTreeMap::new();
    let mut root_checked = false;
    let mut in_si_depth: Option<u32> = None;
    let mut collector = RichTextCollector::new();

    read_xml_events(part, xml, limits, |event, depth, position| match event {
        Event::Start(element) | Event::Empty(element) => {
            let is_empty = matches!(event, Event::Empty(_));
            let local = element.local_name().into_inner();
            if depth == 1 {
                if root_checked {
                    return Err(OoxmlError::InvalidSharedStrings {
                        part: part.to_owned(),
                        detail: "multiple root elements".to_owned(),
                    });
                }
                root_checked = true;
                if local != "sst" {
                    return Err(OoxmlError::InvalidSharedStrings {
                        part: part.to_owned(),
                        detail: format!("expected <sst> root element, found <{local}>"),
                    });
                }
                return Ok(());
            }
            if local == "si" {
                if in_si_depth.is_some() {
                    return Err(OoxmlError::InvalidSharedStrings {
                        part: part.to_owned(),
                        detail: "nested <si> elements are not allowed".to_owned(),
                    });
                }
                collector.reset();
                if is_empty {
                    entries.push(String::new());
                } else {
                    in_si_depth = Some(depth);
                }
                return Ok(());
            }
            if in_si_depth.is_some() && !is_empty {
                collector.on_start(part, element, depth, position)?;
            }
            Ok(())
        }
        Event::End(element) => {
            let local = element.local_name().into_inner();
            if let Some(si_depth) = in_si_depth {
                if local == "si" && depth == si_depth {
                    if let Some(guide) = collector.take_phonetic() {
                        guides.insert(entries.len() as u64, guide);
                    }
                    entries.push(collector.take_text());
                    in_si_depth = None;
                } else {
                    collector.on_end(local, depth);
                }
            }
            Ok(())
        }
        Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
            if in_si_depth.is_some() {
                collector.append_event(part, event, position)?;
            }
            Ok(())
        }
        _ => Ok(()),
    })?;

    if !root_checked {
        return Err(OoxmlError::InvalidSharedStrings {
            part: part.to_owned(),
            detail: "missing <sst> root element".to_owned(),
        });
    }
    Ok(SharedStrings {
        entries: SharedText::new(entries),
        guides,
    })
}
