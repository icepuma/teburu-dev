use super::*;

#[test]
fn host_reads_cells_metadata_used_bounds_and_recalculates_formulas() {
    let mut host = host();
    assert_eq!(host.workbook_name(), "RuntimeBook");
    assert_eq!(host.sheet_names(), vec!["Sheet1"]);
    assert_eq!(host.sheet_visibility("Sheet1").unwrap(), "visible");
    assert_eq!(host.active_sheet(), "Sheet1");
    assert_eq!(
        host.used_bounds("Sheet1").unwrap(),
        Some((addr("A1"), addr("B2")))
    );
    let a1 = host.cell("Sheet1", addr("A1")).unwrap().unwrap();
    assert_eq!(a1.value, CellValue::Number(10.0));
    let b1 = host.cell("Sheet1", addr("B1")).unwrap().unwrap();
    assert_eq!(b1.formula.as_deref(), Some("=A1*2"));
    // Before recalculation, evaluation is absent and cached value is empty.
    assert_eq!(b1.value, CellValue::Empty);
    let generation = host.recalculate().expect("recalc");
    assert_eq!(generation, 1);
    let b1 = host.cell("Sheet1", addr("B1")).unwrap().unwrap();
    assert_eq!(b1.value, CellValue::Number(20.0));
    assert_eq!(host.recalc_generation(), 1);
    assert_eq!(host.calculation_mode(), "automatic");
    assert!(matches!(
        host.sheet_visibility("Nope"),
        Err(HostError::UnknownSheet(_))
    ));
}

#[test]
fn host_writes_values_formulas_clears_and_auto_recalculates() {
    let mut host = host();
    host.set_range_values(
        "Sheet1",
        addr("C1"),
        &[
            vec![CellValue::Number(1.0), CellValue::Number(2.0)],
            vec![CellValue::Number(3.0), CellValue::Number(4.0)],
        ],
    )
    .expect("write values");
    assert_eq!(
        host.cell("Sheet1", addr("D2")).unwrap().unwrap().value,
        CellValue::Number(4.0)
    );
    host.set_range_formulas("Sheet1", addr("E1"), &[vec!["=SUM(C1:D2)".to_string()]])
        .expect("write formula");
    // Automatic calculation refreshed all formulas.
    assert_eq!(
        host.cell("Sheet1", addr("E1")).unwrap().unwrap().value,
        CellValue::Number(10.0)
    );
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(20.0)
    );
    host.set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(7.0)]])
        .expect("update A1");
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(14.0)
    );
    host.clear_range("Sheet1", range("C1:D2"), false)
        .expect("clear contents");
    assert!(host.cell("Sheet1", addr("C1")).unwrap().is_none());
    assert_eq!(
        host.cell("Sheet1", addr("E1")).unwrap().unwrap().value,
        CellValue::Number(0.0)
    );
    let error = host
        .clear_range("Sheet1", range("C1"), true)
        .expect_err("clear formats fail closed");
    assert!(matches!(error, HostError::Unrepresentable(_)));
    assert!(
        host.effect_log()
            .iter()
            .any(|effect| effect.kind == "cells.set")
    );
    assert!(
        host.effect_log()
            .iter()
            .any(|effect| effect.kind == "cells.formula")
    );
    // Document revisions advanced with committed edits.
    assert!(host.document().revision().get() > 0);
}

#[test]
fn host_manual_calculation_mode_defers_recalc_until_calculate() {
    let mut host = host();
    host.set_calculation_mode("manual").expect("manual mode");
    host.recalculate().expect("initial eval");
    host.set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(5.0)]])
        .expect("write");
    // B1 still in evaluation cache reflects old A1 until explicit recalc.
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(20.0)
    );
    host.recalculate().expect("manual recalc");
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(10.0)
    );
    assert!(host.set_calculation_mode("bogus").is_err());
}

