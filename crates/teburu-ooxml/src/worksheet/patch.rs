use super::{
    BTreeMap, BTreeSet, Cell, CellAddr, CellChildLayout, CellContent, CellLayout, CellValue,
    CellWritePlan, DimensionLayout, EmitOptions, EncodedCellContent, Formula, Limits, MAX_ROWS,
    OoxmlError, OoxmlResult, RangeRef, RawEditSet, RootLayout, RowLayout, WorksheetChange,
    WorksheetLayout, XmlEncoding, apply_local_edits, attr_local_edits, decode_start_tag_for_edit,
    expand_self_closing_tag, invalid_worksheet, parse_start_tag, plan_cell_write, prefix_inner_xml,
    raw_delta, scan_worksheet_xml_for_rows,
};

pub(crate) fn patch_worksheet_with_changes(
    part: &str,
    xml: &[u8],
    changes: &[WorksheetChange<'_>],
    options: &EmitOptions,
    limits: &Limits,
) -> OoxmlResult<Vec<u8>> {
    let target_rows: BTreeSet<u32> = changes.iter().map(|change| change.addr.row()).collect();
    let layout = scan_worksheet_xml_for_rows(part, xml, limits, Some(&target_rows))?;
    patch_worksheet_with_layout(
        part,
        xml,
        &layout,
        changes,
        options.cached_values,
        limits,
        true,
    )
}

pub(super) fn patch_worksheet_with_layout(
    part: &str,
    xml: &[u8],
    layout: &WorksheetLayout,
    changes: &[WorksheetChange<'_>],
    mode: crate::options::CachedValueMode,
    limits: &Limits,
    allow_document_conversions: bool,
) -> OoxmlResult<Vec<u8>> {
    let mut edits = RawEditSet::new(layout.encoding);
    let mut sorted_changes: Vec<WorksheetChange<'_>> = changes.to_vec();
    sorted_changes.sort_by_key(|change| change.addr);

    let mut planned: Vec<(CellAddr, CellWritePlan)> = Vec::new();
    for change in &sorted_changes {
        // Document-level conversions emitted only through `emit_document`:
        // shared members may be converted to normal formulas, and dynamic
        // array anchors may be replaced/cleared by the spill-aware API. The
        // public direct patcher keeps rejecting all complex formula cells.
        let baseline_kind = change.baseline.and_then(Cell::formula).map(Formula::kind);
        let shared_member_conversion = allow_document_conversions
            && baseline_kind.is_some_and(teburu_core::FormulaKind::is_shared);
        let dynamic_anchor_conversion = allow_document_conversions
            && baseline_kind.is_some_and(teburu_core::FormulaKind::is_dynamic_array);
        let complex_conversion_allowed = shared_member_conversion || dynamic_anchor_conversion;
        // Reject edits targeting unsupported complex formula ownership even if
        // the caller bypassed core document validation.
        if let Some(baseline) = change.baseline
            && let Some(formula) = baseline.formula()
            && !formula.kind().is_normal()
            && !complex_conversion_allowed
        {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cell {} contains a {} formula that cannot be edited losslessly",
                    change.addr,
                    formula.kind().name()
                ),
            });
        }
        if let Some(row) = layout.rows.get(&change.addr.row())
            && let Some(existing) = find_cell(row, change.addr.col())
            && existing.complex_formula
            && !complex_conversion_allowed
        {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cell {} contains a shared/array/data-table/dynamic-array formula that cannot be edited losslessly",
                    change.addr
                ),
            });
        }
        let plan = plan_cell_write(change.current, change.baseline, mode, limits)?;
        planned.push((change.addr, plan));
    }

    // Gather inserts by row.
    let mut missing_row_cells: BTreeMap<u32, Vec<(CellAddr, &Cell, EncodedCellContent)>> =
        BTreeMap::new();
    let mut existing_row_inserts: BTreeMap<u32, Vec<(CellAddr, &Cell, EncodedCellContent)>> =
        BTreeMap::new();
    let mut extent_cells: Vec<CellAddr> = Vec::new();

    // One plan per change, in the same order.
    for (change, (addr, plan)) in sorted_changes.iter().zip(&planned) {
        match plan {
            CellWritePlan::PreserveUnchanged => continue,
            CellWritePlan::Remove => {
                if let Some(row) = layout.rows.get(&addr.row())
                    && let Some(cell) = find_cell(row, addr.col())
                {
                    edits.replace_raw(cell.start, cell.end, Vec::new());
                }
                continue;
            }
            CellWritePlan::Encode(encoded) => {
                extent_cells.push(*addr);
                let Some(current) = change.current else {
                    return Err(invalid_worksheet(
                        part,
                        format!("encoded plan for {addr} has no current cell"),
                    ));
                };
                if let Some(row) = layout.rows.get(&addr.row()) {
                    if let Some(cell) = find_cell(row, addr.col()) {
                        apply_existing_cell_update(
                            part, xml, cell, current, encoded, mode, &mut edits,
                        )?;
                    } else {
                        existing_row_inserts.entry(addr.row()).or_default().push((
                            *addr,
                            current,
                            encoded.clone(),
                        ));
                    }
                } else {
                    if addr.row() == 0 || addr.row() > MAX_ROWS {
                        return Err(invalid_worksheet(
                            part,
                            format!("row {} is out of bounds", addr.row()),
                        ));
                    }
                    missing_row_cells.entry(addr.row()).or_default().push((
                        *addr,
                        current,
                        encoded.clone(),
                    ));
                }
            }
        }
    }

    for (row_number, inserts) in existing_row_inserts {
        let row = layout
            .rows
            .get(&row_number)
            .ok_or_else(|| invalid_worksheet(part, "row vanished during planning"))?;
        let mut inserts = inserts;
        inserts.sort_by_key(|(addr, _, _)| addr.col());
        if row.self_closing {
            if !row.cells.is_empty() {
                return Err(invalid_worksheet(
                    part,
                    "self-closing row unexpectedly contains cells",
                ));
            }
            let tag_text = decode_start_tag_for_edit(
                part,
                layout.encoding,
                xml,
                row.start,
                row.start_tag_end,
            )?;
            let opened = expand_self_closing_tag(&tag_text)?;
            let mut replacement = opened;
            for (addr, cell, encoded) in &inserts {
                replacement.push_str(&build_new_cell_xml(
                    row.prefix.as_deref(),
                    *addr,
                    cell,
                    encoded,
                )?);
            }
            replacement.push_str(&format!("</{}>", row.qname));
            edits.replace_utf8(row.start, row.end, &replacement);
            continue;
        }
        for (addr, cell, encoded) in inserts {
            let col = addr.col();
            let position = row
                .cells
                .partition_point(|candidate| candidate.addr.col() <= col);
            if position < row.cells.len() {
                let next = &row.cells[position];
                if next.addr.col() == col {
                    return Err(invalid_worksheet(
                        part,
                        format!("duplicate cell {addr} during insertion"),
                    ));
                }
                if !next.has_r {
                    return Err(OoxmlError::UnsupportedEdit {
                        detail: format!(
                            "cannot insert cell {addr} before a cell without an explicit r attribute; layout ordering cannot be proven"
                        ),
                    });
                }
            }
            let anchor = if position < row.cells.len() {
                row.cells[position].start
            } else {
                row.first_other_child_start
                    .unwrap_or(row.end_tag_start.unwrap_or(row.end))
            };
            let cell_xml = build_new_cell_xml(row.prefix.as_deref(), addr, cell, &encoded)?;
            edits.insert_utf8(anchor, &cell_xml);
        }
    }

    if !missing_row_cells.is_empty() {
        // Validate every new row against implicit ordering of the next row.
        for row_number in missing_row_cells.keys() {
            if let Some((_, next)) = layout.rows.range((*row_number + 1)..).next()
                && !next.has_r
            {
                return Err(OoxmlError::UnsupportedEdit {
                    detail: format!(
                        "cannot insert row {row_number} before a row without an explicit r attribute; layout ordering cannot be proven"
                    ),
                });
            }
        }
        let row_prefix = layout
            .sheet_data
            .as_ref()
            .and_then(|sheet_data| sheet_data.prefix.as_deref())
            .or(layout.root.prefix.as_deref());
        let qname = qualified_name(row_prefix, "row");

        if let Some(sheet_data) = &layout.sheet_data {
            if sheet_data.self_closing {
                let mut new_rows = String::new();
                for (row_number, mut cells) in missing_row_cells {
                    append_missing_row_xml(
                        &mut new_rows,
                        row_prefix,
                        &qname,
                        row_number,
                        &mut cells,
                    )?;
                }
                let tag_text = decode_start_tag_for_edit(
                    part,
                    layout.encoding,
                    xml,
                    sheet_data.start,
                    sheet_data.start_tag_end,
                )?;
                let opened = expand_self_closing_tag(&tag_text)?;
                let replacement = format!("{opened}{new_rows}</{}>", sheet_data.qname);
                edits.replace_utf8(sheet_data.start, sheet_data.end, &replacement);
            } else {
                for (row_number, mut cells) in missing_row_cells {
                    let anchor = layout.rows.range((row_number + 1)..).next().map_or_else(
                        || {
                            sheet_data
                                .other_child_start
                                .unwrap_or(sheet_data.end_tag_start.unwrap_or(sheet_data.end))
                        },
                        |(_, row)| row.start,
                    );
                    let mut row_xml = String::new();
                    append_missing_row_xml(
                        &mut row_xml,
                        row_prefix,
                        &qname,
                        row_number,
                        &mut cells,
                    )?;
                    edits.insert_utf8(anchor, &row_xml);
                }
            }
        } else {
            let mut new_rows = String::new();
            for (row_number, mut cells) in missing_row_cells {
                append_missing_row_xml(&mut new_rows, row_prefix, &qname, row_number, &mut cells)?;
            }
            let sd_qname = qualified_name(layout.root.prefix.as_deref(), "sheetData");
            let sheet_data_xml = format!("<{sd_qname}>{new_rows}</{sd_qname}>");
            if layout.root.self_closing {
                let tag_text = decode_start_tag_for_edit(
                    part,
                    layout.encoding,
                    xml,
                    layout.root.start,
                    layout.root.start_tag_end,
                )?;
                let opened = expand_self_closing_tag(&tag_text)?;
                let replacement = format!("{opened}{sheet_data_xml}</{}>", layout.root.qname);
                edits.replace_utf8(layout.root.start, layout.root.end, &replacement);
            } else {
                let anchor = worksheet_insertion_anchor(part, &layout.root)?;
                edits.insert_utf8(anchor, &sheet_data_xml);
            }
        }
    }

    // Expand an existing <dimension> when an inserted/updated cell extends it.
    if !extent_cells.is_empty()
        && let Some(dimension) = &layout.dimension
    {
        apply_dimension_update(
            part,
            xml,
            layout.encoding,
            dimension,
            &extent_cells,
            &mut edits,
        )?;
    }

    edits.finish(xml, part, limits)
}

