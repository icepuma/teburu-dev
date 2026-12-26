use super::{
    BTreeSet, BytesStart, CellAddr, CellValue, Event, Formula, FormulaCellForm, FormulaEditClass,
    FormulaFormKind, FormulaMetadataInfo, Limits, NamespaceScope, OoxmlError, OoxmlPackage,
    OoxmlResult, Package, PartName, PartRole, RelationshipTarget, append_xml_text,
    attribute_local_value, is_spreadsheet_namespace, split_qname, visit_xml_events,
};

fn parse_optional_bool_attr(
    part: &str,
    element: &BytesStart<'_>,
    name: &str,
    position: u64,
) -> OoxmlResult<Option<bool>> {
    attribute_local_value(part, element, name, position)?
        .map(|value| {
            crate::import::parse_xsd_bool(value.trim()).ok_or_else(|| {
                OoxmlError::InvalidWorksheet {
                    part: part.to_owned(),
                    detail: format!("invalid boolean attribute {name}={value:?}"),
                }
            })
        })
        .transpose()
}

fn parse_optional_u32_attr(
    part: &str,
    element: &BytesStart<'_>,
    name: &str,
    position: u64,
) -> OoxmlResult<Option<u32>> {
    attribute_local_value(part, element, name, position)?
        .map(|value| {
            value
                .trim()
                .parse::<u32>()
                .map_err(|_| OoxmlError::InvalidWorksheet {
                    part: part.to_owned(),
                    detail: format!("invalid integer attribute {name}={value:?}"),
                })
        })
        .transpose()
}