#[test]
fn host_evaluate_and_worksheet_function_bridge_use_calc_engine() {
    let mut host = host();
    assert_eq!(
        host.evaluate("A1+5").expect("evaluate"),
        CellValue::Number(15.0)
    );
    assert_eq!(
        host.evaluate("=SUM(A1,2)").expect("evaluate formula"),
        CellValue::Number(12.0)
    );
    assert_eq!(
        host.worksheet_function("SUM", &[CellValue::Number(1.0), CellValue::Number(2.0)])
            .expect("worksheet function"),
        CellValue::Number(3.0)
    );
    assert_eq!(
        host.worksheet_function("UPPER", &[CellValue::Text("abc".to_string())])
            .expect("upper"),
        CellValue::Text("ABC".to_string())
    );
    assert_eq!(
        host.worksheet_function("SUM", &[CellValue::Error(ExcelError::Div0)])
            .expect("error propagation"),
        CellValue::Error(ExcelError::Div0)
    );
    assert!(host.evaluate("").is_err());
    assert!(host.worksheet_function("1bad name", &[]).is_err());
}

#[test]
fn host_names_tables_read_and_mutations_fail_closed() {
    let workbook_id = WorkbookId::derive(&[b"vba-runtime-host-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    );
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::Number(1.0));
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
        .add_defined_name(
            teburu_core::DefinedName::new(
                "Rate",
                teburu_core::DefinedNameScope::Workbook,
                "=Sheet1!$A$1",
            )
            .expect("name")
            .with_hidden(true),
        )
        .expect("add name");
    let table = teburu_core::Table::new(
        1,
        "Sales",
        sheet_id.clone(),
        range("A1:B2"),
        vec![
            teburu_core::TableColumn::new(1, "Item").unwrap(),
            teburu_core::TableColumn::new(2, "Amount").unwrap(),
        ],
    )
    .expect("table");
    workbook.add_table(table).expect("add table");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("doc");
    let mut host = RuntimeWorkbookHost::new(document);
    let names = host.names();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].name, "Rate");
    assert!(names[0].hidden);
    let tables = host.tables();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].name, "Sales");
    assert_eq!(tables[0].columns.len(), 2);
    assert_eq!(tables[0].sheet, "Sheet1");
    assert!(matches!(
        host.define_name("Other", "=Sheet1!$A$1"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.delete_name("Rate"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.add_table("Sheet1", "Other", range("A1:B2"), true),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_sheet_visibility("Sheet1", "hidden"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_number_format("Sheet1", range("A1"), "0.00"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_validation("Sheet1", range("A1"), &Default::default()),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_interior("Sheet1", range("A1"), &Default::default()),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_comment(
            "Sheet1",
            addr("A1"),
            &teburu_vba::CommentInfo {
                text: "x".to_string(),
                author: "a".to_string(),
                visible: false
            }
        ),
        Err(HostError::Unrepresentable(_))
    ));
}

#[test]
fn host_overlays_checkpoint_rollback_and_reload() {
    let document = sample_document();
    let workbook_id = document.workbook().sheets()[0].id().clone();
    let sheet_id = workbook_id.clone();
    let overlays = BTreeMap::from([(
        (sheet_id.clone(), addr("A1")),
        teburu_calc::Value::Number(100.0),
    )]);
    let mut host = RuntimeWorkbookHost::new(document).with_overlays(overlays);
    assert_eq!(
        host.cell("Sheet1", addr("A1")).unwrap().unwrap().value,
        CellValue::Number(100.0)
    );
    let checkpoint = host.checkpoint().expect("checkpoint");
    host.set_range_values("Sheet1", addr("C1"), &[vec![CellValue::Number(1.0)]])
        .expect("write C1");
    host.set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(5.0)]])
        .expect("write A1");
    // Editing A1 removes the input overlay for that cell.
    assert_eq!(
        host.cell("Sheet1", addr("A1")).unwrap().unwrap().value,
        CellValue::Number(5.0)
    );
    assert!(host.document().cell(&sheet_id, addr("C1")).is_some());
    host.rollback(checkpoint).expect("rollback");
    assert!(host.document().cell(&sheet_id, addr("C1")).is_none());
    assert_eq!(
        host.cell("Sheet1", addr("A1")).unwrap().unwrap().value,
        CellValue::Number(100.0)
    );
    assert!(host.rollback(9999).is_err());
    let snapshot = host.document_snapshot().expect("document snapshot");
    assert_eq!(
        snapshot
            .workbook()
            .sheet_by_name("Sheet1")
            .unwrap()
            .name()
            .as_str(),
        "Sheet1"
    );
    let mut fresh = sample_document();
    fresh
        .apply_edit(teburu_core::DocumentEdit::set_value(
            sheet_id.clone(),
            addr("D1"),
            CellValue::Number(8.0),
        ))
        .expect("edit fresh");
    host.reload_document(fresh).expect("reload");
    assert_eq!(
        host.cell("Sheet1", addr("D1")).unwrap().unwrap().value,
        CellValue::Number(8.0)
    );
    assert!(host.effect_log().is_empty());
    let _ = workbook_id;
}

