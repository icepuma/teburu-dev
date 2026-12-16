use super::*;

#[test]
fn workbook_batch_binds_normal_shared_array_dynamic_and_data_table_formulas() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    for (a1, value) in [("A1", 1.0), ("A2", 2.0), ("A3", 3.0)] {
        fixture.set_value("Sheet1", a1, CellValue::number(value).expect("finite"));
    }
    let shared_range = RangeRef::parse_a1("B1:B3").expect("range");
    let master = CellAddr::parse_a1("B1").expect("B1");
    fixture.set_formula(
        "Sheet1",
        "B1",
        "=A1*$C$1",
        FormulaKind::shared(1, Some(master), Some(shared_range)),
    );
    fixture.set_formula(
        "Sheet1",
        "B2",
        "",
        FormulaKind::shared(1, Some(master), Some(shared_range)),
    );
    fixture.set_formula(
        "Sheet1",
        "B3",
        "",
        FormulaKind::shared(1, Some(master), Some(shared_range)),
    );
    fixture.set_formula("Sheet1", "C1", "=SUM(A1:A3)", FormulaKind::Normal);
    let array_range = RangeRef::parse_a1("D1:D3").expect("range");
    fixture.set_formula(
        "Sheet1",
        "D1",
        "=A1:A3",
        FormulaKind::array(Some(array_range)),
    );
    let spill_range = RangeRef::parse_a1("E1:E3").expect("range");
    fixture.set_formula(
        "Sheet1",
        "E1",
        "=UNIQUE(A1:A3)",
        FormulaKind::dynamic_array(Some(spill_range)),
    );
    fixture.set_formula(
        "Sheet1",
        "F1",
        "",
        FormulaKind::data_table(
            Some(RangeRef::parse_a1("F1:F2").expect("range")),
            false,
            false,
        ),
    );
    fixture.set_formula("Sheet1", "G2", "", FormulaKind::shared(99, None, None));
    fixture.set_formula("Sheet2", "A1", "=Sheet1!A1", FormulaKind::Normal);

    let bound = bind_workbook(&fixture.workbook, &BindOptions::default());
    assert_eq!(bound.len(), 9);
    assert!(bound.has_opaque());
    let addresses: Vec<String> = bound
        .formulas
        .iter()
        .map(|entry| format!("{}!{}", entry.sheet_name, entry.address.to_a1()))
        .collect();
    assert_eq!(
        addresses,
        vec![
            "Sheet1!B1",
            "Sheet1!C1",
            "Sheet1!D1",
            "Sheet1!E1",
            "Sheet1!F1",
            "Sheet1!B2",
            "Sheet1!G2",
            "Sheet1!B3",
            "Sheet2!A1",
        ]
    );

    let b1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("B1").expect("B1"),
        )
        .expect("B1 bound");
    assert!(b1.result.diagnostics.is_empty());
    let b2 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("B2").expect("B2"),
        )
        .expect("B2 bound");
    assert_eq!(b2.raw_formula, "");
    assert_eq!(b2.effective_formula, "A2*$C$1");
    assert_eq!(b2.result.raw_formula, "A2*$C$1");
    let b2_bound = bound_formula(&b2.result);
    let mut refs = Vec::new();
    collect_refs(&b2_bound.root, &mut refs);
    assert_eq!(refs[0].bounds.to_string(), "A2");
    let b3 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("B3").expect("B3"),
        )
        .expect("B3 bound");
    assert_eq!(b3.effective_formula, "A3*$C$1");
    let options = BindOptions {
        anchor: Some(b3.address),
        ..BindOptions::default()
    };
    assert_eq!(
        b3.result,
        bind_formula(
            &fixture.workbook,
            &b3.sheet_id,
            &b3.effective_formula,
            &options
        )
    );

    let c1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("C1").expect("C1"),
        )
        .expect("C1 bound");
    assert!(c1.result.diagnostics.is_empty());

    let d1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("D1").expect("D1"),
        )
        .expect("D1 bound");
    let d1_bound = bound_formula(&d1.result);
    assert_eq!(d1_bound.context, FormulaContext::Legacy);
    assert_eq!(d1_bound.array_formula_range, Some(array_range));

    let e1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("E1").expect("E1"),
        )
        .expect("E1 bound");
    let e1_bound = bound_formula(&e1.result);
    assert_eq!(e1_bound.context, FormulaContext::DynamicArray);
    assert_eq!(e1_bound.spill_range, Some(spill_range));

    let f1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("F1").expect("F1"),
        )
        .expect("F1 bound");
    assert_eq!(f1.result.status, BindStatus::Opaque);
    assert_eq!(f1.result.failure, Some(BindFailure::DataTableUnsupported));
    assert!(
        f1.result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_DATA_TABLE_OPAQUE)
    );

    let g2 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("G2").expect("G2"),
        )
        .expect("G2 bound");
    assert_eq!(g2.result.status, BindStatus::Opaque);
    assert_eq!(
        g2.result.failure,
        Some(BindFailure::SharedFormulaMasterMissing {
            shared_index: Some(99)
        })
    );
    assert!(
        g2.result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SHARED_MASTER_MISSING)
    );

    let sheet2 = bound
        .formula(
            &fixture.sheet("Sheet2"),
            CellAddr::parse_a1("A1").expect("A1"),
        )
        .expect("Sheet2 A1 bound");
    assert!(sheet2.result.diagnostics.is_empty());
    assert!(bound.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(bound.bound_formulas().count(), 7);
}