pub(super) fn scan_worksheet_formulas(
    part: &PartName,
    xml: &[u8],
    limits: &Limits,
    dynamic_cm: &BTreeSet<u32>,
    out: &mut Vec<FormulaCellForm>,
    referenced_cm: &mut BTreeSet<u32>,
    referenced_vm: &mut BTreeSet<u32>,
) -> OoxmlResult<()> {
    let mut scope = NamespaceScope::new();
    let mut root_ns: Option<String> = None;
    let mut in_sheet_data_depth: Option<u32> = None;
    let mut current_row: Option<u32> = None;
    let mut previous_col: u32 = 0;
    let mut current_cell: Option<(CellAddr, Option<u32>, Option<u32>)> = None;
    let mut pending_shared: Option<(usize, u32)> = None;
    let mut shared_text = String::new();
    let part_str = part.as_str();
    visit_xml_events(part_str, xml, limits, |event, depth, span| match event {
        Event::Start(element) | Event::Empty(element) => {
            let is_empty = matches!(event, Event::Empty(_));
            scope.push_frame(part_str, element, span.raw_start)?;
            let raw_name = element.name().into_inner();
            let (prefix, local) = split_qname(part_str, raw_name, span.raw_start)?;
            let namespace = match &prefix {
                Some(prefix) => scope.resolve(prefix),
                None => scope.resolve(""),
            };
            if depth == 1 {
                if local != "worksheet" || !is_spreadsheet_namespace(namespace.as_deref()) {
                    return Err(OoxmlError::InvalidWorksheet {
                        part: part_str.to_owned(),
                        detail: format!("expected <worksheet>, found <{raw_name}>"),
                    });
                }
                root_ns = namespace;
            } else if depth == 2
                && root_ns.as_deref() == namespace.as_deref()
                && local == "sheetData"
                && !is_empty
            {
                in_sheet_data_depth = Some(depth);
            } else if in_sheet_data_depth.is_some_and(|parent| depth == parent + 1)
                && root_ns.as_deref() == namespace.as_deref()
                && local == "row"
            {
                let row = if let Some(text) =
                    attribute_local_value(part_str, element, "r", span.raw_start as u64)?
                {
                    text.trim()
                        .parse::<u32>()
                        .map_err(|_| OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: format!("invalid row number {text:?}"),
                        })?
                } else {
                    let next = current_row.unwrap_or(0).checked_add(1).ok_or_else(|| {
                        OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: "row number overflow".to_owned(),
                        }
                    })?;
                    if next > teburu_core::MAX_ROWS {
                        return Err(OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: format!(
                                "inferred row number {next} is out of bounds (1..={})",
                                teburu_core::MAX_ROWS
                            ),
                        });
                    }
                    next
                };
                current_row = Some(row);
                previous_col = 0;
            } else if in_sheet_data_depth.is_some()
                && root_ns.as_deref() == namespace.as_deref()
                && local == "c"
            {
                let raw = attribute_local_value(part_str, element, "r", span.raw_start as u64)?;
                let addr = if let Some(text) = raw {
                    let addr = CellAddr::parse_a1(text.trim()).map_err(|error| {
                        OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: format!("invalid cell ref {text:?}: {error}"),
                        }
                    })?;
                    previous_col = addr.col();
                    addr
                } else {
                    let row = current_row.ok_or_else(|| OoxmlError::InvalidWorksheet {
                        part: part_str.to_owned(),
                        detail: "cell element without r attribute outside <row>".to_owned(),
                    })?;
                    let col = previous_col.checked_add(1).ok_or_else(|| {
                        OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: "cell column overflow".to_owned(),
                        }
                    })?;
                    if col > teburu_core::MAX_COLS {
                        return Err(OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: format!(
                                "inferred column {col} is out of bounds (1..={})",
                                teburu_core::MAX_COLS
                            ),
                        });
                    }
                    let addr =
                        CellAddr::new(row, col).map_err(|error| OoxmlError::InvalidWorksheet {
                            part: part_str.to_owned(),
                            detail: format!(
                                "invalid inferred cell address ({row}, {col}): {error}"
                            ),
                        })?;
                    previous_col = col;
                    addr
                };
                let cm = parse_optional_u32_attr(part_str, element, "cm", span.raw_start as u64)?;
                let vm = parse_optional_u32_attr(part_str, element, "vm", span.raw_start as u64)?;
                if let Some(cm) = cm {
                    referenced_cm.insert(cm);
                }
                if let Some(vm) = vm {
                    referenced_vm.insert(vm);
                }
                if is_empty {
                    current_cell = None;
                } else {
                    current_cell = Some((addr, cm, vm));
                }
            } else if depth >= 4
                && root_ns.as_deref() == namespace.as_deref()
                && local == "f"
                && let Some((addr, cm, vm)) = current_cell
            {
                let formula_type =
                    attribute_local_value(part_str, element, "t", span.raw_start as u64)?;
                let reference =
                    attribute_local_value(part_str, element, "ref", span.raw_start as u64)?;
                let si = parse_optional_u32_attr(part_str, element, "si", span.raw_start as u64)?;
                let aca =
                    parse_optional_bool_attr(part_str, element, "aca", span.raw_start as u64)?;
                let ca = parse_optional_bool_attr(part_str, element, "ca", span.raw_start as u64)?;
                let dt2d =
                    parse_optional_bool_attr(part_str, element, "dt2D", span.raw_start as u64)?;
                let dtr =
                    parse_optional_bool_attr(part_str, element, "dtr", span.raw_start as u64)?;
                let r1 = attribute_local_value(part_str, element, "r1", span.raw_start as u64)?;
                let r2 = attribute_local_value(part_str, element, "r2", span.raw_start as u64)?;
                let type_text = formula_type.as_deref().map(str::trim);
                let mut track_shared_text = false;
                let form = match type_text {
                    None | Some("normal") => FormulaFormKind::Normal,
                    Some("shared") => {
                        if reference.is_some() {
                            FormulaFormKind::SharedMaster
                        } else if is_empty {
                            FormulaFormKind::SharedMember
                        } else {
                            // Open `<f t="shared" si="..">...</f>` without `ref` is a
                            // master only if it carries non-whitespace formula text.
                            track_shared_text = true;
                            FormulaFormKind::SharedMember
                        }
                    }
                    Some("array") => {
                        if cm.is_some_and(|index| dynamic_cm.contains(&index)) {
                            FormulaFormKind::DynamicArray
                        } else {
                            FormulaFormKind::Array
                        }
                    }
                    Some("dataTable") => FormulaFormKind::DataTable,
                    Some("dynamic" | "dynamicArray") => FormulaFormKind::DynamicArray,
                    Some(other) => FormulaFormKind::Unknown(other.to_owned()),
                };
                out.push(FormulaCellForm {
                    part: part.clone(),
                    addr,
                    form,
                    reference,
                    si,
                    aca,
                    ca,
                    dt2d,
                    dtr,
                    r1,
                    r2,
                    cm,
                    vm,
                    edit_class: FormulaEditClass::ReadOnly,
                    reason: None,
                });
                if track_shared_text {
                    pending_shared = Some((out.len() - 1, depth));
                    shared_text.clear();
                }
            }
            if is_empty {
                scope.pop_frame();
            }
            Ok(())
        }
        Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
            if pending_shared.is_some() {
                append_xml_text(part_str, event, span.raw_start as u64, &mut shared_text)?;
            }
            Ok(())
        }
        Event::End(_) => {
            if let Some((index, formula_depth)) = pending_shared
                && depth == formula_depth
            {
                pending_shared = None;
                if !shared_text.trim().is_empty() {
                    out[index].form = FormulaFormKind::SharedMaster;
                }
                shared_text.clear();
            }
            if depth == 2 && in_sheet_data_depth == Some(2) {
                in_sheet_data_depth = None;
            }
            if depth == 3 {
                current_row = None;
                previous_col = 0;
            }
            if depth == 4 {
                current_cell = None;
            }
            scope.pop_frame();
            Ok(())
        }
        _ => Ok(()),
    })?;
    Ok(())
}