fn apply_existing_cell_update(
    part: &str,
    xml: &[u8],
    cell: &CellLayout,
    current: &Cell,
    encoded: &EncodedCellContent,
    mode: crate::options::CachedValueMode,
    edits: &mut RawEditSet,
) -> OoxmlResult<()> {
    let encoding = edits.encoding();
    let tag_text = decode_start_tag_for_edit(part, encoding, xml, cell.start, cell.start_tag_end)?;
    let tag = parse_start_tag(&tag_text).map_err(|detail| {
        invalid_worksheet(
            part,
            format!("malformed start tag for cell {}: {detail}", cell.addr),
        )
    })?;
    if tag.local != "c" || tag.self_closing != cell.self_closing {
        return Err(invalid_worksheet(
            part,
            format!("cell {} start tag layout mismatch", cell.addr),
        ));
    }
    if mode == crate::options::CachedValueMode::WriteComputed
        && encoded.inner.contains("<f")
        && encoded.inner.contains("<v")
        && (tag.attr("cm").is_some() || tag.attr("vm").is_some())
    {
        return Err(OoxmlError::UnsupportedEdit {
            detail: format!(
                "cannot write cached formula values for cell {} carrying cm/vm metadata; dynamic-array/metadata cache writes are fail-closed",
                cell.addr
            ),
        });
    }
    let mut local_edits = cell_type_edits(&tag, encoded.type_attr)?;
    // Metadata describes the old value. A cleared cell keeps only its style.
    if cell_content_is_empty(current) {
        for (name, index) in [("cm", current.metadata_cm()), ("vm", current.metadata_vm())] {
            if index.is_none() {
                local_edits.extend(attr_local_edits(&tag, name, None)?);
            }
        }
    }
    let inner = prefix_inner_xml(&encoded.inner, cell.prefix.as_deref());
    if cell.self_closing {
        let updated_tag = apply_local_edits(&tag_text, local_edits)?;
        let opened = expand_self_closing_tag(&updated_tag)?;
        let full = format!("{opened}{inner}</{}>", cell.qname);
        edits.replace_utf8(cell.start, cell.end, &full);
        return Ok(());
    }
    // Apply type attribute edits (if any) to the start tag only.
    apply_raw_local_tag_edits(encoding, xml, cell.start, &tag_text, local_edits, edits);
    // Replace/remove existing f/v/is children while preserving all other bytes.
    let mut children: Vec<&CellChildLayout> = cell.children.iter().collect();
    children.sort_by_key(|child| child.start);
    if let Some(first) = children.first() {
        edits.replace_utf8(first.start, first.end, &inner);
        for child in children.into_iter().skip(1) {
            edits.replace_raw(child.start, child.end, Vec::new());
        }
    } else {
        let anchor = cell
            .first_other_child_start
            .unwrap_or(cell.end_tag_start.unwrap_or(cell.end));
        edits.insert_utf8(anchor, &inner);
    }
    Ok(())
}

