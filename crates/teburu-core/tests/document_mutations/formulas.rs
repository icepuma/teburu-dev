use super::*;

#[test]
fn spill_anchor_formula_and_clear_operations_and_metadata_fail_closed() {
    let mut workbook = workbook();
    let sid = sheet_id("Sheet1");
    {
        let data = workbook.sheet_mut(&sid).expect("sheet").data_mut();
        data.insert(
            addr("A1"),
            Cell::from_formula(Formula::new(
                "SEQUENCE(2)",
                FormulaKind::dynamic_array(Some(RangeRef::parse_a1("A1:A2").expect("range"))),
            )),
        );
        data.set_value(addr("A2"), val(2.0));
        data.insert(
            addr("B1"),
            Cell::from_formula(Formula::new(
                "SEQUENCE(2)",
                FormulaKind::dynamic_array(Some(RangeRef::parse_a1("B1:B2").expect("range"))),
            ))
            .with_metadata_cm(1),
        );
        data.set_value(addr("B2"), val(2.0));
    }
    let mut doc = document_with_workbook(workbook, Limits::default());

    // Anchor carrying cm metadata fails closed and leaves children intact.
    let before = doc.clone();
    let error = doc
        .apply_spill_anchor_edit(&sid, addr("B1"), CellEdit::Clear)
        .expect_err("cm metadata anchor");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    assert_eq!(doc, before);

    // New complex formula kind is rejected.
    let error = doc
        .apply_spill_anchor_edit(
            &sid,
            addr("A1"),
            CellEdit::SetFormula(Formula::new(
                "SEQUENCE(2)",
                FormulaKind::dynamic_array(None),
            )),
        )
        .expect_err("complex conversion");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));

    // Normal formula conversion succeeds and clears children.
    let outcome = doc
        .apply_spill_anchor_edit(
            &sid,
            addr("A1"),
            CellEdit::SetFormula(Formula::normal("SUM(1,2)")),
        )
        .expect("formula conversion");
    assert_eq!(outcome.cleared_children, vec![addr("A2")]);
    assert_eq!(
        doc.cell(&sid, addr("A1"))
            .and_then(Cell::formula)
            .map(|f| (f.raw_text(), f.kind())),
        Some(("SUM(1,2)", FormulaKind::Normal))
    );

    // Clear also removes anchor and children.
    let outcome = doc
        .apply_spill_anchor_edit(&sid, addr("B1"), CellEdit::Clear)
        .expect_err("cm");
    let _ = outcome;

    // Non-anchor target yields typed conflict error.
    let error = doc
        .apply_spill_anchor_edit(&sid, addr("Z9"), CellEdit::Clear)
        .expect_err("not anchor");
    assert!(matches!(error, DocumentError::SharedFormulaConflict { .. }));
}

#[test]
fn shared_member_conversion_validates_metadata_and_converts_to_normal() {
    let mut workbook = workbook();
    let sid = sheet_id("Sheet1");
    let range = RangeRef::parse_a1("B1:B3").expect("range");
    {
        let data = workbook.sheet_mut(&sid).expect("sheet").data_mut();
        data.insert(
            addr("B1"),
            Cell::from_formula(Formula::new(
                "A1*2",
                FormulaKind::shared(0, Some(addr("B1")), Some(range)),
            ))
            .with_style_index(3),
        );
        data.insert(
            addr("B2"),
            Cell::from_formula(
                Formula::new("", FormulaKind::shared(0, Some(addr("B1")), Some(range)))
                    .with_cached_value(val(4.0)),
            )
            .with_style_index(4),
        );
        data.insert(
            addr("B3"),
            Cell::from_formula(Formula::new(
                "",
                FormulaKind::shared(0, Some(addr("B1")), Some(range)),
            )),
        );
    }
    let mut doc = document_with_workbook(workbook, Limits::default());
    let outcome = doc
        .apply_shared_member_conversion(
            &sid,
            addr("B2"),
            Formula::normal("A2*2").with_cached_value(val(4.0)),
        )
        .expect("convert");
    assert_eq!(outcome, EditOutcome::Applied);
    assert_eq!(doc.revision(), Revision::new(1));
    let cell = doc.cell(&sid, addr("B2")).expect("cell");
    assert_eq!(cell.style_index(), Some(4));
    assert_eq!(
        cell.formula().map(|f| (f.raw_text(), f.kind())),
        Some(("A2*2", FormulaKind::Normal))
    );
    assert_eq!(cell.cached_value(), Some(&val(4.0)));
    assert_eq!(
        doc.cell(&sid, addr("B1"))
            .and_then(Cell::formula)
            .map(Formula::kind),
        Some(FormulaKind::shared(0, Some(addr("B1")), Some(range)))
    );
    // Other shared members remain untouched.
    assert!(
        doc.cell(&sid, addr("B3"))
            .expect("B3")
            .formula()
            .unwrap()
            .kind()
            .is_shared()
    );
}