pub(super) fn inspect_metadata_info(
    package: &OoxmlPackage,
    limits: &Limits,
    referenced_cm: &BTreeSet<u32>,
    referenced_vm: &BTreeSet<u32>,
) -> OoxmlResult<FormulaMetadataInfo> {
    let mut info = FormulaMetadataInfo {
        referenced_cm: referenced_cm.iter().copied().collect(),
        referenced_vm: referenced_vm.iter().copied().collect(),
        ..FormulaMetadataInfo::default()
    };

    for part in package.package().parts() {
        let lower = part.name().as_str().to_ascii_lowercase();
        let is_metadata = matches!(part.role(), Some(PartRole::Metadata))
            || lower == "xl/metadata.xml"
            || lower == "xl/sheetmetadata.xml"
            || part
                .content_type()
                .is_some_and(|ct| ct.to_ascii_lowercase().contains("sheetmetadata+xml"));
        if is_metadata {
            info.metadata_parts.push(part.name().clone());
        }
    }
    // Include metadata parts referenced by workbook relationships even if
    // role detection did not classify a nonstandard name.
    if let Some(rels) = package.relationships_for_part(package.workbook_part()) {
        for relationship in rels.items() {
            if relationship.rel_type().ends_with("/sheetMetadata")
                && let RelationshipTarget::Internal(part) = relationship.target()
                && package.package().contains(part)
                && !info.metadata_parts.contains(part)
            {
                info.metadata_parts.push(part.clone());
            }
        }
    }
    info.metadata_parts.sort();

    let metadata_parts = info.metadata_parts.clone();
    for part_name in &metadata_parts {
        if let Some(part) = package.package().part(part_name) {
            parse_metadata_counts(part_name.as_str(), part.payload(), limits, &mut info)?;
        }
    }
    let has_cm_vm = !info.referenced_cm.is_empty() || !info.referenced_vm.is_empty();
    if has_cm_vm && info.metadata_parts.is_empty() {
        info.issues.push(
            "worksheet cells reference cm/vm metadata but no metadata part is present".to_owned(),
        );
    }
    if let Some(count) = info.cell_metadata_count {
        for cm in &info.referenced_cm {
            if *cm == 0 || *cm > count {
                info.issues.push(format!(
                    "cell metadata index cm={cm} is outside cellMetadata count {count}"
                ));
            }
        }
    }
    if let Some(count) = info.value_metadata_count {
        for vm in &info.referenced_vm {
            if *vm == 0 || *vm > count {
                info.issues.push(format!(
                    "value metadata index vm={vm} is outside valueMetadata count {count}"
                ));
            }
        }
    } else if !info.referenced_vm.is_empty() {
        info.issues.push(
            "worksheet cells reference vm metadata but metadata.xml has no valueMetadata count"
                .to_owned(),
        );
    }
    if info.cell_metadata_count.is_none() && !info.referenced_cm.is_empty() {
        info.issues.push(
            "worksheet cells reference cm metadata but metadata.xml has no cellMetadata count"
                .to_owned(),
        );
    }
    Ok(info)
}

