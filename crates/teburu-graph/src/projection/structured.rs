use super::{
    BTreeMap, CellAddr, GraphValue, ModelIndex, RangeBounds, RangeForm, RangeKey, RangeRef,
    RangeSheetScope, RangeSpec, ResolutionStatus, ResolvedRange, SheetMeta, StructuredCompoundItem,
    StructuredKeyword, StructuredReference, StructuredSpecifier, Table, TableGeometry, ids,
    print_structured_reference, put_bounds_properties, put_str, put_u32_int,
};
use crate::Text;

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

pub(super) fn structured_spec(
    index: &ModelIndex,
    current: &SheetMeta,
    anchor: Option<CellAddr>,
    reference: &StructuredReference,
) -> RangeSpec {
    let table = match reference.table.as_ref() {
        Some(table_name) => index.table_by_name(table_name),
        None => anchor.and_then(|addr| index.table_for_cell(&current.id, addr)),
    };
    let uses_this_row = specifier_uses_this_row(&reference.specifier);
    let anchor_suffix = if uses_this_row {
        format!(
            "@row={}",
            anchor.map_or_else(|| "none".to_owned(), |addr| addr.row().to_string())
        )
    } else {
        String::new()
    };
    let specifier_only = print_structured_reference(&StructuredReference {
        table: None,
        specifier: reference.specifier.clone(),
    });

    if let Some(table) = table {
        let sheet_meta = index.sheet_meta(table.sheet());
        let canonical_text = print_structured_reference(&StructuredReference {
            table: Some(table.name().to_owned()),
            specifier: reference.specifier.clone(),
        });
        let key_detail = format!("{canonical_text}{anchor_suffix}");
        let scope_name =
            sheet_meta.map_or_else(|| table.sheet().to_string(), |meta| meta.name.to_string());
        let key = RangeKey::new(
            RangeForm::Structured,
            RangeSheetScope::Single(scope_name.clone()),
            None,
            Some(key_detail),
        );
        let resolved_bounds = resolve_structured_bounds(table, &reference.specifier, anchor);
        let resolution = if resolved_bounds.is_ok() && sheet_meta.is_some() {
            ResolutionStatus::Resolved
        } else {
            ResolutionStatus::Unresolved
        };
        let mut properties = BTreeMap::new();
        put_str(&mut properties, "sheet", &scope_name);
        if let Some(meta) = sheet_meta {
            put_str(&mut properties, "sheet_id", meta.id.to_text().as_str());
        }
        put_u32_int(&mut properties, "table_id", table.id());
        put_str(&mut properties, "table", table.name());
        put_str(&mut properties, "specifier", &specifier_only);
        put_str(&mut properties, "structured", &canonical_text);
        if uses_this_row {
            match anchor {
                Some(addr) => put_u32_int(&mut properties, "anchor_row", addr.row()),
                None => {
                    properties.insert(Text::from_static("anchor_row"), GraphValue::Null);
                }
            }
        }
        let mut resolved_range = None;
        match resolved_bounds {
            Ok(bounds) => {
                if let Some(meta) = sheet_meta {
                    put_bounds_properties(&mut properties, bounds);
                    resolved_range = Some(ResolvedRange {
                        sheet_ids: vec![meta.id.clone()],
                        bounds,
                    });
                }
            }
            Err(reason) => {
                put_str(&mut properties, "resolution_reason", reason);
            }
        }
        RangeSpec::new(key, canonical_text, resolution, properties)
            .with_resolved(resolved_range)
            .with_structured_table(Some(ids::table_node_id(&index.workbook_id, table.name())))
    } else {
        let canonical_text = print_structured_reference(reference);
        let key_detail = format!("{canonical_text}{anchor_suffix}");
        let key = RangeKey::new(
            RangeForm::Structured,
            RangeSheetScope::None,
            None,
            Some(key_detail),
        );
        let mut properties = BTreeMap::new();
        if let Some(table_name) = &reference.table {
            put_str(&mut properties, "table", &table_name.to_lowercase());
        }
        put_str(&mut properties, "specifier", &specifier_only);
        put_str(&mut properties, "structured", &canonical_text);
        if uses_this_row {
            match anchor {
                Some(addr) => put_u32_int(&mut properties, "anchor_row", addr.row()),
                None => {
                    properties.insert(Text::from_static("anchor_row"), GraphValue::Null);
                }
            }
        }
        put_str(&mut properties, "resolution_reason", "table not found");
        RangeSpec::new(
            key,
            canonical_text,
            ResolutionStatus::Unresolved,
            properties,
        )
    }
}

impl<'a> TableGeometry<'a> {
    pub(super) fn new(table: &'a Table) -> Result<Self, &'static str> {
        let RangeRef::Cells { start, end } = table.reference() else {
            return Err("table reference is not a cell rectangle");
        };
        Ok(Self {
            table,
            top: start.addr().row(),
            bottom: end.addr().row(),
            left: start.addr().col(),
            header: table.header_row_count(),
            totals: table.totals_row_count(),
        })
    }

    pub(super) fn right(&self) -> u32 {
        self.left + (self.table.columns().len() as u32).saturating_sub(1)
    }

    fn data_interval(&self) -> Result<(u32, u32), &'static str> {
        let data_start = self
            .top
            .checked_add(self.header)
            .ok_or("table rows overflow")?;
        let data_end = self
            .bottom
            .checked_sub(self.totals)
            .ok_or("table has no data rows")?;
        if data_start > data_end {
            return Err("table has no data rows");
        }
        Ok((data_start, data_end))
    }

