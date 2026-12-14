//! Table (`ListObject`) part parsing (`xl/tables/table*.xml`).
//!
//! Captures table id/name, reference range, header/totals row counts, columns,
//! column totals functions/labels, and calculated-column formulas. Unmodeled
//! table XML (auto filters, styles, extensions, totals formulas) remains raw
//! in the package.

use quick_xml::events::{BytesStart, Event};
use teburu_core::{Formula, Limits, RangeRef, SheetId, Table, TableColumn};

use crate::error::{OoxmlError, OoxmlResult};
use crate::xml::{append_xml_text, attribute_local_value, read_xml_events};

#[derive(Debug)]
struct TableMeta {
    id: u32,
    name: String,
    reference: RangeRef,
    header_row_count: u32,
    totals_row_count: u32,
}

#[derive(Debug)]
struct ColumnBuilder {
    id: u32,
    name: String,
    totals_row_function: Option<String>,
    totals_row_label: Option<String>,
    calculated_column_formula: Option<String>,
    formula_depth: Option<u32>,
}

impl ColumnBuilder {
    fn finish(self) -> OoxmlResult<TableColumn> {
        let mut column =
            TableColumn::new(self.id, self.name).map_err(|error| OoxmlError::Workbook { error })?;
        if let Some(function) = self.totals_row_function {
            column = column.with_totals_row_function(function);
        }
        if let Some(label) = self.totals_row_label {
            column = column.with_totals_row_label(label);
        }
        if let Some(formula) = self.calculated_column_formula {
            column = column.with_calculated_column_formula(Formula::normal(formula));
        }
        Ok(column)
    }
}

pub(crate) fn parse_table_part(
    part: &str,
    xml: &[u8],
    sheet_id: &SheetId,
    limits: &Limits,
) -> OoxmlResult<Table> {
    let invalid = |detail: String| OoxmlError::InvalidTable {
        part: part.to_owned(),
        detail,
    };
    let mut root_checked = false;
    let mut meta: Option<TableMeta> = None;
    let mut columns: Vec<TableColumn> = Vec::new();
    let mut current_column: Option<ColumnBuilder> = None;
    let mut column_depth: Option<u32> = None;
    let mut table: Option<Table> = None;

    read_xml_events(part, xml, limits, |event, depth, position| match event {
        Event::Start(element) | Event::Empty(element) => {
            let is_empty = matches!(event, Event::Empty(_));
            let local = element.local_name().into_inner();
            if depth == 1 {
                if root_checked {
                    return Err(invalid("multiple root elements".to_owned()));
                }
                root_checked = true;
                if local != "table" {
                    return Err(invalid(format!(
                        "expected <table> root element, found <{local}>"
                    )));
                }
                let parsed = parse_table_meta(part, element, position, &invalid)?;
                if is_empty {
                    let columns = std::mem::take(&mut columns);
                    table = Some(finalize_table(parsed, columns, sheet_id)?);
                } else {
                    meta = Some(parsed);
                }
                return Ok(());
            }
            if local == "tableColumn" {
                if current_column.is_some() {
                    return Err(invalid("nested <tableColumn> elements".to_owned()));
                }
                let builder = parse_column(part, element, position, &invalid)?;
                if is_empty {
                    columns.push(builder.finish()?);
                } else {
                    current_column = Some(builder);
                    column_depth = Some(depth);
                }
                return Ok(());
            }
            if local == "calculatedColumnFormula" {
                let Some(column) = current_column.as_mut() else {
                    return Err(invalid(
                        "<calculatedColumnFormula> outside of a <tableColumn>".to_owned(),
                    ));
                };
                if column.calculated_column_formula.is_some() {
                    return Err(invalid(
                        "duplicate <calculatedColumnFormula> in a table column".to_owned(),
                    ));
                }
                column.calculated_column_formula = Some(String::new());
                column.formula_depth = if is_empty { None } else { Some(depth) };
            }
            Ok(())
        }
        Event::End(element) => {
            let local = element.local_name().into_inner();
            if let Some(column) = current_column.as_mut()
                && local == "calculatedColumnFormula"
                && column.formula_depth == Some(depth)
            {
                column.formula_depth = None;
            }
            if local == "tableColumn" && column_depth == Some(depth) {
                if let Some(builder) = current_column.take() {
                    columns.push(builder.finish()?);
                }
                column_depth = None;
            }
            if local == "table" && depth == 1 {
                let Some(parsed) = meta.take() else {
                    return Err(invalid("missing table attributes".to_owned()));
                };
                let columns = std::mem::take(&mut columns);
                table = Some(finalize_table(parsed, columns, sheet_id)?);
            }
            Ok(())
        }
        Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
            if let Some(column) = current_column.as_mut()
                && column.formula_depth.is_some()
                && let Some(formula) = column.calculated_column_formula.as_mut()
            {
                append_xml_text(part, event, position, formula)?;
            }
            Ok(())
        }
        _ => Ok(()),
    })?;

    if !root_checked {
        return Err(invalid("missing <table> root element".to_owned()));
    }
    table.ok_or_else(|| invalid("table part has no complete <table> element".to_owned()))
}