fn parse_metadata_counts(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    info: &mut FormulaMetadataInfo,
) -> OoxmlResult<()> {
    let mut saw_root = false;
    let mut part_cell_count: Option<u32> = None;
    let mut part_value_count: Option<u32> = None;
    visit_xml_events(part, xml, limits, |event, depth, span| match event {
        Event::Start(element) | Event::Empty(element) => {
            let local = element.local_name().into_inner();
            if depth == 1 {
                if saw_root || local != "metadata" {
                    return Err(OoxmlError::Xml {
                        part: part.to_owned(),
                        offset: span.raw_start as u64,
                        detail: format!("expected <metadata> root, found <{local}>"),
                    });
                }
                saw_root = true;
            } else if depth == 2 && local == "cellMetadata" {
                let count = attribute_local_value(part, element, "count", span.raw_start as u64)?
                    .map(|value| {
                        value.trim().parse::<u32>().map_err(|_| OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: span.raw_start as u64,
                            detail: format!("invalid cellMetadata count {value:?}"),
                        })
                    })
                    .transpose()?
                    .unwrap_or(0);
                part_cell_count = Some(part_cell_count.unwrap_or(0).saturating_add(count));
            } else if depth == 2 && local == "valueMetadata" {
                let count = attribute_local_value(part, element, "count", span.raw_start as u64)?
                    .map(|value| {
                        value.trim().parse::<u32>().map_err(|_| OoxmlError::Xml {
                            part: part.to_owned(),
                            offset: span.raw_start as u64,
                            detail: format!("invalid valueMetadata count {value:?}"),
                        })
                    })
                    .transpose()?
                    .unwrap_or(0);
                part_value_count = Some(part_value_count.unwrap_or(0).saturating_add(count));
            }
            Ok(())
        }
        Event::DocType(_) => Err(OoxmlError::DtdForbidden {
            part: part.to_owned(),
        }),
        _ => Ok(()),
    })?;
    if !saw_root {
        return Err(OoxmlError::Xml {
            part: part.to_owned(),
            offset: 0,
            detail: "missing <metadata> root element".to_owned(),
        });
    }
    if let Some(count) = part_cell_count {
        match info.cell_metadata_count {
            None => info.cell_metadata_count = Some(count),
            Some(existing) => {
                info.cell_metadata_count = Some(existing.saturating_add(count));
                info.issues.push(format!(
                    "multiple metadata parts declare cellMetadata counts; merged count from {part}"
                ));
            }
        }
    }
    if let Some(count) = part_value_count {
        match info.value_metadata_count {
            None => info.value_metadata_count = Some(count),
            Some(existing) => {
                info.value_metadata_count = Some(existing.saturating_add(count));
                info.issues.push(format!(
                    "multiple metadata parts declare valueMetadata counts; merged count from {part}"
                ));
            }
        }
    }
    Ok(())
}

/// Returns whether a cell value is a cached scalar that can be written safely
/// by `CachedValueMode::WriteComputed`.
#[must_use]
pub fn cached_value_kind_name(value: &CellValue) -> &'static str {
    match value {
        CellValue::Empty => "empty",
        CellValue::Number(_) => "number",
        CellValue::Text(_) => "text",
        CellValue::Bool(_) => "boolean",
        CellValue::Error(_) => "error",
    }
}

/// Returns a deterministic description of a write-computed target rejection.
#[must_use]
pub fn write_computed_rejection(
    cell: &teburu_core::Cell,
    formula: &Formula,
) -> Option<&'static str> {
    if !formula.kind().is_normal() {
        return Some(
            "complex/shared/array/data-table/dynamic formula forms are not WriteComputed-safe",
        );
    }
    if cell.metadata_cm().is_some() || cell.metadata_vm().is_some() {
        return Some("cells carrying cm/vm metadata reject cached computed writes");
    }
    None
}

/// Helper to check whether a part set contains a metadata part.
#[must_use]
pub fn has_metadata_part(package: &OoxmlPackage) -> bool {
    package.package().parts().iter().any(|part| {
        matches!(part.role(), Some(PartRole::Metadata))
            || part.name().as_str().eq_ignore_ascii_case("xl/metadata.xml")
            || part
                .name()
                .as_str()
                .eq_ignore_ascii_case("xl/sheetmetadata.xml")
    })
}

/// Re-exported convenience for callers that only need `Package` access.
#[must_use]
pub fn package_has_metadata(package: &Package) -> bool {
    package.parts().iter().any(|part| {
        matches!(part.role(), Some(PartRole::Metadata))
            || part.name().as_str().eq_ignore_ascii_case("xl/metadata.xml")
            || part
                .name()
                .as_str()
                .eq_ignore_ascii_case("xl/sheetmetadata.xml")
    })
}
