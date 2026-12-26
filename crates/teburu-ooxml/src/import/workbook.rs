//! Workbook-part parsing (`xl/workbook.xml`) and semantic import
//! orchestration into the core [`Workbook`] model.

use std::borrow::Cow;
use std::collections::BTreeSet;

use quick_xml::events::Event;
use teburu_core::{
    CalcMode, CalcSettings, DateSystem, DefinedName, DefinedNameScope, ExternalLink, Limits, Sheet,
    SheetId, SheetKind, SheetName, SheetVisibility, Workbook, WorkbookError,
};

use crate::error::{OoxmlError, OoxmlResult};
use crate::import::{
    external_links, find_shared_strings_part, metadata, parse_xsd_bool, payload_for,
    shared_strings, sheet, tables, validate_limits, workbook_id,
};
use crate::opc::{Relationship, RelationshipTarget};
use crate::package::OoxmlPackage;
use crate::xml::{append_xml_text, attribute_local_value, read_xml_events};

#[derive(Debug)]
struct RawSheet {
    name: String,
    rel_id: String,
    visibility: SheetVisibility,
}

#[derive(Debug)]
struct RawDefinedName {
    name: String,
    local_sheet_id: Option<u32>,
    hidden: bool,
    comment: Option<String>,
    refers_to: String,
}

#[derive(Debug, Default)]
struct RawCalc {
    mode: Option<CalcMode>,
    iterate: Option<bool>,
    iterate_count: Option<u32>,
    iterate_delta: Option<f64>,
    full_calc_on_load: Option<bool>,
    date_1904: Option<bool>,
}

