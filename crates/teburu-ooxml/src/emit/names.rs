//! Patch only the character data of an existing defined name.
use crate::error::{OoxmlError, OoxmlResult};
use crate::lossless::{RawEditSet, escape_xml_text};
use crate::worksheet::{NamespaceScope, is_spreadsheet_namespace, split_qname};
use crate::xml::{attribute_value, visit_xml_events};
use quick_xml::events::Event;
use teburu_core::{Limits, WorkbookDocument};

pub(super) fn patch_names(
    document: &WorkbookDocument,
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<Vec<u8>> {
    let invalid = || OoxmlError::InvalidWorkbook {
        part: part.to_owned(),
        detail: "cannot safely match edited defined names to workbook XML".to_owned(),
    };
    let workbook = document.workbook();
    let changes = document.changed_name_indices();
    let mut scopes = NamespaceScope::new();
    let mut root = None;
    let mut container = false;
    let mut index = 0;
    let mut count = 0;
    let mut pending = None;
    let mut edits = None;
    visit_xml_events(part, xml, limits, |event, depth, span| {
        match event {
            Event::Start(element) | Event::Empty(element) => {
                if pending.is_some() {
                    return Err(invalid());
                }
                scopes.push_frame(part, element, span.raw_start)?;
                let (prefix, local) =
                    split_qname(part, element.name().into_inner(), span.raw_start)?;
                let ns = scopes.resolve(prefix.unwrap_or(""));
                let empty = matches!(event, Event::Empty(_));
                if depth == 1 {
                    if local != "workbook" || !is_spreadsheet_namespace(ns) {
                        return Err(invalid());
                    }
                    root = ns.map(str::to_owned);
                } else if depth == 2 && local == "definedNames" {
                    if root.as_deref() != ns {
                        return Err(invalid());
                    }
                    container = !empty;
                } else if container && depth == 3 && local == "definedName" {
                    if ns != root.as_deref() || empty {
                        return Err(invalid());
                    }
                    if changes.contains(&index) {
                        let entry = workbook.defined_names().get(index).ok_or_else(invalid)?;
                        let attr =
                            |name| attribute_value(part, element, name, span.raw_start as u64);
                        let sheet = attr("localSheetId")?
                            .map(|id| {
                                let i = id.trim().parse::<usize>().map_err(|_| invalid())?;
                                workbook
                                    .sheet_at(i)
                                    .map(teburu_core::Sheet::id)
                                    .ok_or_else(invalid)
                            })
                            .transpose()?;
                        if attr("name")?.as_deref() != Some(entry.name())
                            || entry.scope().sheet_id() != sheet
                        {
                            return Err(invalid());
                        }
                        pending = Some((span.raw_end, entry.refers_to()));
                    }
                    index += 1;
                }
                if empty {
                    scopes.pop_frame();
                }
            }
            Event::End(_) => {
                if let Some((start, text)) = pending.take() {
                    if depth != 3 {
                        return Err(invalid());
                    }
                    edits
                        .get_or_insert_with(|| RawEditSet::new(span.encoding))
                        .replace_utf8(start, span.raw_start, &escape_xml_text(text, part)?);
                    count += 1;
                }
                if depth == 2 {
                    container = false;
                }
                scopes.pop_frame();
            }
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {}
            _ if pending.is_some() => return Err(invalid()),
            _ => {}
        }
        Ok(())
    })?;
    if count != changes.len() || index != workbook.defined_names().len() {
        return Err(invalid());
    }
    edits.ok_or_else(invalid)?.finish(xml, part, limits)
}
