use super::{
    BTreeMap, CellAddr, CellContentFixture, CellFixture, CellValue, FormulaFixtureKind, OoxmlError,
    OoxmlResult, SheetFeatureRelIds, SheetFixtureBuilder, SheetKind, format_xml_number,
    needs_space_preserve, render_rich_runs_xml, xml_escape_attr, xml_escape_text,
};

fn render_sheet_xml(
    sheet: &SheetFixtureBuilder,
    ns: &str,
    rel_ns: &str,
    ids: &SheetFeatureRelIds,
    shared_strings_len: usize,
) -> OoxmlResult<String> {
    let root_name = match sheet.kind {
        SheetKind::Worksheet => "worksheet",
        SheetKind::ChartSheet => "chartsheet",
        SheetKind::DialogSheet => "dialogsheet",
        SheetKind::MacroSheet => "macrosheet",
    };
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><{root_name} xmlns="{ns}" xmlns:r="{rel_ns}">"#
    );
    if sheet.kind == SheetKind::Worksheet || sheet.kind == SheetKind::MacroSheet {
        let renderable_cells: Vec<(&CellAddr, &CellFixture)> = sheet
            .cells
            .iter()
            .filter(|(_, cell)| cell.is_renderable())
            .collect();
        if let Some((first_addr, _)) = renderable_cells.first()
            && let Some((last_addr, _)) = renderable_cells.last()
        {
            let min_row = renderable_cells
                .iter()
                .map(|(addr, _)| addr.row())
                .min()
                .unwrap_or(1);
            let max_row = renderable_cells
                .iter()
                .map(|(addr, _)| addr.row())
                .max()
                .unwrap_or(1);
            let min_col = renderable_cells
                .iter()
                .map(|(addr, _)| addr.col())
                .min()
                .unwrap_or(1);
            let max_col = renderable_cells
                .iter()
                .map(|(addr, _)| addr.col())
                .max()
                .unwrap_or(1);
            let _ = (first_addr, last_addr);
            let top_left = CellAddr::new(min_row, min_col).unwrap_or(**first_addr);
            let bottom_right = CellAddr::new(max_row, max_col).unwrap_or(**last_addr);
            let reference = if top_left == bottom_right {
                top_left.to_string()
            } else {
                format!("{top_left}:{bottom_right}")
            };
            out.push_str(&format!(
                r#"<dimension ref="{}"/>"#,
                xml_escape_attr(&reference)
            ));
        }
        out.push_str(r#"<sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/>"#);
        out.push_str("<sheetData>");
        let mut rows: BTreeMap<u32, Vec<(&CellAddr, &CellFixture)>> = BTreeMap::new();
        for (addr, cell) in &renderable_cells {
            rows.entry(addr.row()).or_default().push((addr, cell));
        }
        for (row_number, mut cells) in rows {
            cells.sort_by_key(|(addr, _)| addr.col());
            out.push_str(&format!(r#"<row r="{row_number}">"#));
            for (addr, cell) in cells {
                out.push_str(&render_cell(addr, cell, shared_strings_len)?);
            }
            out.push_str("</row>");
        }
        out.push_str("</sheetData>");
        if let Some(auto_filter) = &sheet.auto_filter {
            out.push_str(&format!(
                r#"<autoFilter ref="{}"/>"#,
                xml_escape_attr(auto_filter)
            ));
        }
        if !sheet.merged_cells.is_empty() {
            out.push_str(&format!(
                r#"<mergeCells count="{}">"#,
                sheet.merged_cells.len()
            ));
            for range in &sheet.merged_cells {
                out.push_str(&format!(r#"<mergeCell ref="{}"/>"#, xml_escape_attr(range)));
            }
            out.push_str("</mergeCells>");
        }
        for formatting in &sheet.conditional_formattings {
            out.push_str(&format!(
                r#"<conditionalFormatting sqref="{}"><cfRule type="{}""#,
                xml_escape_attr(&formatting.sqref),
                xml_escape_attr(&formatting.rule_type)
            ));
            if let Some(dxf_id) = formatting.dxf_id {
                out.push_str(&format!(r#" dxfId="{dxf_id}""#));
            }
            out.push_str(&format!(r#" priority="{}""#, formatting.priority));
            if let Some(operator) = &formatting.operator {
                out.push_str(&format!(r#" operator="{}""#, xml_escape_attr(operator)));
            }
            if formatting.formula.is_empty() {
                out.push_str("/>");
            } else {
                out.push_str(&format!(
                    "><formula>{}</formula></cfRule>",
                    xml_escape_text(&formatting.formula)
                ));
            }
            out.push_str("</conditionalFormatting>");
        }
        if !sheet.data_validations.is_empty() {
            out.push_str(&format!(
                r#"<dataValidations count="{}">"#,
                sheet.data_validations.len()
            ));
            for validation in &sheet.data_validations {
                out.push_str(&format!(
                    r#"<dataValidation type="{}""#,
                    xml_escape_attr(&validation.validation_type)
                ));
                if let Some(operator) = &validation.operator {
                    out.push_str(&format!(r#" operator="{}""#, xml_escape_attr(operator)));
                }
                if validation.allow_blank {
                    out.push_str(r#" allowBlank="1""#);
                }
                out.push_str(&format!(
                    r#" sqref="{}"><formula1>{}</formula1></dataValidation>"#,
                    xml_escape_attr(&validation.sqref),
                    xml_escape_text(&validation.formula1)
                ));
            }
            out.push_str("</dataValidations>");
        }
        if !sheet.hyperlinks.is_empty() {
            out.push_str("<hyperlinks>");
            for (index, hyperlink) in sheet.hyperlinks.iter().enumerate() {
                let rel_id = ids.hyperlink_rel_ids.get(index).map_or("", String::as_str);
                out.push_str(&format!(
                    r#"<hyperlink ref="{}" r:id="{}"/>"#,
                    xml_escape_attr(&hyperlink.addr),
                    xml_escape_attr(rel_id)
                ));
            }
            out.push_str("</hyperlinks>");
        }
        if let Some(rel_id) = &ids.drawing_rel_id {
            out.push_str(&format!(r#"<drawing r:id="{}"/>"#, xml_escape_attr(rel_id)));
        }
        if let Some(rel_id) = &ids.legacy_drawing_rel_id {
            out.push_str(&format!(
                r#"<legacyDrawing r:id="{}"/>"#,
                xml_escape_attr(rel_id)
            ));
        }
        if !ids.table_rel_ids.is_empty() {
            out.push_str(&format!(
                r#"<tableParts count="{}">"#,
                ids.table_rel_ids.len()
            ));
            for rel_id in &ids.table_rel_ids {
                out.push_str(&format!(
                    r#"<tablePart r:id="{}"/>"#,
                    xml_escape_attr(rel_id)
                ));
            }
            out.push_str("</tableParts>");
        }
        if let Some(ext_lst) = &sheet.ext_lst {
            out.push_str("<extLst>");
            out.push_str(ext_lst);
            out.push_str("</extLst>");
        }
    }
    let _ = (
        ids.comments_rel_id.as_ref(),
        &ids.pivot_rel_ids,
        &ids.query_table_rel_ids,
    );
    out.push_str(&format!("</{root_name}>"));
    Ok(out)
}

pub(super) fn render_sheet(
    sheet: &SheetFixtureBuilder,
    ns: &str,
    rel_ns: &str,
    ids: &SheetFeatureRelIds,
    shared_strings_len: usize,
) -> OoxmlResult<String> {
    render_sheet_xml(sheet, ns, rel_ns, ids, shared_strings_len)
}

fn render_cell(
    addr: &CellAddr,
    cell: &CellFixture,
    shared_strings_len: usize,
) -> OoxmlResult<String> {
    let mut attrs = format!(r#" r="{addr}""#);
    if let Some(style) = cell.style_index {
        attrs.push_str(&format!(r#" s="{style}""#));
    }
    if let Some(cm) = cell.metadata_cm {
        attrs.push_str(&format!(r#" cm="{cm}""#));
    }
    if let Some(vm) = cell.metadata_vm {
        attrs.push_str(&format!(r#" vm="{vm}""#));
    }
    match &cell.content {
        CellContentFixture::Value(CellValue::Empty) => Ok(format!("<c{attrs}/>")),
        CellContentFixture::Value(CellValue::Number(number)) => Ok(format!(
            "<c{attrs}><v>{}</v></c>",
            format_xml_number(*number)?
        )),
        CellContentFixture::Value(CellValue::Text(text)) => {
            let preserve = if needs_space_preserve(text) {
                r#" xml:space="preserve""#
            } else {
                ""
            };
            Ok(format!(
                r#"<c{attrs} t="inlineStr"><is><t{preserve}>{}</t></is></c>"#,
                xml_escape_text(text)
            ))
        }
        CellContentFixture::Value(CellValue::Bool(value)) => Ok(format!(
            r#"<c{attrs} t="b"><v>{}</v></c>"#,
            if *value { "1" } else { "0" }
        )),
        CellContentFixture::Value(CellValue::Error(error)) => Ok(format!(
            r#"<c{attrs} t="e"><v>{}</v></c>"#,
            xml_escape_text(error.as_str())
        )),
        CellContentFixture::SharedString(index) => {
            if *index >= shared_strings_len {
                return Err(OoxmlError::InvalidSharedStrings {
                    part: "xl/sharedStrings.xml".to_owned(),
                    detail: format!(
                        "cell {addr} references shared string index {index}, but table has {shared_strings_len} entries"
                    ),
                });
            }
            Ok(format!(r#"<c{attrs} t="s"><v>{index}</v></c>"#))
        }
        CellContentFixture::InlineRich(runs) => Ok(format!(
            r#"<c{attrs} t="inlineStr"><is>{}</is></c>"#,
            render_rich_runs_xml(runs)
        )),
        CellContentFixture::Formula(formula) => {
            let cached_type = match &formula.cached {
                Some(CellValue::Text(_)) => Some("str"),
                Some(CellValue::Bool(_)) => Some("b"),
                Some(CellValue::Error(_)) => Some("e"),
                _ => None,
            };
            if let Some(cell_type) = cached_type {
                attrs.push_str(&format!(r#" t="{cell_type}""#));
            }
            let mut inner = String::new();
            match &formula.kind {
                FormulaFixtureKind::Normal => {
                    inner.push_str(&format!("<f>{}</f>", xml_escape_text(&formula.raw_text)));
                }
                FormulaFixtureKind::Shared { index, ref_range } => {
                    inner.push_str(r#"<f t="shared""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    inner.push_str(&format!(r#" si="{index}""#));
                    if formula.raw_text.is_empty() {
                        inner.push_str("/>");
                    } else {
                        inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                    }
                }
                FormulaFixtureKind::Array { ref_range } => {
                    inner.push_str(r#"<f t="array""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                }
                FormulaFixtureKind::DataTable {
                    ref_range,
                    two_dimensional,
                    row_input,
                } => {
                    inner.push_str(r#"<f t="dataTable""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    if *two_dimensional {
                        inner.push_str(r#" dt2D="1""#);
                    }
                    if *row_input {
                        inner.push_str(r#" dtr="1""#);
                    }
                    if formula.raw_text.is_empty() {
                        inner.push_str("/>");
                    } else {
                        inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                    }
                }
                FormulaFixtureKind::Dynamic { ref_range } => {
                    inner.push_str(r#"<f t="dynamic""#);
                    if let Some(ref_range) = ref_range {
                        inner.push_str(&format!(r#" ref="{}""#, xml_escape_attr(ref_range)));
                    }
                    inner.push_str(&format!(">{}</f>", xml_escape_text(&formula.raw_text)));
                }
            }
            if let Some(cached) = &formula.cached {
                match cached {
                    CellValue::Empty => {}
                    CellValue::Number(number) => {
                        inner.push_str(&format!("<v>{}</v>", format_xml_number(*number)?));
                    }
                    CellValue::Text(text) => {
                        inner.push_str(&format!("<v>{}</v>", xml_escape_text(text)));
                    }
                    CellValue::Bool(value) => {
                        inner.push_str(&format!("<v>{}</v>", if *value { "1" } else { "0" }));
                    }
                    CellValue::Error(error) => {
                        inner.push_str(&format!("<v>{}</v>", xml_escape_text(error.as_str())));
                    }
                }
            }
            Ok(format!("<c{attrs}>{inner}</c>"))
        }
    }
}