/// Parses a workbook package into the core semantic model.
pub(crate) fn parse_workbook_model(
    package: &mut Cow<'_, OoxmlPackage>,
    limits: &Limits,
    mut reader: Option<&mut crate::reader::WorksheetReader<'_, '_>>,
) -> OoxmlResult<Workbook> {
    validate_limits(limits)?;
    let workbook_part = package.workbook_part().clone();
    let workbook_xml = payload_for(package, &workbook_part)?;
    let parsed = parse_workbook_part(workbook_part.as_str(), workbook_xml, limits)?;

    let shared_strings = match find_shared_strings_part(package)? {
        Some(part) => {
            let xml = payload_for(package, &part)?;
            let start = reader.as_ref().map(|r| (r.meter.now)());
            let strings = shared_strings::parse_shared_strings(part.as_str(), xml, limits)?;
            if let (Some(r), Some(start)) = (reader.as_mut(), start) {
                r.meter.profile.shared_strings_ms = (r.meter.now)() - start;
            }
            strings
        }
        None => shared_strings::SharedStrings::empty(),
    };
    let dynamic_cm = metadata::parse_dynamic_array_metadata(package, limits)?;

    let id = workbook_id(package, workbook_xml);
    let calc_settings = parsed.calc_settings();
    let date_system = calc_settings.date_system();
    let mut workbook = Workbook::new(id.clone()).with_calc_settings(calc_settings);

    let mut sheet_ids: Vec<SheetId> = Vec::with_capacity(parsed.sheets.len());
    let mut worksheet_parts: Vec<(SheetId, teburu_core::PartName)> = Vec::new();
    let mut total_cells: u64 = 0;
    let mut seen_names = BTreeSet::new();
    let mut seen_parts = BTreeSet::new();

    for raw in &parsed.sheets {
        let sheet_name =
            SheetName::new(raw.name.clone()).map_err(|error| OoxmlError::InvalidWorkbook {
                part: workbook_part.to_string(),
                detail: format!("invalid sheet name {:?}: {error}", raw.name),
            })?;
        if !seen_names.insert(sheet_name.as_str().to_lowercase()) {
            return Err(OoxmlError::Workbook {
                error: WorkbookError::DuplicateSheetName {
                    name: raw.name.clone(),
                },
            });
        }
        let relationship = resolve_workbook_relationship(package, &raw.rel_id)?;
        let target = match relationship.target() {
            RelationshipTarget::Internal(part) => part.clone(),
            RelationshipTarget::External(target) => {
                return Err(OoxmlError::InvalidWorkbook {
                    part: workbook_part.to_string(),
                    detail: format!(
                        "sheet {:?} relationship '{}' targets external resource {target:?}",
                        raw.name,
                        relationship.id()
                    ),
                });
            }
        };
        let content_type = package.metadata().content_type_for_part(&target);
        let kind = classify_sheet_kind(relationship.rel_type(), content_type, target.as_str());
        let sheet_id = SheetId::derive_for_workbook(&id, sheet_name.as_str());
        let mut sheet =
            Sheet::new(sheet_id.clone(), sheet_name, kind).with_visibility(raw.visibility);

        if kind == SheetKind::Worksheet {
            // One large part could otherwise be parsed and stored once per sheet.
            if !seen_parts.insert(target.clone()) {
                return Err(OoxmlError::InvalidWorkbook {
                    part: workbook_part.to_string(),
                    detail: format!(
                        "sheet {:?} reuses worksheet part '{target}' of another sheet",
                        raw.name
                    ),
                });
            }
            let remaining = limits.max_cells.saturating_sub(total_cells);
            let mut packing = reader.as_ref().map(|r| crate::reader::Meter {
                now: r.meter.now,
                profile: Default::default(),
            });
            let mut parse = |input: &mut dyn std::io::Read| {
                sheet::parse_worksheet(
                    target.as_str(),
                    input,
                    &shared_strings,
                    &dynamic_cm,
                    date_system,
                    limits,
                    remaining,
                    packing.as_mut(),
                )
            };
            let start = reader
                .as_ref()
                .map(|r| ((r.meter.now)(), r.meter.profile.zip_ms));
            let data = if let Some(source) = reader.as_deref_mut()
                && let Some(data) = source.read(package, &target, &mut parse)?
            {
                data
            } else {
                parse(&mut payload_for(package, &target)?)?
            };
            if let (Some(r), Some((start, zip))) = (reader.as_mut(), start) {
                let elapsed = (r.meter.now)() - start - (r.meter.profile.zip_ms - zip);
                r.meter.profile.worksheets_ms.push(elapsed.max(0.));
                if let Some(m) = packing {
                    r.meter.profile.direct_cells += m.profile.direct_cells;
                    r.meter.profile.compact_ms += m.profile.compact_ms;
                }
            }
            if let Cow::Owned(owned) = package {
                owned.package_mut().release_part_payload(&target);
            }
            total_cells = total_cells.saturating_add(data.len() as u64);
            sheet = sheet.with_data(data);
            worksheet_parts.push((sheet_id.clone(), target));
        }

        workbook.add_sheet(sheet)?;
        sheet_ids.push(sheet_id);
    }

    for raw in parsed.defined_names {
        let scope = match raw.local_sheet_id {
            Some(index) => {
                let sheet_id =
                    sheet_ids
                        .get(index as usize)
                        .ok_or_else(|| OoxmlError::InvalidWorkbook {
                            part: workbook_part.to_string(),
                            detail: format!(
                                "definedName {:?} localSheetId {index} is out of range ({} sheets)",
                                raw.name,
                                sheet_ids.len()
                            ),
                        })?;
                DefinedNameScope::Sheet(sheet_id.clone())
            }
            None => DefinedNameScope::Workbook,
        };
        let builtin = raw.name.starts_with("_xlnm.");
        let mut defined = DefinedName::new(raw.name, scope, raw.refers_to)
            .map_err(|error| OoxmlError::Workbook { error })?;
        if raw.hidden {
            defined = defined.with_hidden(true);
        }
        if builtin {
            defined = defined.with_builtin(true);
        }
        if let Some(comment) = raw.comment {
            defined = defined.with_comment(comment);
        }
        workbook.add_defined_name(defined)?;
    }

    for (sheet_id, sheet_part) in &worksheet_parts {
        let Some(relationships) = package.relationships_for_part(sheet_part) else {
            continue;
        };
        for relationship in relationships.items() {
            if !relationship.rel_type().ends_with("/table") {
                continue;
            }
            let target = match relationship.target() {
                RelationshipTarget::Internal(part) => part.clone(),
                RelationshipTarget::External(_) => {
                    return Err(OoxmlError::InvalidWorkbook {
                        part: sheet_part.to_string(),
                        detail: format!(
                            "table relationship '{}' must target an internal part",
                            relationship.id()
                        ),
                    });
                }
            };
            let xml = payload_for(package, &target)?;
            let table = tables::parse_table_part(target.as_str(), xml, sheet_id, limits)?;
            workbook.add_table(table)?;
        }
    }

    for (position, rel_id) in parsed.external_reference_ids.iter().enumerate() {
        let index = u32::try_from(position + 1).map_err(|_| OoxmlError::InvalidWorkbook {
            part: workbook_part.to_string(),
            detail: "too many externalReferences entries".to_owned(),
        })?;
        let relationship = resolve_workbook_relationship(package, rel_id)?;
        let target = match relationship.target() {
            RelationshipTarget::Internal(part) => part.clone(),
            RelationshipTarget::External(_) => {
                return Err(OoxmlError::InvalidWorkbook {
                    part: workbook_part.to_string(),
                    detail: format!(
                        "externalReference relationship '{rel_id}' must target an internal part"
                    ),
                });
            }
        };
        let xml = payload_for(package, &target)?;
        if let Some(book) =
            external_links::parse_external_link_part(target.as_str(), xml, package, limits)?
        {
            let link =
                ExternalLink::new(index, book).map_err(|error| OoxmlError::Workbook { error })?;
            workbook.add_external_link(link)?;
        }
    }

    workbook.validate()?;
    Ok(workbook)
}

