use super::{
    BTreeMap, BTreeSet, CellAddr, CellBuilder, CellChildKind, CellChildLayout, CellLayout,
    DimensionLayout, Event, Limits, MAX_COLS, MAX_ROWS, NamespaceScope, OoxmlError, OoxmlResult,
    RootChildLayout, RootLayout, RowBuilder, RowLayout, SheetDataLayout, WorksheetLayout,
    XmlEncoding, invalid_worksheet, is_spreadsheet_namespace, split_qname, visit_xml_events,
};

pub(crate) fn scan_worksheet_xml(
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<WorksheetLayout> {
    scan_worksheet_xml_for_rows(part, xml, limits, None)
}

pub(crate) fn scan_worksheet_xml_for_rows(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    target_rows: Option<&BTreeSet<u32>>,
) -> OoxmlResult<WorksheetLayout> {
    if xml.len() as u64 > limits.max_entry_bytes {
        return Err(OoxmlError::PartTooLarge {
            part: part.to_owned(),
            size: xml.len() as u64,
            limit: limits.max_entry_bytes,
        });
    }
    let mut encoding: Option<XmlEncoding> = None;
    let mut scope = NamespaceScope::new();
    let mut root: Option<RootLayout> = None;
    let mut root_namespace: Option<String> = None;
    let mut root_open_child: Option<usize> = None;
    let mut root_open_child_ended: Option<usize> = None;
    let mut sheet_data_builder: Option<SheetDataLayout> = None;
    let mut sheet_data_open_depth: Option<u32> = None;
    let mut rows: BTreeMap<u32, RowLayout> = BTreeMap::new();
    let mut dimension: Option<DimensionLayout> = None;
    let mut current_row: Option<RowBuilder> = None;
    let mut current_cell: Option<CellBuilder> = None;
    let mut skipped_cell: Option<(CellAddr, u8)> = None;
    let mut open_cell_child: Option<(CellChildKind, usize)> = None;
    let mut last_row: u32 = 0;

    visit_xml_events(part, xml, limits, |event, depth, span| {
        encoding = Some(span.encoding);
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let raw_start = span.raw_start;
                let raw_end = span.raw_end;
                scope.push_frame(part, element, raw_start)?;
                let raw_name = element.name().into_inner();
                let (prefix, local) = split_qname(part, raw_name, raw_start)?;
                let namespace = scope.resolve(prefix.unwrap_or(""));

                if depth == 1 {
                    if root.is_some() {
                        return Err(invalid_worksheet(part, "multiple <worksheet> roots"));
                    }
                    if local != "worksheet" || !is_spreadsheet_namespace(namespace) {
                        return Err(invalid_worksheet(
                            part,
                            format!(
                                "expected <worksheet> in a SpreadsheetML namespace, found <{raw_name}> with namespace {namespace:?}"
                            ),
                        ));
                    }
                    let ns = namespace.unwrap_or_default().to_owned();
                    root_namespace = Some(ns.clone());
                    root = Some(RootLayout {
                        prefix: prefix.map(str::to_owned),
                        qname: raw_name.to_owned(),
                        namespace: ns,
                        start: raw_start,
                        start_tag_end: raw_end,
                        end: if is_empty { raw_end } else { 0 },
                        end_tag_start: None,
                        end_tag_end: None,
                        self_closing: is_empty,
                        children: Vec::new(),
                    });
                } else if depth == 2 {
                    let root_layout = root.as_mut().ok_or_else(|| {
                        invalid_worksheet(part, "element outside <worksheet> root")
                    })?;
                    let child_index = root_layout.children.len();
                    root_layout.children.push(RootChildLayout {
                        local: local.to_owned(),
                        namespace: namespace.map(str::to_owned),
                        start: raw_start,
                        end: if is_empty { raw_end } else { 0 },
                        self_closing: is_empty,
                    });
                    if !is_empty {
                        root_open_child = Some(child_index);
                    }
                    let is_root_ns = root_namespace.as_deref() == namespace;
                    if is_root_ns && local == "sheetData" {
                        if sheet_data_builder.is_some() {
                            return Err(invalid_worksheet(part, "duplicate <sheetData> element"));
                        }
                        sheet_data_builder = Some(SheetDataLayout {
                            prefix: prefix.map(str::to_owned),
                            qname: raw_name.to_owned(),
                            start: raw_start,
                            start_tag_end: raw_end,
                            end: if is_empty { raw_end } else { 0 },
                            end_tag_start: None,
                            end_tag_end: None,
                            self_closing: is_empty,
                            other_child_start: None,
                        });
                        if !is_empty {
                            sheet_data_open_depth = Some(depth);
                        }
                    } else if is_root_ns && local == "dimension" {
                        if dimension.is_some() {
                            return Err(invalid_worksheet(part, "duplicate <dimension> element"));
                        }
                        dimension = Some(DimensionLayout {
                            start: raw_start,
                            start_tag_end: raw_end,
                        });
                    }
                } else if depth == 3
                    && sheet_data_open_depth == Some(2)
                    && let Some(row_builder) = &mut current_row
                {
                    // A nested row directly under a row is malformed; cells are
                    // handled at depth 4.
                    let _ = row_builder;
                    return Err(invalid_worksheet(part, "nested <row> element"));
                } else if depth == 3 && sheet_data_open_depth == Some(2) {
                    let is_root_ns = root_namespace.as_deref() == namespace;
                    if is_root_ns && local == "row" {
                        if current_row.is_some() {
                            return Err(invalid_worksheet(part, "nested <row> element"));
                        }
                        let [row_value] =
                            crate::xml::local_attributes(part, element, ["r"], raw_start as u64)?;
                        let (row_number, has_r) = if let Some(text) = row_value {
                            let trimmed = text.trim();
                            let row = trimmed.parse::<u32>().map_err(|_| {
                                invalid_worksheet(part, format!("invalid row number {trimmed:?}"))
                            })?;
                            if row == 0 || row > MAX_ROWS {
                                return Err(invalid_worksheet(
                                    part,
                                    format!("row number {row} is out of bounds (1..={MAX_ROWS})"),
                                ));
                            }
                            (row, true)
                        } else {
                            let row = last_row
                                .checked_add(1)
                                .ok_or_else(|| invalid_worksheet(part, "row number overflow"))?;
                            if row > MAX_ROWS {
                                return Err(invalid_worksheet(
                                    part,
                                    format!(
                                        "inferred row number {row} is out of bounds (1..={MAX_ROWS})"
                                    ),
                                ));
                            }
                            (row, false)
                        };
                        if row_number <= last_row {
                            return Err(invalid_worksheet(
                                part,
                                format!(
                                    "row {row_number} is out of order or duplicated (previous row {last_row})"
                                ),
                            ));
                        }
                        last_row = row_number;
                        let keep_cells = target_rows.is_none_or(|rows| rows.contains(&row_number));
                        if is_empty {
                            let layout = RowLayout {
                                row_number,
                                has_r,
                                prefix: keep_cells.then(|| prefix.map(str::to_owned)).flatten(),
                                qname: if keep_cells {
                                    raw_name.to_owned()
                                } else {
                                    String::new()
                                },
                                start: raw_start,
                                start_tag_end: raw_end,
                                end: raw_end,
                                end_tag_start: None,
                                self_closing: true,
                                cells: Vec::new(),
                                first_other_child_start: None,
                            };
                            if rows.insert(row_number, layout).is_some() {
                                return Err(invalid_worksheet(part, "duplicate row"));
                            }
                        } else {
                            current_row = Some(RowBuilder {
                                row_number,
                                has_r,
                                keep_cells,
                                prefix: keep_cells.then(|| prefix.map(str::to_owned)).flatten(),
                                qname: if keep_cells {
                                    raw_name.to_owned()
                                } else {
                                    String::new()
                                },
                                start: raw_start,
                                start_tag_end: raw_end,
                                cells: Vec::new(),
                                previous_col: 0,
                                first_other_child_start: None,
                            });
                        }
                    } else if let Some(sheet_data) = &mut sheet_data_builder
                        && sheet_data.other_child_start.is_none()
                    {
                        sheet_data.other_child_start = Some(raw_start);
                    }
                } else if depth == 4
                    && let Some(row) = &mut current_row
                {
                    let is_root_ns = root_namespace.as_deref() == namespace;
                    if is_root_ns && local == "c" {
                        if current_cell.is_some() || skipped_cell.is_some() {
                            return Err(invalid_worksheet(part, "nested <c> element"));
                        }
                        let [r_value] =
                            crate::xml::local_attributes(part, element, ["r"], raw_start as u64)?;
                        let (addr, has_r) = if let Some(text) = r_value {
                            let trimmed = text.trim();
                            let addr = CellAddr::parse_a1(trimmed).map_err(|error| {
                                invalid_worksheet(
                                    part,
                                    format!(
                                        "invalid cell reference {trimmed:?} in row {}: {error}",
                                        row.row_number
                                    ),
                                )
                            })?;
                            if addr.row() != row.row_number {
                                return Err(invalid_worksheet(
                                    part,
                                    format!(
                                        "cell {addr} does not belong to enclosing row {}",
                                        row.row_number
                                    ),
                                ));
                            }
                            if addr.col() <= row.previous_col {
                                return Err(invalid_worksheet(
                                    part,
                                    format!(
                                        "cell {addr} is out of order or duplicated (previous column {})",
                                        row.previous_col
                                    ),
                                ));
                            }
                            row.previous_col = addr.col();
                            (addr, true)
                        } else {
                            let col = row
                                .previous_col
                                .checked_add(1)
                                .ok_or_else(|| invalid_worksheet(part, "cell column overflow"))?;
                            if col > MAX_COLS {
                                return Err(invalid_worksheet(
                                    part,
                                    format!(
                                        "inferred column {col} in row {} exceeds {MAX_COLS}",
                                        row.row_number
                                    ),
                                ));
                            }
                            let addr = CellAddr::new(row.row_number, col).map_err(|error| {
                                invalid_worksheet(
                                    part,
                                    format!(
                                        "invalid inferred cell address in row {}: {error}",
                                        row.row_number
                                    ),
                                )
                            })?;
                            row.previous_col = col;
                            (addr, false)
                        };
                        if !row.keep_cells {
                            if !is_empty {
                                skipped_cell = Some((addr, 0));
                            }
                        } else {
                            let builder = CellBuilder {
                                addr,
                                has_r,
                                prefix: prefix.map(str::to_owned),
                                qname: raw_name.to_owned(),
                                start: raw_start,
                                start_tag_end: raw_end,
                                children: Vec::new(),
                                first_other_child_start: None,
                                complex_formula: false,
                            };
                            if is_empty {
                                row.cells.push(CellLayout {
                                    addr: builder.addr,
                                    has_r: builder.has_r,
                                    prefix: builder.prefix,
                                    qname: builder.qname,
                                    start: builder.start,
                                    start_tag_end: builder.start_tag_end,
                                    end: raw_end,
                                    end_tag_start: None,
                                    self_closing: true,
                                    children: Vec::new(),
                                    first_other_child_start: None,
                                    complex_formula: false,
                                });
                            } else {
                                current_cell = Some(builder);
                            }
                        }
                    } else if row.first_other_child_start.is_none() {
                        row.first_other_child_start = Some(raw_start);
                    }
                } else if depth == 5 {
                    let is_root_ns = root_namespace.as_deref() == namespace;
                    if let Some(cell) = &mut current_cell {
                        if is_root_ns
                            && local == "f"
                            && let [Some(formula_type)] = crate::xml::local_attributes(
                                part,
                                element,
                                ["t"],
                                raw_start as u64,
                            )?
                            && formula_type.trim() != "normal"
                        {
                            cell.complex_formula = true;
                        }
                        if is_root_ns && let Some(kind) = CellChildKind::from_local(local) {
                            if cell.children.iter().any(|child| child.kind == kind) {
                                return Err(invalid_worksheet(
                                    part,
                                    format!("cell {} has duplicate <{local}> element", cell.addr),
                                ));
                            }
                            if is_empty {
                                cell.children.push(CellChildLayout {
                                    kind,
                                    start: raw_start,
                                    end: raw_end,
                                });
                            } else {
                                open_cell_child = Some((kind, raw_start));
                            }
                        } else if cell.first_other_child_start.is_none() {
                            cell.first_other_child_start = Some(raw_start);
                        }
                    } else if let Some((addr, seen_mask)) = &mut skipped_cell
                        && is_root_ns
                        && let Some(kind) = CellChildKind::from_local(local)
                    {
                        let bit = kind.bit();
                        if *seen_mask & bit != 0 {
                            return Err(invalid_worksheet(
                                part,
                                format!("cell {addr} has duplicate <{local}> element"),
                            ));
                        }
                        *seen_mask |= bit;
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
                Ok(())
            }
            Event::End(element) => {
                let start = span.raw_start;
                let end = span.raw_end;
                let _ = element;
                if depth == 5
                    && let Some((child_kind, child_start)) = open_cell_child.take()
                {
                    if let Some(cell) = &mut current_cell {
                        if cell.children.iter().any(|child| child.kind == child_kind) {
                            return Err(invalid_worksheet(
                                part,
                                format!(
                                    "cell {} has duplicate <{}> element",
                                    cell.addr,
                                    child_kind.as_str()
                                ),
                            ));
                        }
                        cell.children.push(CellChildLayout {
                            kind: child_kind,
                            start: child_start,
                            end,
                        });
                    }
                } else if depth == 4 {
                    skipped_cell = None;
                    if let Some(builder) = current_cell.take()
                        && let Some(row) = &mut current_row
                    {
                        row.cells.push(CellLayout {
                            addr: builder.addr,
                            has_r: builder.has_r,
                            prefix: builder.prefix,
                            qname: builder.qname,
                            start: builder.start,
                            start_tag_end: builder.start_tag_end,
                            end,
                            end_tag_start: Some(start),
                            self_closing: false,
                            children: builder.children,
                            first_other_child_start: builder.first_other_child_start,
                            complex_formula: builder.complex_formula,
                        });
                    }
                } else if depth == 3
                    && let Some(builder) = current_row.take()
                {
                    let layout = RowLayout {
                        row_number: builder.row_number,
                        has_r: builder.has_r,
                        prefix: builder.prefix,
                        qname: builder.qname,
                        start: builder.start,
                        start_tag_end: builder.start_tag_end,
                        end,
                        end_tag_start: Some(start),
                        self_closing: false,
                        cells: builder.cells,
                        first_other_child_start: builder.first_other_child_start,
                    };
                    if rows.insert(layout.row_number, layout).is_some() {
                        return Err(invalid_worksheet(part, "duplicate row"));
                    }
                } else if depth == 2 {
                    if let Some(index) = root_open_child.take()
                        && let Some(root_layout) = root.as_mut()
                        && let Some(child) = root_layout.children.get_mut(index)
                    {
                        child.end = end;
                        child.self_closing = false;
                        root_open_child_ended = Some(index);
                    }
                    if sheet_data_open_depth == Some(2)
                        && let Some(sheet_data) = &mut sheet_data_builder
                    {
                        sheet_data.end = end;
                        sheet_data.end_tag_start = Some(start);
                        sheet_data.end_tag_end = Some(end);
                        sheet_data.self_closing = false;
                        sheet_data_open_depth = None;
                    }
                } else if depth == 1
                    && let Some(root_layout) = root.as_mut()
                {
                    root_layout.end = end;
                    root_layout.end_tag_start = Some(start);
                    root_layout.end_tag_end = Some(end);
                    root_layout.self_closing = false;
                }
                let _ = root_open_child_ended;
                scope.pop_frame();
                Ok(())
            }
            Event::Decl(_)
            | Event::Comment(_)
            | Event::PI(_)
            | Event::Text(_)
            | Event::CData(_)
            | Event::GeneralRef(_)
            | Event::Eof => Ok(()),
            Event::DocType(_) => Err(OoxmlError::DtdForbidden {
                part: part.to_owned(),
            }),
        }
    })?;

    let encoding = encoding.ok_or_else(|| invalid_worksheet(part, "empty XML document"))?;
    let root = root.ok_or_else(|| invalid_worksheet(part, "missing <worksheet> root element"))?;
    let sheet_data = sheet_data_builder;
    if let Some(sheet_data) = &sheet_data {
        if sheet_data.self_closing {
            // Fine: empty sheetData.
        } else if sheet_data.end_tag_start.is_none() {
            return Err(invalid_worksheet(part, "unterminated <sheetData>"));
        }
    }
    Ok(WorksheetLayout {
        encoding,
        root,
        sheet_data,
        rows,
        dimension,
    })
}
