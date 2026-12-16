use super::{
    BoundStructuredReference, BoundTableColumn, CellAddr, CoreCellRef, ModelIndex, RangeRef,
    SheetMeta, StructuredCompoundItem, StructuredKeyword, StructuredReference, StructuredSpecifier,
    StructuredStatus, Table, TableGeometry,
};

fn specifier_uses_this_row(specifier: &StructuredSpecifier) -> bool {
    match specifier {
        StructuredSpecifier::ThisRow(_) => true,
        StructuredSpecifier::Compound(items) => items.iter().any(|item| {
            matches!(
                item,
                StructuredCompoundItem::Keyword(StructuredKeyword::ThisRow)
            )
        }),
        StructuredSpecifier::Column(_) | StructuredSpecifier::Keyword(_) => false,
    }
}

impl<'a> TableGeometry<'a> {
    pub(super) fn new(table: &'a Table) -> Result<Self, String> {
        let RangeRef::Cells { start, end } = table.reference() else {
            return Err("table reference is not a cell rectangle".to_owned());
        };
        Ok(Self {
            table,
            top: start.addr().row(),
            bottom: end.addr().row(),
            left: start.addr().col(),
            right: end.addr().col(),
            header_rows: table.header_row_count(),
            totals_rows: table.totals_row_count(),
        })
    }

    fn data_interval(&self) -> Result<(u32, u32), String> {
        let start = self
            .top
            .checked_add(self.header_rows)
            .ok_or_else(|| "table row range overflows".to_owned())?;
        let end = self
            .bottom
            .checked_sub(self.totals_rows)
            .ok_or_else(|| "table has no data rows".to_owned())?;
        if start > end {
            return Err("table has no data rows".to_owned());
        }
        Ok((start, end))
    }

    fn keyword_interval(
        &self,
        keyword: StructuredKeyword,
        anchor: Option<CellAddr>,
    ) -> Result<(u32, u32), String> {
        match keyword {
            StructuredKeyword::All => Ok((self.top, self.bottom)),
            StructuredKeyword::Data => self.data_interval(),
            StructuredKeyword::Headers => {
                if self.header_rows > 0 {
                    Ok((self.top, self.top))
                } else {
                    Err("table has no header row".to_owned())
                }
            }
            StructuredKeyword::Totals => {
                if self.totals_rows > 0 {
                    Ok((self.bottom, self.bottom))
                } else {
                    Err("table has no totals row".to_owned())
                }
            }
            StructuredKeyword::ThisRow => {
                let Some(anchor) = anchor else {
                    return Err("this-row reference has no formula cell anchor".to_owned());
                };
                let row = anchor.row();
                if row < self.top || row > self.bottom {
                    return Err("this-row reference anchor is outside table".to_owned());
                }
                Ok((row, row))
            }
        }
    }

    fn column_coord(&self, name: &str) -> Result<u32, String> {
        let folded = name.to_lowercase();
        let index = self
            .table
            .columns()
            .iter()
            .position(|column| column.name().to_lowercase() == folded)
            .ok_or_else(|| format!("unknown structured column '{name}'"))?;
        let offset = u32::try_from(index).map_err(|_| "column index overflow".to_owned())?;
        let col = self
            .left
            .checked_add(offset)
            .ok_or_else(|| "structured column coordinate overflow".to_owned())?;
        if col > self.right {
            return Err("structured column is outside table".to_owned());
        }
        Ok(col)
    }
}

fn merge_intervals(mut intervals: Vec<(u32, u32)>, error: &str) -> Result<(u32, u32), String> {
    intervals.sort_unstable();
    let Some(&(first_start, first_end)) = intervals.first() else {
        return Err(error.to_owned());
    };
    let mut current_start = first_start;
    let mut current_end = first_end;
    for &(start, end) in intervals.iter().skip(1) {
        if start <= current_end.saturating_add(1) {
            current_end = current_end.max(end);
        } else {
            return Err(error.to_owned());
        }
    }
    if current_start > current_end {
        current_start = current_end;
    }
    Ok((current_start, current_end))
}

