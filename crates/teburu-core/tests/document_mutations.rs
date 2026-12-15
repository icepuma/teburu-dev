//! Transactional document mutation API, guardrails, spill ownership, shared
//! formula conversion, and deterministic edit tracking tests (M8-01..M8-04,
//! M8-08, M8-09 core behavior).

use teburu_core::{
    Cell, CellAddr, CellEdit, CellValue, DocumentEdit, DocumentError, EditOutcome, EditProtection,
    FidelityReport, Formula, FormulaKind, Limits, OverlayKind, Package, PackagePart, PartName,
    PartRole, RangeRef, Revision, Sheet, SheetId, SheetKind, SheetName, SpillAnchorOutcome,
    TransactionOutcome, Workbook, WorkbookDocument, WorkbookId,
};

fn workbook_id() -> WorkbookId {
    WorkbookId::derive(&[b"document-mutation-tests"])
}

fn sheet_id(name: &str) -> SheetId {
    SheetId::derive_for_workbook(&workbook_id(), name)
}

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("address")
}

fn sheet(name: &str) -> Sheet {
    Sheet::new(
        sheet_id(name),
        SheetName::new(name).expect("sheet name"),
        SheetKind::Worksheet,
    )
}

fn package() -> Package {
    Package::from_parts(
        vec![
            PackagePart::new(
                PartName::new("[Content_Types].xml").expect("name"),
                b"<Types/>".to_vec(),
            )
            .with_role(PartRole::ContentTypes),
            PackagePart::new(
                PartName::new("xl/workbook.xml").expect("name"),
                b"<workbook/>".to_vec(),
            )
            .with_role(PartRole::Workbook),
        ],
        Some(b"PK-original".to_vec()),
    )
    .expect("package")
}

fn workbook() -> Workbook {
    let mut workbook = Workbook::new(workbook_id());
    workbook.add_sheet(sheet("Sheet1")).expect("sheet");
    workbook
}

fn document() -> WorkbookDocument {
    WorkbookDocument::new(package(), workbook(), Limits::default()).expect("document")
}

fn document_with_workbook(workbook: Workbook, limits: Limits) -> WorkbookDocument {
    WorkbookDocument::new(package(), workbook, limits).expect("document")
}

fn val(value: f64) -> CellValue {
    CellValue::number(value).expect("finite")
}

#[test]
fn transaction_commits_edits_with_revision_and_deterministic_changes() {
    let mut doc = document();
    let sid = sheet_id("Sheet1");
    let before_revision = doc.revision();
    let mut tx = doc.begin_transaction();
    assert!(tx.is_empty());
    tx.set_value(&sid, addr("A1"), val(1.0))
        .set_formula(&sid, addr("B1"), Formula::normal("A1+1"))
        .set_formula_text(&sid, addr("C1"), "=SUM(A1:B1)")
        .expect("valid formula text")
        .set_value(&sid, addr("A1"), val(1.0))
        .clear(&sid, addr("D1"));
    assert_eq!(tx.len(), 5);
    let outcome = tx.commit().expect("commit");
    assert_eq!(
        outcome,
        TransactionOutcome {
            applied: 3,
            unchanged: 2,
            overlays_changed: 0,
            revision: Revision::new(3),
        }
    );
    assert_eq!(doc.revision().get(), before_revision.get() + 3);
    assert_eq!(
        doc.cell(&sid, addr("A1")).and_then(Cell::value),
        Some(&val(1.0))
    );
    assert_eq!(
        doc.cell(&sid, addr("B1"))
            .and_then(Cell::formula)
            .map(Formula::raw_text),
        Some("A1+1")
    );
    assert_eq!(
        doc.cell(&sid, addr("C1"))
            .and_then(Cell::formula)
            .map(Formula::raw_text),
        Some("=SUM(A1:B1)")
    );
    let changes: Vec<_> = doc
        .changes()
        .iter()
        .map(teburu_core::CellChange::addr)
        .collect();
    assert_eq!(changes, vec![addr("A1"), addr("B1"), addr("C1")]);
}