#[test]
fn shared_formula_member_helper_expands_and_handles_failures() {
    let fixture = Fixture::new(&["Sheet1"]);
    let options = BindOptions::default();
    let master = CellAddr::parse_a1("A1").expect("A1");
    let member = CellAddr::parse_a1("B2").expect("B2");
    let expanded = bind_shared_formula_member(
        &fixture.workbook,
        &fixture.sheet("Sheet1"),
        member,
        master,
        "=A1+$B$2",
        &options,
    );
    assert_eq!(expanded.status, BindStatus::Bound);
    assert_eq!(expanded.raw_formula, "B2+$B$2");
    let bound = bound_formula(&expanded);
    assert_eq!(bound.anchor, Some(member));
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs[0].bounds.to_string(), "B2");
    assert_eq!(refs[1].bounds.to_string(), "$B$2");

    let empty = bind_shared_formula_member(
        &fixture.workbook,
        &fixture.sheet("Sheet1"),
        member,
        master,
        "",
        &options,
    );
    assert_eq!(empty.status, BindStatus::Opaque);
    assert!(matches!(
        empty.failure,
        Some(BindFailure::SharedFormulaMasterMissing { .. })
    ));
    assert!(
        empty
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SHARED_MASTER_MISSING)
    );

    let out_of_bounds = bind_shared_formula_member(
        &fixture.workbook,
        &fixture.sheet("Sheet1"),
        CellAddr::parse_a1("A1").expect("A1"),
        CellAddr::parse_a1("B2").expect("B2"),
        "=A1",
        &options,
    );
    assert_eq!(out_of_bounds.status, BindStatus::Opaque);
    assert!(matches!(
        out_of_bounds.failure,
        Some(BindFailure::SharedFormulaTranslation { .. })
    ));
    assert!(
        out_of_bounds
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SHARED_TRANSLATION)
    );
}

#[test]
fn bind_document_matches_bind_workbook() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=1+2", FormulaKind::Normal);
    let package = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("part name"),
            b"<workbook/>".to_vec(),
        )],
        Some(b"original".to_vec()),
    )
    .expect("package");
    let document = WorkbookDocument::new(package, fixture.workbook.clone(), Limits::default())
        .expect("document");
    let via_document = bind_document(&document, &BindOptions::default());
    let via_workbook = bind_workbook(&fixture.workbook, &BindOptions::default());
    assert_eq!(via_document, via_workbook);
    assert_eq!(via_document.len(), 1);
}