fn parse_table_meta(
    part: &str,
    element: &BytesStart<'_>,
    position: u64,
    invalid: &impl Fn(String) -> OoxmlError,
) -> OoxmlResult<TableMeta> {
    let id_text = attribute_local_value(part, element, "id", position)?
        .ok_or_else(|| invalid("<table> is missing id".to_owned()))?;
    let id = id_text
        .trim()
        .parse::<u32>()
        .map_err(|_| invalid(format!("invalid table id {id_text:?}")))?;
    let display_name = attribute_local_value(part, element, "displayName", position)?;
    let name_attr = attribute_local_value(part, element, "name", position)?;
    let name = display_name
        .filter(|value| !value.trim().is_empty())
        .or(name_attr)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| invalid("<table> is missing name/displayName".to_owned()))?;
    let ref_text = attribute_local_value(part, element, "ref", position)?
        .ok_or_else(|| invalid("<table> is missing ref".to_owned()))?;
    let reference = RangeRef::parse_a1(ref_text.trim())
        .map_err(|error| invalid(format!("invalid table ref {ref_text:?}: {error}")))?;
    let header_row_count = match attribute_local_value(part, element, "headerRowCount", position)? {
        None => 1,
        Some(value) => value
            .trim()
            .parse::<u32>()
            .map_err(|_| invalid(format!("invalid headerRowCount {value:?}")))?,
    };
    let totals_row_count = match attribute_local_value(part, element, "totalsRowCount", position)? {
        None => 0,
        Some(value) => value
            .trim()
            .parse::<u32>()
            .map_err(|_| invalid(format!("invalid totalsRowCount {value:?}")))?,
    };
    Ok(TableMeta {
        id,
        name,
        reference,
        header_row_count,
        totals_row_count,
    })
}

fn parse_column(
    part: &str,
    element: &BytesStart<'_>,
    position: u64,
    invalid: &impl Fn(String) -> OoxmlError,
) -> OoxmlResult<ColumnBuilder> {
    let id_text = attribute_local_value(part, element, "id", position)?
        .ok_or_else(|| invalid("<tableColumn> is missing id".to_owned()))?;
    let id = id_text
        .trim()
        .parse::<u32>()
        .map_err(|_| invalid(format!("invalid tableColumn id {id_text:?}")))?;
    let name = attribute_local_value(part, element, "name", position)?
        .ok_or_else(|| invalid("<tableColumn> is missing name".to_owned()))?;
    let totals_row_function = attribute_local_value(part, element, "totalsRowFunction", position)?;
    let totals_row_label = attribute_local_value(part, element, "totalsRowLabel", position)?;
    Ok(ColumnBuilder {
        id,
        name,
        totals_row_function,
        totals_row_label,
        calculated_column_formula: None,
        formula_depth: None,
    })
}

fn finalize_table(
    meta: TableMeta,
    columns: Vec<TableColumn>,
    sheet_id: &SheetId,
) -> OoxmlResult<Table> {
    let table = Table::new(
        meta.id,
        meta.name,
        sheet_id.clone(),
        meta.reference,
        columns,
    )
    .map_err(|error| OoxmlError::Workbook { error })?;
    let table = table
        .with_header_row_count(meta.header_row_count)
        .with_totals_row_count(meta.totals_row_count);
    table
        .validate()
        .map_err(|error| OoxmlError::Workbook { error })?;
    Ok(table)
}