fn cell_type_edits(
    tag: &crate::lossless::RawStartTag,
    desired: Option<&str>,
) -> OoxmlResult<Vec<crate::lossless::LocalEdit>> {
    match desired {
        None => {
            if tag
                .attr("t")
                .is_some_and(|attribute| attribute.raw_value.trim() == "n")
            {
                Ok(Vec::new())
            } else {
                attr_local_edits(tag, "t", None)
            }
        }
        Some(value) => attr_local_edits(tag, "t", Some(value)),
    }
}

fn apply_raw_local_tag_edits(
    encoding: XmlEncoding,
    xml: &[u8],
    raw_start: usize,
    tag_text: &str,
    local_edits: Vec<crate::lossless::LocalEdit>,
    edits: &mut RawEditSet,
) {
    let _ = xml;
    for edit in local_edits {
        let start = raw_start + raw_delta(encoding, tag_text, edit.start);
        let end = raw_start + raw_delta(encoding, tag_text, edit.end);
        if start == end {
            edits.insert_utf8(start, &edit.replacement);
        } else {
            edits.replace_utf8(start, end, &edit.replacement);
        }
    }
}

fn find_cell(row: &RowLayout, col: u32) -> Option<&CellLayout> {
    // The scanner rejects cells that are not in column order.
    let position = row
        .cells
        .binary_search_by_key(&col, |cell| cell.addr.col())
        .ok()?;
    row.cells.get(position)
}