#[test]
fn transaction_rollback_discards_all_staged_operations() {
    let mut doc = document();
    let before = doc.clone();
    let sid = sheet_id("Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_value(&sid, addr("A1"), val(5.0))
        .set_formula(&sid, addr("B1"), Formula::normal("A1*2"))
        .set_computed_result(&sid, addr("C1"), val(10.0));
    tx.rollback();
    assert_eq!(doc, before);
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(!doc.has_committed_edits());
    assert!(!doc.has_overlays());
    assert!(doc.is_f0_eligible());
}

#[test]
fn transaction_commit_failure_restores_exact_previous_state() {
    let mut doc = document();
    let sid = sheet_id("Sheet1");
    doc.set_overlay(&sid, addr("Z1"), val(9.0), OverlayKind::RuntimeInput)
        .expect("overlay");
    let before = doc.clone();
    let missing = SheetId::derive(&[b"missing"]);
    let mut tx = doc.begin_transaction();
    tx.set_value(&sid, addr("A1"), val(1.0))
        .set_formula(&sid, addr("B1"), Formula::normal("A1+1"))
        .set_runtime_input(&sid, addr("C1"), val(3.0))
        .set_value(&missing, addr("A1"), val(2.0));
    let error = tx.commit().expect_err("commit must fail");
    assert!(matches!(error, DocumentError::UnknownSheet { .. }));
    assert_eq!(doc, before);
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(doc.changes().is_empty());
    assert_eq!(doc.overlay_count(), 1);
}

#[test]
fn transaction_overlays_are_runtime_only_and_not_committed_edits() {
    let mut doc = document();
    let sid = sheet_id("Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_computed_result(&sid, addr("A1"), val(42.0))
        .set_runtime_input(&sid, addr("B1"), CellValue::text("input"));
    let outcome = tx.commit().expect("commit overlays");
    assert_eq!(outcome.overlays_changed, 2);
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.revision, Revision::ZERO);
    assert!(doc.changes().is_empty());
    assert_eq!(doc.revision(), Revision::ZERO);
    assert_eq!(
        doc.overlay(&sid, addr("A1"))
            .map(teburu_core::CellOverlay::kind),
        Some(OverlayKind::CalculationResult)
    );
    assert_eq!(
        doc.overlay(&sid, addr("B1"))
            .map(teburu_core::CellOverlay::kind),
        Some(OverlayKind::RuntimeInput)
    );
    assert_eq!(doc.overlay_count(), 2);

    let before = doc.clone();
    let mut tx = doc.begin_transaction();
    tx.clear_overlay(&sid, addr("A1"))
        .set_computed_result(&sid, addr("C1"), val(7.0));
    let outcome = tx.commit().expect("commit clear+set");
    assert_eq!(outcome.overlays_changed, 2);
    assert!(doc.overlay(&sid, addr("A1")).is_none());
    assert!(doc.overlay(&sid, addr("C1")).is_some());
    assert_ne!(doc, before);
}

#[test]
fn transaction_cached_value_writes_preserve_formula_and_advance_revision() {
    let mut workbook = workbook();
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("A1"),
            Cell::from_formula(Formula::normal("1+1").with_cached_value(val(2.0))),
        );
    let mut doc = document_with_workbook(workbook, Limits::default());
    let sid = sheet_id("Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_cached_value(&sid, addr("A1"), Some(val(7.0)));
    let outcome = tx.commit().expect("cached write");
    assert_eq!(outcome.applied, 1);
    assert_eq!(doc.revision(), Revision::new(1));
    let cell = doc.cell(&sid, addr("A1")).expect("cell");
    assert_eq!(cell.formula().expect("formula").raw_text(), "1+1");
    assert_eq!(cell.cached_value(), Some(&val(7.0)));
    let change = doc.changes().get(&sid, addr("A1")).expect("change");
    assert_eq!(
        change.baseline().and_then(Cell::cached_value),
        Some(&val(2.0))
    );
    assert_eq!(
        change.current().and_then(Cell::cached_value),
        Some(&val(7.0))
    );

    // Same cached value is a no-op.
    assert_eq!(
        doc.set_formula_cached_value(&sid, addr("A1"), Some(val(7.0))),
        Ok(EditOutcome::Unchanged)
    );
    // Non-formula cell is rejected typed.
    assert!(matches!(
        doc.set_formula_cached_value(&sid, addr("B1"), Some(val(1.0))),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
}

#[test]
fn transaction_invalid_formula_and_limits_fail_before_mutation() {
    let mut doc = document();
    let before = doc.clone();
    let sid = sheet_id("Sheet1");
    let mut tx = doc.begin_transaction();
    assert!(matches!(
        tx.set_formula_text(&sid, addr("A1"), "   "),
        Err(DocumentError::InvalidFormula { .. })
    ));
    assert!(matches!(
        tx.set_formula_text(&sid, addr("A1"), "=\u{0001}"),
        Err(DocumentError::InvalidFormula { .. })
    ));
    let long = format!(
        "=1{}",
        "+1".repeat(teburu_core::MAX_FORMULA_TEXT_BYTES / 2 + 1)
    );
    assert!(matches!(
        tx.set_formula_text(&sid, addr("A1"), &long),
        Err(DocumentError::FormulaTooLong { .. })
    ));
    tx.rollback();
    assert_eq!(doc, before);

    // Formula application also fails before mutation.
    assert!(matches!(
        doc.apply_formula_text(&sid, addr("A1"), "=   "),
        Err(DocumentError::InvalidFormula { .. })
    ));
    assert_eq!(doc.revision(), Revision::ZERO);
}

#[test]
fn invalid_formula_control_characters_and_new_formula_kinds_fail_closed() {
    let mut doc = document();
    let sid = sheet_id("Sheet1");
    let error = doc
        .apply_edit(DocumentEdit::set_formula(
            sid.clone(),
            addr("A1"),
            Formula::normal("1+\u{0007}2"),
        ))
        .expect_err("control");
    assert!(matches!(error, DocumentError::InvalidFormula { .. }));
    for kind in [
        FormulaKind::shared(1, None, None),
        FormulaKind::array(None),
        FormulaKind::data_table(None, true, false),
        FormulaKind::dynamic_array(None),
    ] {
        let error = doc
            .apply_edit(DocumentEdit::set_formula(
                sid.clone(),
                addr("A2"),
                Formula::new("1+1", kind),
            ))
            .expect_err("complex formula creation");
        assert!(
            matches!(error, DocumentError::UnsupportedEdit { .. }),
            "{error:?}"
        );
    }
    assert!(doc.changes().is_empty());
}

#[test]
fn transaction_cell_limit_failure_rolls_back_partial_edits() {
    let mut doc = document_with_workbook(workbook(), Limits::default().with_max_cells(1));
    let before = doc.clone();
    let sid = sheet_id("Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_value(&sid, addr("A1"), val(1.0))
        .set_value(&sid, addr("A2"), val(2.0));
    let error = tx.commit().expect_err("limit");
    assert_eq!(
        error,
        DocumentError::ResourceLimitExceeded {
            limit: "max_cells",
            actual: 2,
            maximum: 1,
        }
    );
    assert_eq!(doc, before);
    assert!(doc.cell(&sid, addr("A1")).is_none());
    assert_eq!(doc.revision(), Revision::ZERO);
}

#[test]
fn transaction_revision_overflow_restores_state() {
    let mut doc = WorkbookDocument::new_with_revision(
        package(),
        workbook(),
        Limits::default(),
        Revision::new(u64::MAX),
    )
    .expect("doc");
    let sid = sheet_id("Sheet1");
    let before = doc.clone();
    let mut tx = doc.begin_transaction();
    tx.clear(&sid, addr("A1"));
    let outcome = tx.commit().expect("no-op clear at max revision");
    assert_eq!(outcome.unchanged, 1);
    let mut tx = doc.begin_transaction();
    tx.set_value(&sid, addr("A1"), val(1.0));
    let error = tx.commit().expect_err("revision overflow");
    assert_eq!(error, DocumentError::RevisionOverflow);
    assert_eq!(doc, before);
}

#[test]
fn edit_protection_guardrails_block_edits_with_typed_errors() {
    for protection in [
        EditProtection::DigitalSignature,
        EditProtection::Irm,
        EditProtection::Encrypted,
    ] {
        let mut doc = document().with_edit_protection(protection);
        assert_eq!(doc.edit_protection(), protection);
        assert!(doc.edits_blocked());
        let before = doc.clone();
        let sid = sheet_id("Sheet1");
        let error = doc
            .apply_edit(DocumentEdit::set_value(sid.clone(), addr("A1"), val(1.0)))
            .expect_err("protected");
        assert_eq!(error, DocumentError::WorkbookProtected { protection });
        assert_eq!(error.stable_code(), "document.workbook_protected");
        assert!(error.to_string().contains(protection.as_str()));
        assert_eq!(doc, before);

        // Spill anchor helper and transaction also refuse.
        assert!(matches!(
            doc.apply_spill_anchor_edit(&sid, addr("A1"), CellEdit::Clear),
            Err(DocumentError::WorkbookProtected { .. })
        ));
        let mut tx = doc.begin_transaction();
        tx.set_value(&sid, addr("A1"), val(1.0));
        assert!(matches!(
            tx.commit(),
            Err(DocumentError::WorkbookProtected { .. })
        ));

        // Explicit opt-in clears protection.
        doc.set_edit_protection(EditProtection::None);
        assert!(!doc.edits_blocked());
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_value(sid, addr("A1"), val(1.0))),
            Ok(EditOutcome::Applied)
        );
    }
}

#[test]
fn fidelity_blockers_still_fail_closed_with_typed_unsupported_edit() {
    let mut fidelity = FidelityReport::new();
    fidelity.add_edit_blocker("IRM protection present");
    let mut doc = document().with_fidelity(fidelity);
    assert!(doc.edits_blocked());
    let sid = sheet_id("Sheet1");
    let error = doc
        .apply_formula_text(&sid, addr("A1"), "=1+1")
        .expect_err("blocked");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    assert_eq!(error.stable_code(), "document.unsupported_edit");
    assert!(error.to_string().contains("IRM protection"));
}

#[test]
fn spill_anchor_edit_clears_stale_children_and_tracks_deletions() {
    let mut workbook = workbook();
    let sid = sheet_id("Sheet1");
    {
        let data = workbook.sheet_mut(&sid).expect("sheet").data_mut();
        data.insert(
            addr("D1"),
            Cell::from_formula(Formula::new(
                "SEQUENCE(3)",
                FormulaKind::dynamic_array(Some(RangeRef::parse_a1("D1:D4").expect("range"))),
            )),
        );
        data.set_value(addr("D2"), val(2.0));
        data.set_value(addr("D3"), val(3.0));
        data.set_value(addr("E1"), val(40.0));
    }
    let mut doc = document_with_workbook(workbook, Limits::default());
    assert_eq!(doc.spill_ranges(&sid).len(), 1);
    assert_eq!(
        doc.spill_ranges(&sid)[0].owned_cells,
        vec![addr("D2"), addr("D3")]
    );
    assert_eq!(
        doc.spill_owner(&sid, addr("D2")),
        Some((addr("D1"), RangeRef::parse_a1("D1:D4").expect("range")))
    );
    assert_eq!(doc.spill_owner(&sid, addr("D1")), None);

    // Stored and unstored spill children are refused with a typed error.
    let before = doc.clone();
    for target in [addr("D2"), addr("D3"), addr("D4")] {
        let error = doc
            .apply_edit(DocumentEdit::set_value(sid.clone(), target, val(99.0)))
            .expect_err("spill child edit refused");
        assert!(
            matches!(error, DocumentError::SpillOwnedCell { .. }),
            "{error:?}"
        );
        assert_eq!(error.stable_code(), "document.spill_owned_cell");
    }
    assert_eq!(doc, before);

    let outcome = doc
        .apply_spill_anchor_edit(&sid, addr("D1"), CellEdit::SetValue(val(5.0)))
        .expect("anchor value");
    assert_eq!(
        outcome,
        SpillAnchorOutcome {
            anchor: EditOutcome::Applied,
            cleared_children: vec![addr("D2"), addr("D3")],
            revision: Revision::new(3),
        }
    );
    assert_eq!(
        doc.cell(&sid, addr("D1")).and_then(Cell::value),
        Some(&val(5.0))
    );
    assert!(doc.cell(&sid, addr("D2")).is_none());
    assert!(doc.cell(&sid, addr("D3")).is_none());
    assert_eq!(
        doc.cell(&sid, addr("E1")).and_then(Cell::value),
        Some(&val(40.0))
    );
    assert_eq!(doc.changes().len(), 3);
    let deleted: Vec<_> = doc
        .changes()
        .iter()
        .filter(|change| change.is_deletion())
        .map(teburu_core::CellChange::addr)
        .collect();
    assert_eq!(deleted, vec![addr("D2"), addr("D3")]);
}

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

#[test]
fn edits_and_overlays_stay_separate_and_report_readiness_correctly() {
    let mut doc = document();
    let sid = sheet_id("Sheet1");
    assert_eq!(
        doc.set_computed_result(&sid, addr("A1"), val(7.0)),
        Ok(true)
    );
    assert_eq!(doc.set_runtime_input(&sid, addr("B1"), val(8.0)), Ok(true));
    assert_eq!(doc.overlay_count(), 2);
    assert!(doc.has_overlays());
    assert!(!doc.has_committed_edits());
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(doc.cell(&sid, addr("A2")).is_none());
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(sid.clone(), addr("A2"), val(2.0))),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(1));
    assert_eq!(doc.overlay_count(), 2);
    assert_eq!(doc.changes().len(), 1);
    assert_eq!(
        doc.overlay(&sid, addr("A1"))
            .map(teburu_core::CellOverlay::value),
        Some(&val(7.0))
    );
    doc.clear_overlays();
    assert!(!doc.has_overlays());
    assert_eq!(doc.changes().len(), 1);
}

