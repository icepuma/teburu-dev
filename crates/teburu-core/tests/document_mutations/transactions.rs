use super::*;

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
fn undo_journal_restores_phonetics_existing_changes_overlays_and_spill_edits() {
    use std::sync::Arc;
    let id = WorkbookId::derive(&[b"undo-journal"]);
    let sid = SheetId::derive_for_workbook(&id, "Sheet1");
    let mut workbook = Workbook::new(id);
    workbook
        .add_sheet(Sheet::new(
            sid.clone(),
            SheetName::new("Sheet1").expect("name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    {
        let data = workbook.sheet_mut(&sid).expect("sheet").data_mut();
        data.set_value(addr("A1"), CellValue::text("kanji"));
        assert!(data.set_phonetic(addr("A1"), Arc::from("reading")));
        data.set_value(addr("B1"), val(10.0));
        let anchor = Formula::new(
            "SEQUENCE(2)",
            FormulaKind::dynamic_array(Some(RangeRef::parse_a1("D1:D2").expect("range"))),
        );
        data.insert(addr("D1"), Cell::from_formula(anchor));
        data.set_value(addr("D2"), val(2.0));
    }
    let mut doc = document_with_workbook(workbook, Limits::default());
    // Seed a pre-existing change and overlay so rollback must preserve them.
    doc.apply_edit(DocumentEdit::set_value(sid.clone(), addr("B1"), val(20.0)))
        .expect("seed edit");
    doc.set_overlay(&sid, addr("C1"), val(5.0), OverlayKind::RuntimeInput)
        .expect("seed overlay");
    let before = doc.clone();
    let missing = SheetId::derive(&[b"missing-undo"]);

    let mut tx = doc.begin_transaction();
    tx.set_value(&sid, addr("A1"), CellValue::text("updated"))
        .set_value(&sid, addr("A1"), val(99.0))
        .set_value(&sid, addr("B1"), val(30.0))
        .clear_overlay(&sid, addr("C1"))
        .set_computed_result(&sid, addr("C1"), val(7.0))
        .edit_spill_anchor(&sid, addr("D1"), CellEdit::SetValue(val(42.0)))
        .set_value(&missing, addr("A1"), val(1.0));
    assert!(matches!(
        tx.commit(),
        Err(DocumentError::UnknownSheet { .. })
    ));
    assert_eq!(doc, before);
    assert_eq!(
        doc.spill_owner(&sid, addr("D2")).map(|(a, _)| a),
        Some(addr("D1"))
    );
    assert_eq!(
        doc.sheet(&sid).and_then(|s| s.data().phonetic(addr("A1"))),
        Some("reading")
    );
    assert_eq!(doc.revision(), Revision::new(1));

    // Mid-way spill anchor edit failure (RevisionOverflow on anchor write)
    // must restore cleared child D2, anchor D1, change set, and revision.
    let max_rev = Revision::new(u64::MAX);
    let mut spill_doc = doc.clone().with_revision_preserving_baseline(max_rev);
    let spill_before = spill_doc.clone();
    let err = spill_doc
        .apply_spill_anchor_edit(&sid, addr("D1"), CellEdit::SetValue(val(1.0)))
        .expect_err("revision overflow");
    assert!(matches!(err, DocumentError::RevisionOverflow));
    assert_eq!(spill_doc, spill_before);

    // apply_edits failure also restores pre-existing change entries and phonetics.
    let err = doc
        .apply_edits([
            DocumentEdit::set_value(sid.clone(), addr("A1"), val(1.0)),
            DocumentEdit::set_value(sid.clone(), addr("B1"), val(40.0)),
            DocumentEdit::set_value(missing, addr("A1"), val(2.0)),
        ])
        .expect_err("batch must fail");
    assert!(matches!(err, DocumentError::UnknownSheet { .. }));
    assert_eq!(doc, before);
    assert_eq!(
        doc.sheet(&sid).and_then(|s| s.data().phonetic(addr("A1"))),
        Some("reading")
    );
}