    fn keyword_interval(
        &self,
        keyword: StructuredKeyword,
        anchor: Option<CellAddr>,
    ) -> Result<(u32, u32), &'static str> {
        match keyword {
            StructuredKeyword::All => Ok((self.top, self.bottom)),
            StructuredKeyword::Data => self.data_interval(),
            StructuredKeyword::Headers => {
                if self.header > 0 {
                    Ok((self.top, self.top))
                } else {
                    Err("table has no header row")
                }
            }
            StructuredKeyword::Totals => {
                if self.totals > 0 {
                    Ok((self.bottom, self.bottom))
                } else {
                    Err("table has no totals row")
                }
            }
            StructuredKeyword::ThisRow => {
                let Some(anchor) = anchor else {
                    return Err("this-row reference has no formula cell anchor");
                };
                let row = anchor.row();
                if row < self.top || row > self.bottom {
                    return Err("this-row reference anchor is outside table");
                }
                Ok((row, row))
            }
        }
    }

    pub(super) fn column(&self, name: &str) -> Result<u32, &'static str> {
        let folded = name.to_lowercase();
        let index = self
            .table
            .columns()
            .iter()
            .position(|column| column.name().to_lowercase() == folded)
            .ok_or("unknown structured column")?;
        let offset = u32::try_from(index).map_err(|_| "structured column index overflow")?;
        let col = self
            .left
            .checked_add(offset)
            .ok_or("structured column overflow")?;
        if col > self.right() {
            return Err("structured column is outside table");
        }
        Ok(col)
    }
}

fn merge_intervals(
    mut intervals: Vec<(u32, u32)>,
    error: &'static str,
) -> Result<(u32, u32), &'static str> {
    intervals.sort_unstable();
    let Some(&(first_start, first_end)) = intervals.first() else {
        return Err(error);
    };
    let mut current_start = first_start;
    let mut current_end = first_end;
    for &(start, end) in intervals.iter().skip(1) {
        if start <= current_end.saturating_add(1) {
            current_end = current_end.max(end);
        } else {
            return Err(error);
        }
    }
    if current_start > current_end {
        current_start = current_end;
    }
    Ok((current_start, current_end))
}

fn resolve_structured_bounds(
    table: &Table,
    specifier: &StructuredSpecifier,
    anchor: Option<CellAddr>,
) -> Result<RangeBounds, &'static str> {
    let geometry = TableGeometry::new(table)?;
    let left = geometry.left;
    let right = geometry.right();
    let build = |top: u32,
                 bottom: u32,
                 col_start: u32,
                 col_end: u32|
     -> Result<RangeBounds, &'static str> {
        let top_left =
            CellAddr::new(top, col_start).map_err(|_| "structured bounds outside worksheet")?;
        let bottom_right =
            CellAddr::new(bottom, col_end).map_err(|_| "structured bounds outside worksheet")?;
        Ok(RangeBounds::Cells {
            top_left,
            bottom_right,
        })
    };
    match specifier {
        StructuredSpecifier::Column(column) => {
            let (row_start, row_end) = geometry.data_interval()?;
            let col = geometry.column(&column.name)?;
            build(row_start, row_end, col, col)
        }
        StructuredSpecifier::ThisRow(column) => {
            let Some(anchor) = anchor else {
                return Err("this-row reference has no formula cell anchor");
            };
            let row = anchor.row();
            if row < geometry.top || row > geometry.bottom {
                return Err("this-row reference anchor is outside table");
            }
            let (col_start, col_end) = match column {
                Some(column) => {
                    let col = geometry.column(&column.name)?;
                    (col, col)
                }
                None => (left, right),
            };
            build(row, row, col_start, col_end)
        }
        StructuredSpecifier::Keyword(keyword) => {
            let (row_start, row_end) = geometry.keyword_interval(*keyword, anchor)?;
            build(row_start, row_end, left, right)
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
                        let col = geometry.column(&column.name)?;
                        col_intervals.push((col, col));
                    }
                    StructuredCompoundItem::ColumnRange { start, end } => {
                        let start_col = geometry.column(&start.name)?;
                        let end_col = geometry.column(&end.name)?;
                        if start_col > end_col {
                            return Err("inverted structured column range");
                        }
                        col_intervals.push((start_col, end_col));
                    }
                }
            }
            if row_intervals.is_empty() {
                row_intervals.push(geometry.data_interval()?);
            }
            if col_intervals.is_empty() {
                col_intervals.push((left, right));
            }
            let (row_start, row_end) =
                merge_intervals(row_intervals, "discontiguous structured rows")?;
            let (col_start, col_end) =
                merge_intervals(col_intervals, "discontiguous structured columns")?;
            build(row_start, row_end, col_start, col_end)
        }
    }
}