fn append_missing_row_xml(
    out: &mut String,
    row_prefix: Option<&str>,
    qname: &str,
    row_number: u32,
    cells: &mut [(CellAddr, &Cell, EncodedCellContent)],
) -> OoxmlResult<()> {
    cells.sort_by_key(|(addr, _, _)| addr.col());
    out.push_str(&format!("<{qname} r=\"{row_number}\">"));
    for (addr, cell, encoded) in cells.iter() {
        out.push_str(&build_new_cell_xml(row_prefix, *addr, cell, encoded)?);
    }
    out.push_str(&format!("</{qname}>"));
    Ok(())
}

fn qualified_name(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{local}"),
        _ => local.to_owned(),
    }
}

fn build_new_cell_xml(
    prefix: Option<&str>,
    addr: CellAddr,
    cell: &Cell,
    encoded: &EncodedCellContent,
) -> OoxmlResult<String> {
    let qname = qualified_name(prefix, "c");
    let mut attrs = format!(" r=\"{}\"", addr.to_a1());
    if let Some(style) = cell.style_index() {
        attrs.push_str(&format!(" s=\"{style}\""));
    }
    if let Some(cm) = cell.metadata_cm() {
        attrs.push_str(&format!(" cm=\"{cm}\""));
    }
    if let Some(vm) = cell.metadata_vm() {
        attrs.push_str(&format!(" vm=\"{vm}\""));
    }
    if let Some(cell_type) = encoded.type_attr {
        attrs.push_str(&format!(" t=\"{cell_type}\""));
    }
    if cell_content_is_empty(cell) {
        return Ok(format!("<{qname}{attrs}/>"));
    }
    let inner = prefix_inner_xml(&encoded.inner, prefix);
    Ok(format!("<{qname}{attrs}>{inner}</{qname}>"))
}

fn cell_content_is_empty(cell: &Cell) -> bool {
    matches!(cell.content(), CellContent::Value(CellValue::Empty))
}

fn worksheet_insertion_anchor(part: &str, root: &RootLayout) -> OoxmlResult<usize> {
    // Insert <sheetData> before the first known schema successor inside the
    // SpreadsheetML namespace. Unknown SpreadsheetML children make ordering
    // unprovable and fail closed; ignorable foreign-namespace markup is
    // preserved and skipped for the anchor decision.
    const SHEET_DATA_ORDER: u8 = 6;
    let mut anchor: Option<usize> = None;
    for child in &root.children {
        if child.namespace.as_deref() != Some(root.namespace.as_str()) {
            continue;
        }
        if let Some(order) = worksheet_child_order(&child.local) {
            if order > SHEET_DATA_ORDER && anchor.is_none() {
                anchor = Some(child.start);
            }
        } else {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cannot insert <sheetData> because worksheet child <{}> has unprovable schema order",
                    child.local
                ),
            });
        }
    }
    anchor
        .or(root.end_tag_start)
        .ok_or_else(|| invalid_worksheet(part, "worksheet root has no insertion point"))
}