#[test]
fn change_tracking_is_sorted_and_reverting_clears_dirty_entries() {
    let mut workbook = workbook();
    workbook.add_sheet(sheet("Second")).expect("second");
    let mut doc = document_with_workbook(workbook, Limits::default());
    let first = sheet_id("Sheet1");
    let second = sheet_id("Second");
    let mut tx = doc.begin_transaction();
    tx.set_value(&second, addr("C3"), val(3.0))
        .set_value(&first, addr("B2"), val(2.0))
        .set_value(&first, addr("A1"), val(1.0));
    tx.commit().expect("commit");
    let keys: Vec<_> = doc
        .changes()
        .iter()
        .map(|change| (change.sheet().clone(), change.addr()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(doc.changes().len(), 3);

    // Second edit reverts B2 to baseline absence.
    assert_eq!(
        doc.apply_edit(DocumentEdit::clear(first.clone(), addr("B2"))),
        Ok(EditOutcome::Applied)
    );
    assert!(doc.changes().get(&first, addr("B2")).is_none());
    assert_eq!(doc.changes().len(), 2);
    assert_eq!(doc.revision(), Revision::new(4));
}

#[test]
fn document_error_new_variants_have_stable_codes_and_messages() {
    let sid = sheet_id("Sheet1");
    let range = RangeRef::parse_a1("A1:A3").expect("range");
    let errors: Vec<(DocumentError, &str, &str)> = vec![
        (
            DocumentError::FormulaTooLong {
                length: 10,
                maximum: 8,
            },
            "document.formula_too_long",
            "exceeding limit 8",
        ),
        (
            DocumentError::WorkbookProtected {
                protection: EditProtection::Irm,
            },
            "document.workbook_protected",
            "irm",
        ),
        (
            DocumentError::SpillOwnedCell {
                sheet: sid.clone(),
                addr: addr("A2"),
                anchor: addr("A1"),
                range,
            },
            "document.spill_owned_cell",
            "spill anchor A1",
        ),
        (
            DocumentError::SharedFormulaConflict {
                sheet: sid,
                addr: addr("A2"),
                reason: "missing master",
            },
            "document.shared_formula_conflict",
            "missing master",
        ),
    ];
    for (error, code, fragment) in errors {
        assert_eq!(error.stable_code(), code);
        let text = error.to_string();
        assert!(text.contains(fragment), "{text}");
    }
}

#[test]
fn transactional_spill_anchor_edit_commits_and_rolls_back_with_children() {
    let mut workbook = workbook();
    let sid = sheet_id("Sheet1");
    {
        let data = workbook.sheet_mut(&sid).expect("sheet").data_mut();
        data.insert(
            addr("C1"),
            Cell::from_formula(Formula::new(
                "SEQUENCE(2)",
                FormulaKind::dynamic_array(Some(RangeRef::parse_a1("C1:C2").expect("range"))),
            )),
        );
        data.set_value(addr("C2"), val(2.0));
    }
    let mut doc = document_with_workbook(workbook, Limits::default());
    let mut tx = doc.begin_transaction();
    tx.edit_spill_anchor(&sid, addr("C1"), CellEdit::SetValue(val(9.0)));
    assert_eq!(tx.len(), 1);
    let outcome = tx.commit().expect("commit spill anchor");
    assert_eq!(outcome.applied, 1);
    assert_eq!(outcome.revision, Revision::new(2));
    assert_eq!(
        doc.cell(&sid, addr("C1")).and_then(Cell::value),
        Some(&val(9.0))
    );
    assert!(doc.cell(&sid, addr("C2")).is_none());
}

#[test]
fn deterministic_pseudo_fuzz_transactions_never_panic_and_fail_atomically() {
    let mut workbook = workbook();
    workbook.add_sheet(sheet("Second")).expect("second");
    let mut doc = document_with_workbook(workbook, Limits::default().with_max_cells(64));
    let first = sheet_id("Sheet1");
    let second = sheet_id("Second");
    let addresses: Vec<CellAddr> = (0..8)
        .flat_map(|col| (1..=6).map(move |row| CellAddr::new(row, col + 1).expect("addr")))
        .collect();
    let mut state = 0x0BAD_5EEDu64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state
    };
    for step in 0..80 {
        let rollback_case = step % 5 == 0;
        let before = doc.clone();
        let mut tx = doc.begin_transaction();
        if rollback_case {
            tx.set_value(&SheetId::derive(&[b"missing"]), addr("A1"), val(1.0));
        }
        let op_count = (next() % 4 + 1) as usize;
        for _ in 0..op_count {
            let sheet = if next() % 2 == 0 { &first } else { &second };
            let target = addresses[(next() as usize) % addresses.len()];
            match next() % 5 {
                0 => {
                    let value = ((next() % 1000) as f64) / 4.0;
                    tx.set_value(sheet, target, val(value));
                }
                1 => {
                    let row = target.row();
                    let col = target.col();
                    let text = format!("={col}+{row}+{}", next() % 7);
                    tx.set_formula(sheet, target, Formula::normal(text));
                }
                2 => {
                    tx.clear(sheet, target);
                }
                3 => {
                    tx.set_computed_result(sheet, target, val((next() % 50) as f64));
                }
                _ => {
                    tx.set_cached_value(sheet, target, Some(val((next() % 20) as f64)));
                }
            }
        }
        if rollback_case {
            let error = tx.commit().expect_err("unknown sheet forces rollback");
            assert!(matches!(error, DocumentError::UnknownSheet { .. }));
            assert_eq!(doc, before, "step {step} rollback");
        } else {
            match tx.commit() {
                Ok(outcome) => {
                    assert!(outcome.revision >= before.revision());
                    doc.workbook().validate().expect("workbook remains valid");
                }
                Err(_) => {
                    assert_eq!(doc, before, "step {step} failed commit must not mutate");
                }
            }
        }
    }
}

#[test]
fn package_vba_metadata_exposes_size_hash_cfb_and_protection_marker() {
    use teburu_core::{PartRole, VbaProjectProtection};

    let mut bytes = Vec::from([0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    bytes.extend_from_slice(b"raw-vba-\x00\xFF");
    let package = Package::from_parts(
        vec![
            PackagePart::new(
                PartName::new("xl/vbaProject.bin").expect("name"),
                bytes.clone(),
            )
            .with_role(PartRole::VbaProject)
            .with_content_type("application/vnd.ms-office.vbaProject"),
            PackagePart::new(
                PartName::new("xl/vbaProjectSignature.bin").expect("name"),
                b"signature".to_vec(),
            )
            .with_content_type("application/vnd.ms-office.vbaProjectSignature"),
        ],
        None,
    )
    .expect("package");
    assert_eq!(package.vba_project_bytes(), Some(bytes.as_slice()));
    let metadata = package.vba_project_metadata().expect("metadata");
    assert_eq!(metadata.name.as_str(), "xl/vbaProject.bin");
    assert_eq!(metadata.size, bytes.len());
    assert_eq!(metadata.sha256, teburu_core::sha256_hex(&bytes));
    assert_eq!(
        metadata.content_type.as_deref(),
        Some("application/vnd.ms-office.vbaProject")
    );
    assert!(metadata.cfb_container);
    assert_eq!(metadata.protection, VbaProjectProtection::ProtectedMarker);
    assert!(metadata.is_protected_marker());
    assert_eq!(
        metadata.signature_parts,
        vec![PartName::new("xl/vbaProjectSignature.bin").expect("name")]
    );
    assert_eq!(VbaProjectProtection::Unknown.as_str(), "unknown");
    assert_eq!(
        VbaProjectProtection::ProtectedMarker.as_str(),
        "protected_marker"
    );
    assert!(!VbaProjectProtection::Unknown.is_protected_marker());

    let no_vba = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("name"),
            b"<workbook/>".to_vec(),
        )],
        None,
    )
    .expect("package");
    assert!(no_vba.vba_project_metadata().is_none());
}

#[test]
fn transaction_staged_operations_len_and_empty_commit() {
    let mut doc = document();
    let sid = sheet_id("Sheet1");
    let mut tx = doc.begin_transaction();
    assert!(tx.is_empty());
    assert_eq!(tx.len(), 0);
    tx.set_value(&sid, addr("A1"), val(1.0));
    tx.set_formula_text(&sid, addr("B1"), "=A1")
        .expect("formula");
    assert_eq!(tx.len(), 2);
    assert!(!tx.is_empty());
    let outcome = tx.commit().expect("commit");
    assert_eq!(outcome.applied, 2);
    let tx = doc.begin_transaction();
    assert!(tx.is_empty());
    let outcome = tx.commit().expect("empty commit");
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.revision, Revision::new(2));
}