#[test]
fn host_cell_array_writes_are_atomic_on_errors_and_bounds() {
    let mut host = host();
    let big = vec![vec![CellValue::Number(1.0); 800]; 800];
    let error = host
        .set_range_values("Sheet1", addr("A1"), &big)
        .expect_err("range too large");
    assert!(matches!(error, HostError::RangeTooLarge { .. }));
    let error = host
        .set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(1.0)]])
        .and_then(|_| host.set_range_values("Nope", addr("A1"), &[vec![CellValue::Empty]]))
        .expect_err("unknown sheet");
    assert!(matches!(error, HostError::UnknownSheet(_)));
    // Invalid coordinate overflow fails without mutation.
    let error = host
        .set_range_values(
            "Sheet1",
            addr("XFD1"),
            &[vec![CellValue::Number(1.0), CellValue::Number(2.0)]],
        )
        .expect_err("out of bounds");
    assert!(matches!(error, HostError::InvalidReference(_)));
    assert!(host.cell("Sheet1", addr("A1")).unwrap().is_some());
}

#[test]
fn host_clone_is_independent_for_transactional_snapshots() {
    let host = host();
    let mut cloned = host.clone();
    cloned
        .set_range_values("Sheet1", addr("C1"), &[vec![CellValue::Number(5.0)]])
        .expect("clone write");
    assert!(cloned.cell("Sheet1", addr("C1")).unwrap().is_some());
    assert!(host.cell("Sheet1", addr("C1")).unwrap().is_none());
    let boxed = host.clone_box();
    assert!(boxed.cell("Sheet1", addr("C1")).unwrap().is_none());
    // Trait-level reload default for non-document hosts fails closed.
    let memory = teburu_vba::MemoryWorkbook::new("M");
    assert!(memory.document_snapshot().is_none());
    let mut core_host = teburu_vba::CoreWorkbookHost::new(sample_document().workbook().clone());
    assert!(core_host.document_snapshot().is_none());
    assert!(core_host.reload_document(sample_document()).is_err());
    let _ = host;
}

/// Writes a formula, a number, or clears the cell for an empty text.
fn write_cell(host: &mut RuntimeWorkbookHost, cell: &str, text: &str) {
    if text.is_empty() {
        host.clear_range("Sheet1", range(cell), false)
    } else if text.starts_with('=') {
        host.set_range_formulas("Sheet1", addr(cell), &[vec![text.to_string()]])
    } else {
        let value = CellValue::Number(text.parse().expect("number"));
        host.set_range_values("Sheet1", addr(cell), &[vec![value]])
    }
    .expect("write");
}

#[test]
fn manual_calculation_shows_written_values_and_automatic_mode_catches_up() {
    let mut host = host();
    let value = |host: &RuntimeWorkbookHost, cell: &str| {
        host.cell("Sheet1", addr(cell))
            .unwrap()
            .map_or(CellValue::Empty, |cell| cell.value)
    };
    host.recalculate().expect("initial results");
    host.set_calculation_mode("manual").expect("manual mode");
    // B1 held a formula with a result.
    write_cell(&mut host, "B1", "3");
    assert_eq!(value(&host, "B1"), CellValue::Number(3.0));
    write_cell(&mut host, "B1", "");
    assert_eq!(value(&host, "B1"), CellValue::Empty);
    write_cell(&mut host, "C1", "=A1+1");
    assert_eq!(value(&host, "C1"), CellValue::Number(11.0));
    // A new formula has a result at once. Existing formulas keep theirs.
    write_cell(&mut host, "A1", "20");
    assert_eq!(value(&host, "C1"), CellValue::Number(11.0));
    write_cell(&mut host, "E1", "=A1+C1+B1");
    assert_eq!(value(&host, "E1"), CellValue::Number(31.0));
    write_cell(&mut host, "E1", "=ROW()+SUM(C1:C2)");
    assert_eq!(value(&host, "E1"), CellValue::Number(12.0));
    write_cell(&mut host, "A1", "10");
    let generation = host.recalc_generation();
    host.set_calculation_mode("automatic").expect("automatic");
    assert_eq!(value(&host, "C1"), CellValue::Number(11.0));
    assert_eq!(host.recalc_generation(), generation + 1);
    // Nothing changed since the last calculation.
    host.set_calculation_mode("automatic").expect("automatic");
    assert_eq!(host.recalc_generation(), generation + 1);
}