fn resolve_workbook_relationship<'a>(
    package: &'a OoxmlPackage,
    id: &str,
) -> OoxmlResult<&'a Relationship> {
    package
        .relationships_for_part(package.workbook_part())
        .and_then(|relationships| relationships.by_id(id))
        .ok_or_else(|| OoxmlError::InvalidWorkbook {
            part: package.workbook_part().to_string(),
            detail: format!("workbook relationship '{id}' not found"),
        })
}

fn classify_sheet_kind(rel_type: &str, content_type: Option<&str>, part_name: &str) -> SheetKind {
    let suffix = rel_type
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_type = content_type.unwrap_or("").to_ascii_lowercase();
    let path = part_name.to_ascii_lowercase();
    if suffix == "chartsheet"
        || content_type.contains("chartsheet")
        || path.starts_with("xl/chartsheets/")
    {
        SheetKind::ChartSheet
    } else if suffix == "dialogsheet"
        || content_type.contains("dialogsheet")
        || path.starts_with("xl/dialogsheets/")
    {
        SheetKind::DialogSheet
    } else if matches!(
        suffix.as_str(),
        "macrosheet" | "xlmacrosheet" | "intlmacrosheet" | "xlintlmacrosheet"
    ) || content_type.contains("macrosheet")
        || path.starts_with("xl/macrosheets/")
    {
        SheetKind::MacroSheet
    } else {
        SheetKind::Worksheet
    }
}

struct ParsedWorkbook {
    sheets: Vec<RawSheet>,
    defined_names: Vec<RawDefinedName>,
    external_reference_ids: Vec<String>,
    calc: RawCalc,
}

impl ParsedWorkbook {
    fn calc_settings(&self) -> CalcSettings {
        let mut settings = CalcSettings::new();
        if let Some(mode) = self.calc.mode {
            settings = settings.with_mode(mode);
        }
        if let Some(iterate) = self.calc.iterate {
            settings = settings.with_iterate(iterate);
        }
        if let Some(count) = self.calc.iterate_count {
            settings = settings.with_iterate_count(count);
        }
        if let Some(delta) = self.calc.iterate_delta {
            settings = settings.with_iterate_delta(delta);
        }
        if let Some(full_calc) = self.calc.full_calc_on_load {
            settings = settings.with_full_calc_on_load(full_calc);
        }
        let date_system = if self.calc.date_1904.unwrap_or(false) {
            DateSystem::Date1904
        } else {
            DateSystem::Date1900
        };
        settings.with_date_system(date_system)
    }
}

