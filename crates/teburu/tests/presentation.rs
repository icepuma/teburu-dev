//! Native workbook presentation transactions, using synthetic data only.
use teburu::presentation;
use teburu_core::{CellAddr, CellValue, Limits, RangeRef, WorkbookDocument};
use teburu_ooxml::{fixtures::minimal_xlsx_fixture, read_document_owned, styles::read_cell_styles};
use teburu_vba::{
    DocumentWorkbookHost, WorkbookHost,
    object_model::{
        AutoFilterCriterion, AutoFilterInfo, BorderFormat, ChartInfo, CommentInfo, FontFormat,
        InteriorFormat, ProtectionFlag, ShapeInfo, SheetProtection, SortKeySpec, ValidationRule,
        WorkbookProtection,
    },
};

fn doc(bytes: Vec<u8>) -> WorkbookDocument {
    read_document_owned(bytes, &Limits::default()).unwrap().1
}
fn new() -> WorkbookDocument {
    doc(minimal_xlsx_fixture().unwrap())
}
fn addr(a: &str) -> CellAddr {
    CellAddr::parse_a1(a).unwrap()
}
fn range(a: &str) -> RangeRef {
    RangeRef::parse_a1(a).unwrap()
}
fn xml<'a>(d: &'a WorkbookDocument, key: &str) -> &'a str {
    std::str::from_utf8(
        d.package()
            .part_by_name(key)
            .unwrap_or_else(|| panic!("no {key}"))
            .payload(),
    )
    .unwrap()
}
const S: &str = "Sheet1";
const WS: &str = "xl/worksheets/sheet1.xml";