fn structured_bounds(
    geometry: &TableGeometry<'_>,
    specifier: &StructuredSpecifier,
    anchor: Option<CellAddr>,
) -> Result<RangeRef, String> {
    let (row_start, row_end, col_start, col_end) = match specifier {
        StructuredSpecifier::Column(column) => {
            let (start, end) = geometry.data_interval()?;
            let col = geometry.column_coord(&column.name)?;
            (start, end, col, col)
        }
        StructuredSpecifier::ThisRow(column) => {
            let (start, end) = geometry.keyword_interval(StructuredKeyword::ThisRow, anchor)?;
            let (left, right) = match column {
                Some(column) => {
                    let col = geometry.column_coord(&column.name)?;
                    (col, col)
                }
                None => (geometry.left, geometry.right),
            };
            (start, end, left, right)
        }
        StructuredSpecifier::Keyword(keyword) => {
            let (start, end) = geometry.keyword_interval(*keyword, anchor)?;
            (start, end, geometry.left, geometry.right)
        }
        StructuredSpecifier::Compound(items) => {
            let mut row_intervals = Vec::new();
            let mut col_intervals = Vec::new();
            for item in items {
                match item {
                    StructuredCompoundItem::Keyword(keyword) => {
                        row_intervals.push(geometry.keyword_interval(*keyword, anchor)?);
                    }
                    StructuredCompoundItem::Column(column) => {
                        let col = geometry.column_coord(&column.name)?;
                        col_intervals.push((col, col));
                    }
                    StructuredCompoundItem::ColumnRange { start, end } => {
                        let start_col = geometry.column_coord(&start.name)?;
                        let end_col = geometry.column_coord(&end.name)?;
                        if start_col > end_col {
                            return Err("inverted structured column range".to_owned());
                        }
                        col_intervals.push((start_col, end_col));
                    }
                }
            }
            if row_intervals.is_empty() {
                row_intervals.push(geometry.data_interval()?);
            }
            if col_intervals.is_empty() {
                col_intervals.push((geometry.left, geometry.right));
            }
            let (row_start, row_end) =
                merge_intervals(row_intervals, "discontiguous structured rows")?;
            let (col_start, col_end) =
                merge_intervals(col_intervals, "discontiguous structured columns")?;
            (row_start, row_end, col_start, col_end)
        }
    };
    let top_left =
        CellAddr::new(row_start, col_start).map_err(|_| "structured bounds outside worksheet")?;
    let bottom_right =
        CellAddr::new(row_end, col_end).map_err(|_| "structured bounds outside worksheet")?;
    RangeRef::cells(CoreCellRef::new(top_left), CoreCellRef::new(bottom_right))
        .map_err(|_| "structured bounds are inverted".to_owned())
}

pub(super) fn resolve_structured_reference(
    index: &ModelIndex<'_>,
    current: &SheetMeta,
    anchor: Option<CellAddr>,
    reference: &StructuredReference,
) -> BoundStructuredReference {
    let uses_this_row = specifier_uses_this_row(&reference.specifier);
    let anchor_row = if uses_this_row {
        anchor.map(CellAddr::row)
    } else {
        None
    };
    let unresolved = |reason: String, table: Option<&Table>| {
        let sheet_meta = table.and_then(|table| index.sheet_meta_by_id(table.sheet()));
        BoundStructuredReference {
            reference: reference.clone(),
            status: StructuredStatus::Unresolved { reason },
            table_id: table.map(Table::id),
            table_name: table.map(|table| table.name().to_owned()),
            sheet_id: table.map(|table| table.sheet().clone()),
            sheet_name: sheet_meta.map(|meta| meta.name.clone()),
            bounds: None,
            anchor_row,
            uses_this_row,
            columns: Vec::new(),
        }
    };
    let table = if let Some(name) = reference.table.as_deref() {
        match index.table_by_name(name) {
            Some(table) => table,
            None => return unresolved(format!("table '{name}' not found"), None),
        }
    } else {
        let Some(anchor) = anchor else {
            return unresolved(
                "table-less structured reference requires a formula cell anchor".to_owned(),
                None,
            );
        };
        match index.table_for_anchor(&current.id, anchor) {
            Ok(Some(table)) => table,
            Ok(None) => {
                return unresolved("no table contains the formula cell anchor".to_owned(), None);
            }
            Err(reason) => return unresolved(reason, None),
        }
    };
    let geometry = match TableGeometry::new(table) {
        Ok(geometry) => geometry,
        Err(reason) => return unresolved(reason, Some(table)),
    };
    let bounds = match structured_bounds(&geometry, &reference.specifier, anchor) {
        Ok(bounds) => bounds,
        Err(reason) => return unresolved(reason, Some(table)),
    };
    let Some(sheet_meta) = index.sheet_meta_by_id(table.sheet()) else {
        return unresolved("table owning sheet not found".to_owned(), Some(table));
    };
    let RangeRef::Cells { start, end } = bounds else {
        return unresolved(
            "structured bounds are not a cell rectangle".to_owned(),
            Some(table),
        );
    };
    let col_start = start.addr().col();
    let col_end = end.addr().col();
    let mut columns = Vec::new();
    for (column_index, column) in table.columns().iter().enumerate() {
        let Ok(offset) = u32::try_from(column_index) else {
            continue;
        };
        let Some(col) = geometry.left.checked_add(offset) else {
            continue;
        };
        if col >= col_start && col <= col_end && col <= geometry.right {
            columns.push(BoundTableColumn {
                id: column.id(),
                name: column.name().to_owned(),
                index: column_index,
                col,
                has_calculated_formula: column.calculated_column_formula().is_some(),
                calculated_column_formula: column
                    .calculated_column_formula()
                    .map(|formula| formula.raw_text().to_owned()),
                totals_row_function: column.totals_row_function().map(str::to_owned),
                totals_row_label: column.totals_row_label().map(str::to_owned),
            });
        }
    }
    BoundStructuredReference {
        reference: reference.clone(),
        status: StructuredStatus::Resolved,
        table_id: Some(table.id()),
        table_name: Some(table.name().to_owned()),
        sheet_id: Some(sheet_meta.id.clone()),
        sheet_name: Some(sheet_meta.name.clone()),
        bounds: Some(bounds),
        anchor_row,
        uses_this_row,
        columns,
    }
}