#[test]
fn entered_formulas_read_runtime_results_and_long_chains() {
    let mut host = host();
    let sheet = host.document().workbook().sheets()[0].id().clone();
    // The runtime calculated B1 and a spilled value in D5.
    host.replace_cached_values(
        [("B1", 7.0), ("D5", 4.0)]
            .map(|(cell, value)| ((sheet.clone(), addr(cell)), CellValue::Number(value)))
            .into(),
    );
    host.set_calculation_mode("manual").expect("manual mode");
    write_cell(&mut host, "C1", "=B1+SUM(D4:D6)");
    let read =
        |host: &RuntimeWorkbookHost, cell| host.cell("Sheet1", addr(cell)).unwrap().unwrap().value;
    assert_eq!(read(&host, "C1"), CellValue::Number(11.0));
    assert_eq!(read(&host, "B1"), CellValue::Number(7.0));
    // Each formula reads the next row, which has no result yet.
    let chain: Vec<Vec<String>> = (1..=3000)
        .map(|row| {
            vec![if row == 3000 {
                "=1".to_string()
            } else {
                format!("=F{}+1", row + 1)
            }]
        })
        .collect();
    host.set_range_formulas("Sheet1", addr("F1"), &chain)
        .expect("chain");
    assert_eq!(read(&host, "F1"), CellValue::Number(3000.0));
}

#[test]
fn leaving_manual_mode_recalculates_a_file_without_edits() {
    let mut host = host();
    host.set_calculation_mode("manual").expect("manual mode");
    host.set_calculation_mode("automatic").expect("automatic");
    let b1 = host.cell("Sheet1", addr("B1")).unwrap().unwrap();
    assert_eq!(b1.value, CellValue::Number(20.0));
}

#[test]
fn incremental_results_match_a_new_host_after_every_write() {
    let mut host = host();
    // G1 spills, changes its size and is blocked by G2. Random numbers together
    // with a spill need a full calculation.
    for (cell, text) in [
        ("A1", "4"),
        ("C1", "=SUM(A1:B1)"),
        ("B1", "9"),
        ("A1", "5"),
        ("E1", "=RAND()+A1"),
        ("A1", "6"),
        ("E1", ""),
        ("A1", "7"),
        ("A1", ""),
        ("A1", "2"),
        ("G1", "=SEQUENCE(A1)"),
        ("A1", "4"),
        ("A1", "3"),
        ("G2", "50"),
        ("A1", "2"),
        ("G2", ""),
        ("A1", "4"),
        ("E1", "=RAND()+A1"),
        ("A1", "3"),
    ] {
        write_cell(&mut host, cell, text);
        let mut fresh = RuntimeWorkbookHost::new(host.document().clone());
        fresh.recalculate().expect("recalc");
        let copy = host.clone();
        for cell in ["A1", "A2", "B1", "C1", "E1", "G1", "G2", "G3", "G4"] {
            assert_eq!(
                host.cell("Sheet1", addr(cell)).unwrap(),
                copy.cell("Sheet1", addr(cell)).unwrap(),
                "copy of {cell}"
            );
            assert_eq!(
                host.cell("Sheet1", addr(cell)).unwrap(),
                fresh.cell("Sheet1", addr(cell)).unwrap(),
                "{cell} after {text:?}"
            );
        }
    }
}