#[test]
fn formats_save_reload_and_append_without_changing_original_cells() {
    let original = new();
    let mut h = DocumentWorkbookHost::new(original)
        .stage_presentation()
        .unwrap();
    h.set_range_values(S, addr("A1"), &[vec![CellValue::Number(12.5)]])
        .unwrap();
    h.set_interior(
        S,
        range("A1:B1"),
        &InteriorFormat {
            color: Some(0xff),
            ..Default::default()
        },
    )
    .unwrap();
    h.set_font(
        S,
        range("A1"),
        &FontFormat {
            bold: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    h.set_border(
        S,
        range("A1"),
        7,
        &BorderFormat {
            line_style: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    h.set_number_format(S, range("A1"), "0.00").unwrap();
    h.set_protection_flag(S, range("A1"), ProtectionFlag::Locked, false)
        .unwrap();
    let saved = doc(presentation::emit(&h).unwrap());
    let styles = read_cell_styles(saved.package(), saved.limits()).unwrap();
    let first = saved.workbook().sheets()[0].cell(addr("A1")).unwrap();
    let xf = &styles.formats[first.style_index().unwrap() as usize];
    assert_eq!(
        styles.fills[xf.fill as usize].as_ref().unwrap().rgb,
        Some(0xff0000)
    );
    assert!(styles.fonts[xf.font as usize].bold);
    assert_eq!(
        styles.borders[xf.border as usize][3].style.as_deref(),
        Some("thin")
    );
    assert_eq!(styles.numbers[&xf.number], "0.00");
    assert_eq!(first.value(), Some(&CellValue::Number(12.5)));
    assert!(xml(&saved, WS).contains("r=\"B1\""));
    let mut second = DocumentWorkbookHost::new(saved)
        .stage_presentation()
        .unwrap();
    second.set_number_format(S, range("A1"), "0%").unwrap();
    let again = doc(presentation::emit(&second).unwrap());
    let styles = read_cell_styles(again.package(), again.limits()).unwrap();
    assert_eq!(styles.numbers.len(), 2);
    let metadata = teburu_ooxml::presentation::display_properties(&again).unwrap();
    assert_eq!(
        metadata.lookup(&again, "CELL.PROTECT.Sheet1!A1").as_deref(),
        Some("0")
    );
    let changed = again.workbook().sheets()[0]
        .cell(addr("A1"))
        .unwrap()
        .style_index()
        .unwrap();
    assert_eq!(styles.formats[changed as usize].font, xf.font);
    assert_eq!(styles.formats[changed as usize].fill, xf.fill);
    assert!(styles.fonts[xf.font as usize].bold);
}

#[test]
fn native_notes_properties_protection_drawing_and_chart_relationships() {
    let mut h = DocumentWorkbookHost::new(new())
        .stage_presentation()
        .unwrap();
    h.set_document_property("Title", "A & B").unwrap();
    h.set_document_property("Company", "Example").unwrap();
    h.set_comment(
        S,
        addr("A1"),
        &CommentInfo {
            author: "A".into(),
            text: "See <B>".into(),
            visible: true,
        },
    )
    .unwrap();
    let mut shape = ShapeInfo::new("Box", 1);
    shape.text = "A & B".into();
    h.add_shape(S, &shape).unwrap();
    let mut chart = ChartInfo::new("Revenue");
    chart.chart_type = 51;
    chart.has_title = true;
    chart.title = "Totals".into();
    chart.source = Some((S.into(), range("A1:A3")));
    h.add_chart(S, &chart).unwrap();
    h.set_sheet_protection(
        S,
        &SheetProtection {
            protected: true,
            contents: true,
            ..Default::default()
        },
    )
    .unwrap();
    h.set_workbook_protection(&WorkbookProtection {
        structure: true,
        ..Default::default()
    })
    .unwrap();
    let result = doc(presentation::emit(&h).unwrap());
    assert!(xml(&result, "docProps/core.xml").contains("A &amp; B"));
    assert!(xml(&result, "docProps/app.xml").contains("Example"));
    assert!(xml(&result, "xl/comments1.xml").contains("See &lt;B&gt;"));
    assert!(xml(&result, "xl/drawings/vmlDrawing1.vml").contains("x:Visible"));
    assert!(xml(&result, "xl/drawings/drawing1.xml").contains("A &amp; B"));
    assert!(xml(&result, "xl/charts/chart1_1.xml").contains("Totals"));
    assert!(xml(&result, WS).contains("<sheetProtection"));
    assert!(xml(&result, "xl/workbook.xml").contains("lockStructure=\"1\""));
}

#[test]
fn native_rules_sorted_values_table_and_frozen_view() {
    let mut h = DocumentWorkbookHost::new(new())
        .stage_presentation()
        .unwrap();
    h.set_range_values(
        S,
        addr("A1"),
        &[
            vec![CellValue::Text("Amount".into())],
            vec![CellValue::Number(9.)],
            vec![CellValue::Number(3.)],
        ],
    )
    .unwrap();
    let a = range("A1:A3");
    h.sort_range(
        S,
        a,
        &[SortKeySpec {
            column_offset: 0,
            ascending: true,
            match_case: false,
        }],
        true,
    )
    .unwrap();
    h.set_auto_filter(
        S,
        Some(&AutoFilterInfo {
            range: a,
            criteria: vec![AutoFilterCriterion {
                field: 1,
                criteria1: Some(">4".into()),
                operator: None,
                criteria2: None,
                visible_dropdown: true,
            }],
        }),
    )
    .unwrap();
    h.set_validation(
        S,
        range("B2:B4"),
        &ValidationRule {
            rule_type: 3,
            formula1: "red,blue".into(),
            ..Default::default()
        },
    )
    .unwrap();
    h.set_range_values(S, addr("D1"), &[vec![CellValue::Text("Field".into())]])
        .unwrap();
    h.add_table(S, "DataItems", range("D1:D3"), true).unwrap();
    let mut view = h.windows().unwrap().remove(0);
    view.freeze_panes = true;
    view.split_row = 1;
    h.set_window(0, &view).unwrap();
    let result = doc(presentation::emit(&h).unwrap());
    assert_eq!(
        result.workbook().sheets()[0]
            .cell(addr("A2"))
            .unwrap()
            .value(),
        Some(&CellValue::Number(3.))
    );
    assert!(xml(&result, WS).contains("greaterThan"));
    assert!(xml(&result, WS).contains("red,blue"));
    assert!(xml(&result, WS).contains("state=\"frozen\""));
    assert_eq!(result.workbook().tables()[0].name(), "DataItems");
}

#[test]
fn cell_uses_native_styles_and_formatnumber_returns_a_display_plan() {
    use teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind, fixtures::WorkbookFixtureBuilder};
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.override_part(WS, r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetFormatPr defaultColWidth="9" defaultRowHeight="15"/><cols><col min="1" max="1" width="17.75" customWidth="1"/></cols><sheetData/></worksheet>"#);
    let mut h = DocumentWorkbookHost::new(doc(builder.build().unwrap()))
        .stage_presentation()
        .unwrap();
    h.set_range_values(S, addr("A1"), &[vec![CellValue::Number(1.)]])
        .unwrap();
    h.set_number_format(S, range("A1"), "0.00").unwrap();
    h.set_protection_flag(S, range("A1"), ProtectionFlag::Locked, false)
        .unwrap();
    h.set_range_formulas(
        S,
        addr("B1"),
        &[vec![
            "=CELL(\"format\",A1)".into(),
            "=CELL(\"protect\",A1)".into(),
            "=FORMATNUMBER(42,\"0%\")".into(),
        ]],
    )
    .unwrap();
    let saved = doc(presentation::emit(&h).unwrap());
    let metadata = teburu_ooxml::presentation::display_properties(&saved).unwrap();
    assert_eq!(
        metadata.lookup(&saved, "CELL.WIDTH.Sheet1!A1").as_deref(),
        Some("18")
    );
    assert_eq!(
        metadata.lookup(&saved, "CELL.WIDTH.Sheet1!B1").as_deref(),
        Some("9")
    );
    let (result, plan) = presentation::evaluate(&saved).unwrap();
    let id = saved.workbook().sheets()[0].id();
    assert_eq!(
        result.cell_value(id, addr("B1")),
        Some(&teburu_calc::Value::Text("F2".into()))
    );
    assert_eq!(
        result.cell_value(id, addr("C1")),
        Some(&teburu_calc::Value::Number(0.))
    );
    assert_eq!(
        result.cell_value(id, addr("D1")),
        Some(&teburu_calc::Value::Number(42.))
    );
    let persisted = doc(plan.emit(&saved, saved.limits()).unwrap());
    let styles = read_cell_styles(persisted.package(), persisted.limits()).unwrap();
    let style = persisted.workbook().sheets()[0]
        .cell(addr("D1"))
        .unwrap()
        .style_index()
        .unwrap();
    assert_eq!(styles.numbers[&styles.formats[style as usize].number], "0%");
}

#[test]
fn staged_core_styles_and_conditional_formats_share_the_style_catalog() {
    let original = new();
    let mut h = teburu_vba::CoreWorkbookHost::new(original.workbook().clone()).stage_presentation();
    h.set_interior(
        S,
        range("A2"),
        &InteriorFormat {
            color: Some(0xff00),
            ..Default::default()
        },
    )
    .unwrap();
    let condition = teburu_vba::object_model::ConditionalFormatRule {
        color_scale_points: None,
        rule_type: 2,
        operator: None,
        formula1: Some("=A2<3".into()),
        formula2: None,
        enabled: true,
        stop_if_true: true,
        priority: 1,
        interior: Some(InteriorFormat {
            color: Some(0xff),
            ..Default::default()
        }),
        font: Some(FontFormat {
            bold: Some(true),
            ..Default::default()
        }),
        number_format: Some("0.00".into()),
    };
    h.set_format_conditions(
        S,
        range("A2"),
        &[
            condition.clone(),
            teburu_vba::object_model::ConditionalFormatRule {
                rule_type: 3,
                color_scale_points: Some(3),
                priority: 2,
                formula1: None,
                interior: None,
                font: None,
                number_format: None,
                ..condition
            },
        ],
    )
    .unwrap();
    let plan = presentation::plan(&h).unwrap();
    let saved = doc(plan.emit(&original, original.limits()).unwrap());
    let styles = xml(&saved, "xl/styles.xml");
    assert!(styles.contains("<dxfs count=\"1\"><dxf><font><b/>"));
    assert!(styles.contains("<bgColor rgb=\"FFFF0000\""));
    assert!(styles.contains("<fgColor rgb=\"FF00FF00\""));
    let rules = xml(&saved, WS);
    assert!(rules.contains("dxfId=\"0\""));
    assert!(rules.contains("<formula>A2&lt;3</formula>"));
    assert!(rules.contains("<colorScale>"));
    assert!(plan.emit(&saved, saved.limits()).is_err());
}

#[test]
fn export_rejects_last_hidden_sheet_and_password_tokens() {
    let mut h = DocumentWorkbookHost::new(new())
        .stage_presentation()
        .unwrap();
    h.set_sheet_visibility(S, "very_hidden").unwrap();
    assert!(presentation::emit(&h).is_err());
    h.set_sheet_visibility(S, "visible").unwrap();
    assert!(presentation::emit(&h).is_ok());
    h.set_sheet_protection(
        S,
        &SheetProtection {
            protected: true,
            password: Some("token".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(presentation::emit(&h).is_err());
}

#[test]
fn visibility_round_trip_keeps_the_other_sheet_visible() {
    use teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind, fixtures::WorkbookFixtureBuilder};
    let mut b = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    b.add_worksheet("Private & internal");
    let mut original = doc(b.build().unwrap());
    for state in ["very_hidden", "hidden", "visible"] {
        let mut h = DocumentWorkbookHost::new(original)
            .stage_presentation()
            .unwrap();
        h.set_sheet_visibility("Private & internal", state).unwrap();
        original = doc(presentation::emit(&h).unwrap());
        assert_eq!(original.workbook().sheets()[1].visibility().as_str(), state);
        assert_eq!(
            original.workbook().sheets()[0].visibility().as_str(),
            "visible"
        );
    }
}