fn parse_workbook_part(part: &str, xml: &[u8], limits: &Limits) -> OoxmlResult<ParsedWorkbook> {
    let mut sheets = Vec::new();
    let mut defined_names = Vec::new();
    let mut external_reference_ids = Vec::new();
    let mut calc = RawCalc::default();
    let mut seen_sheet_ids = BTreeSet::new();
    let mut sheets_depth: Option<u32> = None;
    let mut defined_names_depth: Option<u32> = None;
    let mut external_refs_depth: Option<u32> = None;
    let mut current_defined: Option<(u32, RawDefinedName)> = None;
    let mut root_checked = false;

    let invalid = |detail: String| OoxmlError::InvalidWorkbook {
        part: part.to_owned(),
        detail,
    };

    read_xml_events(part, xml, limits, |event, depth, position| match event {
        Event::Start(element) | Event::Empty(element) => {
            let is_empty = matches!(event, Event::Empty(_));
            let local = element.local_name().into_inner();
            if depth == 1 {
                if root_checked {
                    return Err(invalid("multiple root elements".to_owned()));
                }
                root_checked = true;
                if local != "workbook" {
                    return Err(invalid(format!(
                        "expected <workbook> root element, found <{local}>"
                    )));
                }
                return Ok(());
            }
            match local {
                "workbookPr" if depth == 2 => {
                    if let Some(value) = attribute_local_value(part, element, "date1904", position)?
                    {
                        let parsed = parse_xsd_bool(value.trim()).ok_or_else(|| {
                            invalid(format!("invalid workbookPr date1904 value {value:?}"))
                        })?;
                        calc.date_1904 = Some(parsed);
                    }
                }
                "calcPr" if depth == 2 => {
                    if let Some(value) = attribute_local_value(part, element, "calcMode", position)?
                    {
                        let mode = match value.trim() {
                            "auto" => CalcMode::Automatic,
                            "manual" => CalcMode::Manual,
                            "autoNoTable" => CalcMode::AutomaticExceptTables,
                            other => {
                                return Err(invalid(format!(
                                    "invalid calcPr calcMode value {other:?}"
                                )));
                            }
                        };
                        calc.mode = Some(mode);
                    }
                    if let Some(value) = attribute_local_value(part, element, "iterate", position)?
                    {
                        calc.iterate = Some(parse_xsd_bool(value.trim()).ok_or_else(|| {
                            invalid(format!("invalid calcPr iterate value {value:?}"))
                        })?);
                    }
                    if let Some(value) =
                        attribute_local_value(part, element, "iterateCount", position)?
                    {
                        calc.iterate_count = Some(value.trim().parse::<u32>().map_err(|_| {
                            invalid(format!("invalid calcPr iterateCount value {value:?}"))
                        })?);
                    }
                    if let Some(value) =
                        attribute_local_value(part, element, "iterateDelta", position)?
                    {
                        calc.iterate_delta = Some(value.trim().parse::<f64>().map_err(|_| {
                            invalid(format!("invalid calcPr iterateDelta value {value:?}"))
                        })?);
                    }
                    if let Some(value) =
                        attribute_local_value(part, element, "fullCalcOnLoad", position)?
                    {
                        calc.full_calc_on_load =
                            Some(parse_xsd_bool(value.trim()).ok_or_else(|| {
                                invalid(format!("invalid calcPr fullCalcOnLoad value {value:?}"))
                            })?);
                    }
                }
                "sheets" if depth == 2 && !is_empty => {
                    sheets_depth = Some(depth);
                }
                "sheet" if sheets_depth.is_some_and(|parent| depth == parent + 1) => {
                    let name = attribute_local_value(part, element, "name", position)?
                        .ok_or_else(|| invalid("<sheet> is missing name".to_owned()))?;
                    let sheet_id_text = attribute_local_value(part, element, "sheetId", position)?
                        .ok_or_else(|| invalid(format!("sheet {name:?} is missing sheetId")))?;
                    let sheet_id = sheet_id_text.trim().parse::<u32>().map_err(|_| {
                        invalid(format!(
                            "sheet {name:?} has invalid sheetId {sheet_id_text:?}"
                        ))
                    })?;
                    if sheet_id == 0 {
                        return Err(invalid(format!(
                            "sheet {name:?} sheetId must be greater than zero"
                        )));
                    }
                    if !seen_sheet_ids.insert(sheet_id) {
                        return Err(invalid(format!(
                            "duplicate sheetId {sheet_id} for sheet {name:?}"
                        )));
                    }
                    let rel_id = attribute_local_value(part, element, "id", position)?
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| invalid(format!("sheet {name:?} is missing r:id")))?;
                    let visibility = match attribute_local_value(part, element, "state", position)?
                    {
                        None => SheetVisibility::Visible,
                        Some(value) => match value.as_str() {
                            "visible" => SheetVisibility::Visible,
                            "hidden" => SheetVisibility::Hidden,
                            "veryHidden" => SheetVisibility::VeryHidden,
                            other => {
                                return Err(invalid(format!(
                                    "sheet {name:?} has invalid state {other:?}"
                                )));
                            }
                        },
                    };
                    sheets.push(RawSheet {
                        name,
                        rel_id,
                        visibility,
                    });
                }
                "definedNames" if depth == 2 && !is_empty => {
                    defined_names_depth = Some(depth);
                }
                "definedName" if defined_names_depth.is_some_and(|parent| depth == parent + 1) => {
                    let name = attribute_local_value(part, element, "name", position)?
                        .ok_or_else(|| invalid("<definedName> is missing name".to_owned()))?;
                    let local_sheet_id =
                        attribute_local_value(part, element, "localSheetId", position)?
                            .map(|value| {
                                value.trim().parse::<u32>().map_err(|_| {
                                    invalid(format!(
                                        "definedName {name:?} has invalid localSheetId {value:?}"
                                    ))
                                })
                            })
                            .transpose()?;
                    let hidden = match attribute_local_value(part, element, "hidden", position)? {
                        None => false,
                        Some(value) => parse_xsd_bool(value.trim()).ok_or_else(|| {
                            invalid(format!(
                                "definedName {name:?} has invalid hidden value {value:?}"
                            ))
                        })?,
                    };
                    let comment = attribute_local_value(part, element, "comment", position)?;
                    let raw = RawDefinedName {
                        name,
                        local_sheet_id,
                        hidden,
                        comment,
                        refers_to: String::new(),
                    };
                    if is_empty {
                        defined_names.push(raw);
                    } else {
                        if current_defined.is_some() {
                            return Err(invalid(
                                "nested <definedName> elements are not allowed".to_owned(),
                            ));
                        }
                        current_defined = Some((depth, raw));
                    }
                }
                "externalReferences" if depth == 2 && !is_empty => {
                    external_refs_depth = Some(depth);
                }
                "externalReference"
                    if external_refs_depth.is_some_and(|parent| depth == parent + 1) =>
                {
                    let rel_id = attribute_local_value(part, element, "id", position)?
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| invalid("<externalReference> is missing r:id".to_owned()))?;
                    external_reference_ids.push(rel_id);
                }
                _ => {}
            }
            Ok(())
        }
        Event::End(element) => {
            let local = element.local_name().into_inner();
            if local == "sheets" && sheets_depth == Some(depth) {
                sheets_depth = None;
            } else if local == "definedNames" && defined_names_depth == Some(depth) {
                defined_names_depth = None;
            } else if local == "externalReferences" && external_refs_depth == Some(depth) {
                external_refs_depth = None;
            } else if local == "definedName"
                && current_defined
                    .as_ref()
                    .is_some_and(|(def_depth, _)| *def_depth == depth)
                && let Some((_, raw)) = current_defined.take()
            {
                defined_names.push(raw);
            }
            Ok(())
        }
        Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
            if let Some((_, raw)) = current_defined.as_mut() {
                append_xml_text(part, event, position, &mut raw.refers_to)?;
            }
            Ok(())
        }
        _ => Ok(()),
    })?;

    if !root_checked {
        return Err(invalid("missing <workbook> root element".to_owned()));
    }

    Ok(ParsedWorkbook {
        sheets,
        defined_names,
        external_reference_ids,
        calc,
    })
}