pub(crate) fn worksheet_child_order(local: &str) -> Option<u8> {
    Some(match local {
        "sheetPr" => 1,
        "dimension" => 2,
        "sheetViews" => 3,
        "sheetFormatPr" => 4,
        "cols" => 5,
        "sheetData" => 6,
        "sheetCalcPr" => 7,
        "sheetProtection" => 8,
        "protectedRanges" => 9,
        "scenarios" => 10,
        "autoFilter" => 11,
        "sortState" => 12,
        "dataConsolidate" => 13,
        "customSheetViews" => 14,
        "mergeCells" => 15,
        "phoneticPr" => 16,
        "conditionalFormatting" => 17,
        "dataValidations" => 18,
        "hyperlinks" => 19,
        "printOptions" => 20,
        "pageMargins" => 21,
        "pageSetup" => 22,
        "headerFooter" => 23,
        "rowBreaks" => 24,
        "colBreaks" => 25,
        "customProperties" => 26,
        "cellWatches" => 27,
        "ignoredErrors" => 28,
        "smartTags" => 29,
        "drawing" => 30,
        "legacyDrawing" => 31,
        "legacyDrawingHF" => 32,
        "picture" => 33,
        "oleObjects" => 34,
        "controls" => 35,
        "webPublishItems" => 36,
        "tableParts" => 37,
        "extLst" => 38,
        _ => return None,
    })
}

fn apply_dimension_update(
    part: &str,
    xml: &[u8],
    encoding: XmlEncoding,
    dimension: &DimensionLayout,
    cells: &[CellAddr],
    edits: &mut RawEditSet,
) -> OoxmlResult<()> {
    let tag_text = decode_start_tag_for_edit(
        part,
        encoding,
        xml,
        dimension.start,
        dimension.start_tag_end,
    )?;
    let tag = parse_start_tag(&tag_text).map_err(|detail| {
        invalid_worksheet(part, format!("malformed <dimension> start tag: {detail}"))
    })?;
    let Some(ref_attr) = tag.attr("ref") else {
        return Err(OoxmlError::UnsupportedEdit {
            detail: "<dimension> element has no ref attribute; cannot update bounds losslessly"
                .to_owned(),
        });
    };
    let raw_ref = ref_attr.raw_value.trim();
    let mut range = RangeRef::parse_a1(raw_ref).map_err(|error| OoxmlError::UnsupportedEdit {
        detail: format!("<dimension ref={raw_ref:?}> is not a provable cell range: {error}"),
    })?;
    if range.is_whole_columns() || range.is_whole_rows() {
        return Err(OoxmlError::UnsupportedEdit {
            detail: "<dimension> with whole-row/column bounds cannot be updated losslessly"
                .to_owned(),
        });
    }
    let mut top_left = range.top_left();
    let mut bottom_right = range.bottom_right();
    let mut changed = false;
    for addr in cells {
        let mut min_row = top_left.row();
        let mut max_row = bottom_right.row();
        let mut min_col = top_left.col();
        let mut max_col = bottom_right.col();
        if addr.row() < min_row {
            min_row = addr.row();
            changed = true;
        }
        if addr.row() > max_row {
            max_row = addr.row();
            changed = true;
        }
        if addr.col() < min_col {
            min_col = addr.col();
            changed = true;
        }
        if addr.col() > max_col {
            max_col = addr.col();
            changed = true;
        }
        if changed {
            top_left = CellAddr::new(min_row, min_col).map_err(|error| {
                invalid_worksheet(part, format!("invalid dimension extent: {error}"))
            })?;
            bottom_right = CellAddr::new(max_row, max_col).map_err(|error| {
                invalid_worksheet(part, format!("invalid dimension extent: {error}"))
            })?;
        }
    }
    if !changed {
        return Ok(());
    }
    range = RangeRef::from_addrs(top_left, bottom_right)
        .map_err(|error| invalid_worksheet(part, format!("invalid dimension range: {error}")))?;
    let new_ref = format!(
        "{}:{}",
        range.top_left().to_a1(),
        range.bottom_right().to_a1()
    );
    let local_edits = attr_local_edits(&tag, "ref", Some(&new_ref))?;
    apply_raw_local_tag_edits(
        encoding,
        xml,
        dimension.start,
        &tag_text,
        local_edits,
        edits,
    );
    Ok(())
}