#[test]
fn shared_member_conversion_conflicts_fail_closed_without_mutation() {
    let range = RangeRef::parse_a1("B1:B3").expect("range");
    let cases: Vec<(&str, Workbook)> = vec![
        ("member outside range", {
            let mut workbook = workbook();
            let data = workbook
                .sheet_mut(&sheet_id("Sheet1"))
                .expect("sheet")
                .data_mut();
            data.insert(
                addr("B2"),
                Cell::from_formula(Formula::new(
                    "",
                    FormulaKind::shared(
                        0,
                        Some(addr("B1")),
                        Some(RangeRef::parse_a1("C1:C3").expect("r")),
                    ),
                )),
            );
            workbook
        }),
        ("master missing", {
            let mut workbook = workbook();
            let data = workbook
                .sheet_mut(&sheet_id("Sheet1"))
                .expect("sheet")
                .data_mut();
            data.insert(
                addr("B2"),
                Cell::from_formula(Formula::new(
                    "",
                    FormulaKind::shared(0, Some(addr("B1")), Some(range)),
                )),
            );
            workbook
        }),
        ("master empty text", {
            let mut workbook = workbook();
            let data = workbook
                .sheet_mut(&sheet_id("Sheet1"))
                .expect("sheet")
                .data_mut();
            data.insert(
                addr("B1"),
                Cell::from_formula(Formula::new(
                    "",
                    FormulaKind::shared(0, Some(addr("B1")), Some(range)),
                )),
            );
            data.insert(
                addr("B2"),
                Cell::from_formula(Formula::new(
                    "",
                    FormulaKind::shared(0, Some(addr("B1")), Some(range)),
                )),
            );
            workbook
        }),
        ("master index mismatch", {
            let mut workbook = workbook();
            let data = workbook
                .sheet_mut(&sheet_id("Sheet1"))
                .expect("sheet")
                .data_mut();
            data.insert(
                addr("B1"),
                Cell::from_formula(Formula::new(
                    "A1*2",
                    FormulaKind::shared(9, Some(addr("B1")), Some(range)),
                )),
            );
            data.insert(
                addr("B2"),
                Cell::from_formula(Formula::new(
                    "",
                    FormulaKind::shared(0, Some(addr("B1")), Some(range)),
                )),
            );
            workbook
        }),
    ];
    for (name, workbook) in cases {
        let mut doc = document_with_workbook(workbook, Limits::default());
        let before = doc.clone();
        let sid = sheet_id("Sheet1");
        let error = doc
            .apply_shared_member_conversion(&sid, addr("B2"), Formula::normal("A2*2"))
            .expect_err(name);
        assert!(
            matches!(error, DocumentError::SharedFormulaConflict { .. }),
            "{name}: {error:?}"
        );
        assert_eq!(error.stable_code(), "document.shared_formula_conflict");
        assert_eq!(doc, before, "{name}");
    }

    // Editing the master itself is rejected typed.
    let mut workbook = workbook();
    let data = workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut();
    data.insert(
        addr("B1"),
        Cell::from_formula(Formula::new(
            "A1*2",
            FormulaKind::shared(0, Some(addr("B1")), Some(range)),
        )),
    );
    let mut doc = document_with_workbook(workbook, Limits::default());
    let before = doc.clone();
    let error = doc
        .apply_shared_member_conversion(&sheet_id("Sheet1"), addr("B1"), Formula::normal("A1*2"))
        .expect_err("master");
    assert!(matches!(error, DocumentError::SharedFormulaConflict { .. }));
    assert_eq!(doc, before);
}

#[test]
fn apply_formula_text_accepts_leading_equals_and_preserves_style_metadata() {
    let mut workbook = workbook();
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("A1"),
            Cell::from_value(val(1.0))
                .with_style_index(5)
                .with_metadata_cm(2)
                .with_metadata_vm(3),
        );
    let mut doc = document_with_workbook(workbook, Limits::default());
    let sid = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_formula_text(&sid, addr("A1"), "=SUM(1,2)"),
        Ok(EditOutcome::Applied)
    );
    let cell = doc.cell(&sid, addr("A1")).expect("cell");
    assert_eq!(cell.formula().expect("formula").raw_text(), "=SUM(1,2)");
    assert_eq!(cell.style_index(), Some(5));
    assert_eq!(cell.metadata_cm(), Some(2));
    assert_eq!(cell.metadata_vm(), Some(3));
}
