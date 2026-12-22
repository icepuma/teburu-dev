//! Cell edits, rollback and structural edit protection.

use super::*;

#[test]
fn set_value_formula_and_clear_update_model_changes_and_revision() {
    let mut doc = document();
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::number(1.5).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(1));
    assert!(doc.has_committed_edits());
    assert!(doc.is_dirty());
    assert!(!doc.is_pristine());
    assert!(!doc.is_f0_eligible());
    assert_eq!(doc.emission_readiness(), EmissionReadiness::Modified);
    assert_eq!(
        doc.cell(&sheet, addr("A1")).and_then(Cell::value),
        Some(&CellValue::number(1.5).expect("finite"))
    );
    let change = doc.changes().get(&sheet, addr("A1")).expect("change");
    assert_eq!(change.baseline(), None);
    assert!(change.is_insertion());
    assert!(!change.is_deletion());
    assert_eq!(change.sheet(), &sheet);
    assert_eq!(change.addr(), addr("A1"));
    assert_eq!(
        change.current().and_then(Cell::value),
        Some(&CellValue::number(1.5).expect("finite"))
    );
    assert_eq!(doc.dirty_sheets(), vec![&sheet]);
    assert_eq!(doc.changes().dirty_sheets(), vec![sheet.clone()]);

    let formula =
        Formula::normal("=A1*2").with_cached_value(CellValue::number(3.0).expect("finite"));
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_formula(
            sheet.clone(),
            addr("B1"),
            formula.clone()
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(2));
    assert_eq!(
        doc.cell(&sheet, addr("B1")).and_then(Cell::formula),
        Some(&formula)
    );
    assert_eq!(
        doc.cell(&sheet, addr("B1")).and_then(Cell::cached_value),
        Some(&CellValue::number(3.0).expect("finite"))
    );

    assert_eq!(
        doc.apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1"))),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(3));
    assert!(doc.cell(&sheet, addr("A1")).is_none());
    // A1 did not exist at baseline, so clearing it restores baseline state.
    assert!(doc.changes().get(&sheet, addr("A1")).is_none());
    assert_eq!(doc.changes().len(), 1);
    assert!(
        doc.changes()
            .get(&sheet, addr("B1"))
            .expect("B1 change")
            .is_insertion()
    );
}

#[test]
fn clearing_baseline_cell_records_deletion_change() {
    let mut workbook = workbook_with_sheet();
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .set_value(addr("A1"), CellValue::number(4.0).expect("finite"));
    let mut doc =
        WorkbookDocument::new(package_with_archive(), workbook, Limits::default()).expect("doc");
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1"))),
        Ok(EditOutcome::Applied)
    );
    let change = doc.changes().get(&sheet, addr("A1")).expect("deletion");
    assert!(change.is_deletion());
    assert!(!change.is_insertion());
    assert_eq!(
        change.baseline().and_then(Cell::value),
        Some(&CellValue::number(4.0).expect("finite"))
    );
    assert_eq!(change.current(), None);
}

#[test]
fn clearing_new_cell_is_noop_and_identical_edits_do_not_bump_revision() {
    let mut doc = document();
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_edit(DocumentEdit::clear(sheet.clone(), addr("A1"))),
        Ok(EditOutcome::Unchanged)
    );
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(doc.changes().is_empty());

    let value = CellValue::text("hello");
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            value.clone()
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            value.clone()
        )),
        Ok(EditOutcome::Unchanged)
    );
    assert_eq!(doc.revision(), Revision::new(1));
    assert_eq!(doc.changes().len(), 1);

    // Empty value is equivalent to Clear.
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::Empty
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(2));
    assert!(doc.changes().is_empty());
    assert!(!doc.has_committed_edits());
    assert!(!doc.is_pristine(), "revision still advanced");
}

#[test]
fn reverting_to_baseline_clears_dirty_tracking_but_not_revision() {
    let mut file_workbook = workbook_with_sheet();
    file_workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .set_value(addr("A1"), CellValue::number(10.0).expect("finite"));
    let mut doc = WorkbookDocument::new(package_with_archive(), file_workbook, Limits::default())
        .expect("doc");
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::number(20.0).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.changes().len(), 1);
    let change = doc.changes().get(&sheet, addr("A1")).expect("change");
    assert_eq!(
        change.baseline().and_then(Cell::value),
        Some(&CellValue::number(10.0).expect("finite"))
    );
    assert_eq!(
        change.current().and_then(Cell::value),
        Some(&CellValue::number(20.0).expect("finite"))
    );
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::number(10.0).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(2));
    assert!(doc.changes().is_empty());
    assert!(doc.dirty_sheets().is_empty());
    assert_eq!(
        doc.cell(&sheet, addr("A1")).and_then(Cell::value),
        Some(&CellValue::number(10.0).expect("finite"))
    );
}

#[test]
fn edit_preserves_style_and_metadata_of_existing_cell() {
    let mut workbook = workbook_with_sheet();
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("A1"),
            Cell::from_value(CellValue::number(1.0).expect("finite"))
                .with_style_index(4)
                .with_metadata_cm(5)
                .with_metadata_vm(6),
        );
    let mut doc =
        WorkbookDocument::new(package_with_archive(), workbook, Limits::default()).expect("doc");
    let sheet = sheet_id("Sheet1");
    doc.apply_edit(DocumentEdit::set_value(
        sheet.clone(),
        addr("A1"),
        CellValue::text("changed"),
    ))
    .expect("edit");
    let cell = doc.cell(&sheet, addr("A1")).expect("cell");
    assert_eq!(cell.style_index(), Some(4));
    assert_eq!(cell.metadata_cm(), Some(5));
    assert_eq!(cell.metadata_vm(), Some(6));
    assert_eq!(cell.value(), Some(&CellValue::text("changed")));

    doc.apply_edit(DocumentEdit::set_formula(
        sheet.clone(),
        addr("A1"),
        Formula::normal("NOW()"),
    ))
    .expect("formula edit");
    let cell = doc.cell(&sheet, addr("A1")).expect("cell");
    assert_eq!(cell.style_index(), Some(4));
    assert_eq!(cell.formula().expect("formula").raw_text(), "NOW()");
}

#[test]
fn edit_rejects_unknown_sheet_invalid_address_and_bad_formula() {
    let mut doc = document();
    let missing = SheetId::derive(&[b"missing"]);
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            missing.clone(),
            addr("A1"),
            CellValue::boolean(true)
        )),
        Err(DocumentError::UnknownSheet {
            sheet: missing.clone()
        })
    );
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(doc.changes().is_empty());

    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_a1_edit(&sheet, "A0", CellEdit::SetValue(CellValue::boolean(true))),
        Err(DocumentError::InvalidCellAddress {
            address: "A0".to_owned(),
            error: crate::address::AddressError::RowOutOfBounds { row: 0 }
        })
    );
    assert!(matches!(
        doc.apply_a1_edit(&sheet, "XFE1", CellEdit::SetValue(CellValue::boolean(true))),
        Err(DocumentError::InvalidCellAddress { .. })
    ));
    assert_eq!(
        doc.apply_a1_edit(
            &sheet,
            "B2",
            CellEdit::SetValue(CellValue::number(2.0).expect("finite"))
        ),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_formula(
            sheet,
            addr("C3"),
            Formula::normal("   ")
        )),
        Err(DocumentError::InvalidFormula {
            reason: "formula text cannot be empty"
        })
    );
    assert_eq!(doc.revision(), Revision::new(1));
    assert_eq!(
        doc.apply_a1_edit(&sheet_id("Sheet1"), "D4", CellEdit::Clear),
        Ok(EditOutcome::Unchanged)
    );
}

#[test]
fn edit_rejects_complex_formula_cells_fail_closed() {
    let complex_kinds = [
        FormulaKind::shared(1, Some(addr("A1")), None),
        FormulaKind::array(Some(RangeRef::parse_a1("A1:A2").expect("range"))),
        FormulaKind::data_table(None, false, false),
        FormulaKind::dynamic_array(None),
    ];
    for (index, kind) in complex_kinds.into_iter().enumerate() {
        let mut workbook = workbook_with_sheet();
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                addr("A1"),
                Cell::from_formula(Formula::new("SUM(B1:B2)", kind)),
            );
        let mut doc = WorkbookDocument::new(package_with_archive(), workbook, Limits::default())
            .expect("doc");
        let sheet = sheet_id("Sheet1");
        let error = doc
            .apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.0).expect("finite"),
            ))
            .expect_err("complex formula edit must fail");
        match error {
            DocumentError::UnsupportedEdit { reason } => {
                assert!(reason.contains(kind.name()), "kind {}", kind.name());
            }
            other => panic!("unexpected error for case {index}: {other:?}"),
        }
        assert_eq!(doc.revision(), Revision::ZERO);
        assert!(doc.changes().is_empty());
        // Identical formula no-op is still Unchanged.
        assert_eq!(
            doc.apply_edit(DocumentEdit::set_formula(
                sheet,
                addr("A1"),
                Formula::new("SUM(B1:B2)", kind)
            )),
            Ok(EditOutcome::Unchanged)
        );
    }
}

#[test]
fn cell_limit_is_enforced_on_new_cells_and_rolls_back() {
    let mut doc = WorkbookDocument::new(
        package_with_archive(),
        workbook_with_sheet(),
        Limits::default().with_max_cells(1),
    )
    .expect("doc");
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::number(1.0).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A2"),
            CellValue::number(2.0).expect("finite")
        )),
        Err(DocumentError::ResourceLimitExceeded {
            limit: "max_cells",
            actual: 2,
            maximum: 1
        })
    );
    assert_eq!(doc.revision(), Revision::new(1));
    assert_eq!(doc.changes().len(), 1);
    // Replacing the existing cell is allowed at the limit.
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet,
            addr("A1"),
            CellValue::number(3.0).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.revision(), Revision::new(2));
}

#[test]
fn revision_overflow_fails_closed() {
    let mut doc = WorkbookDocument::new_with_revision(
        package_with_archive(),
        workbook_with_sheet(),
        Limits::default(),
        Revision::new(u64::MAX),
    )
    .expect("doc");
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::boolean(true)
        )),
        Err(DocumentError::RevisionOverflow)
    );
    assert!(doc.cell(&sheet, addr("A1")).is_none());
    assert!(doc.changes().is_empty());
    // No-op still succeeds at max revision because it does not advance.
    assert_eq!(
        doc.apply_edit(DocumentEdit::clear(sheet, addr("A1"))),
        Ok(EditOutcome::Unchanged)
    );
}

#[test]
fn failed_batches_restore_earlier_change_entries() {
    let mut doc = document();
    let sheet = sheet_id("Sheet1");
    let set = |cell: &str, value: &str| {
        DocumentEdit::set_value(sheet.clone(), addr(cell), CellValue::text(value))
    };
    doc.apply_edit(set("A1", "first")).expect("edit");
    let before = doc.clone();
    // A1 returns to its baseline, then changes again. A2 is new.
    let error = doc.apply_edits([
        DocumentEdit::clear(sheet.clone(), addr("A1")),
        set("A1", "second"),
        set("A2", "third"),
        DocumentEdit::clear(sheet.clone(), addr("A1")),
        DocumentEdit::clear(sheet_id("Missing"), addr("A1")),
    ]);
    assert!(matches!(error, Err(DocumentError::UnknownSheet { .. })));
    assert_eq!(doc, before);
}

#[test]
fn batch_edits_apply_atomically_and_roll_back_on_error() {
    let mut doc = document();
    let sheet = sheet_id("Sheet1");
    let outcome = doc
        .apply_edits([
            DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.0).expect("finite"),
            ),
            DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.0).expect("finite"),
            ),
            DocumentEdit::set_formula(sheet.clone(), addr("B1"), Formula::normal("A1+1")),
        ])
        .expect("batch");
    assert_eq!(outcome.applied, 2);
    assert_eq!(outcome.unchanged, 1);
    assert_eq!(outcome.revision, Revision::new(2));
    assert_eq!(doc.revision(), Revision::new(2));

    let before = doc.clone();
    let error = doc
        .apply_edits([
            DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(9.0).expect("finite"),
            ),
            DocumentEdit::clear(sheet.clone(), addr("B1")),
            DocumentEdit::set_value(
                SheetId::derive(&[b"missing"]),
                addr("C1"),
                CellValue::boolean(true),
            ),
        ])
        .expect_err("batch must fail");
    assert!(matches!(error, DocumentError::UnknownSheet { .. }));
    assert_eq!(doc, before, "failed batch must restore full document");
}

#[test]
fn structural_changes_are_rejected_without_mutation() {
    let mut doc = document();
    let before = doc.clone();
    let changes = [
        StructuralChange::InsertRows {
            sheet: sheet_id("Sheet1"),
            at_row: 1,
            count: 1,
        },
        StructuralChange::DeleteRows {
            sheet: sheet_id("Sheet1"),
            at_row: 1,
            count: 1,
        },
        StructuralChange::InsertColumns {
            sheet: sheet_id("Sheet1"),
            at_col: 1,
            count: 1,
        },
        StructuralChange::DeleteColumns {
            sheet: sheet_id("Sheet1"),
            at_col: 1,
            count: 1,
        },
        StructuralChange::AddSheet {
            name: "New".to_owned(),
            kind: SheetKind::Worksheet,
        },
        StructuralChange::RemoveSheet {
            sheet: sheet_id("Sheet1"),
        },
        StructuralChange::RenameSheet {
            sheet: sheet_id("Sheet1"),
            new_name: "Renamed".to_owned(),
        },
        StructuralChange::MoveSheet {
            sheet: sheet_id("Sheet1"),
            to_index: 0,
        },
    ];
    for change in changes {
        let operation = change.operation();
        assert_eq!(
            doc.apply_structural_change(change),
            Err(DocumentError::UnsupportedStructuralChange { operation })
        );
        assert_eq!(doc, before);
    }
}

fn formula_document(kind: FormulaKind, child: Cell) -> WorkbookDocument {
    let mut workbook = workbook_with_sheet();
    let data = workbook.sheet_mut(&sheet_id("Sheet1")).unwrap().data_mut();
    data.insert(addr("A1"), Cell::from_formula(Formula::new("=B1", kind)));
    data.insert(addr("A2"), child);
    WorkbookDocument::new(package_with_archive(), workbook, Limits::default()).unwrap()
}

#[test]
fn spill_children_cannot_be_cached_or_silently_discard_complex_formulas() {
    let id = sheet_id("Sheet1");
    let range = RangeRef::parse_a1("A1:A2").unwrap();
    let kind = FormulaKind::dynamic_array(Some(range));
    let mut doc = formula_document(
        kind,
        Cell::from_formula(Formula::new("=B2", FormulaKind::array(Some(range)))),
    );
    let before = doc.revision();
    assert!(matches!(
        doc.set_formula_cached_value(&id, addr("A2"), None),
        Err(DocumentError::SpillOwnedCell { .. })
    ));
    assert!(matches!(
        doc.set_formula_cached_value(&id, addr("A1"), None),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    for edit in [
        CellEdit::Clear,
        CellEdit::SetFormula(Formula::new("=B1", kind)),
    ] {
        assert!(matches!(
            doc.apply_spill_anchor_edit(&id, addr("A1"), edit),
            Err(DocumentError::UnsupportedEdit { .. })
        ));
    }
    assert_eq!(doc.revision(), before);
    assert!(!doc.has_committed_edits());
}

#[test]
fn spill_replacement_rolls_back_when_anchor_revision_overflows() {
    let id = sheet_id("Sheet1");
    let kind = FormulaKind::dynamic_array(Some(RangeRef::parse_a1("A1:A2").unwrap()));
    let mut doc = formula_document(kind, Cell::from_value(CellValue::Number(2.0)));
    let baseline = doc.revision();
    doc = doc.with_revision_preserving_baseline(Revision::new(u64::MAX - 1));
    assert_eq!(doc.baseline_revision(), baseline);
    assert!(matches!(
        doc.apply_spill_anchor_edit(&id, addr("A1"), CellEdit::Clear),
        Err(DocumentError::RevisionOverflow)
    ));
    assert_eq!(doc.revision(), Revision::new(u64::MAX - 1));
    assert_eq!(
        doc.workbook()
            .sheet(&id)
            .unwrap()
            .cell(addr("A2"))
            .unwrap()
            .value(),
        Some(&CellValue::Number(2.0))
    );
    assert!(!doc.has_committed_edits());
}

#[test]
fn cache_and_spill_edits_obey_document_guards() {
    use crate::document::EditProtection;
    let id = sheet_id("Sheet1");
    let mut doc = document();
    let outcome = doc
        .apply_edit(DocumentEdit::set_formula_text(id.clone(), addr("A1"), "=1"))
        .unwrap();
    assert!(outcome.is_applied());
    let before = doc.revision();
    let missing = sheet_id("Missing");
    assert!(doc.spill_ranges(&missing).is_empty());
    assert!(matches!(
        doc.set_formula_cached_value(&missing, addr("A1"), None),
        Err(DocumentError::UnknownSheet { .. })
    ));
    assert!(matches!(
        doc.apply_spill_anchor_edit(&missing, addr("A1"), CellEdit::Clear),
        Err(DocumentError::UnknownSheet { .. })
    ));
    assert!(matches!(
        doc.apply_spill_anchor_edit(&id, addr("A1"), CellEdit::Clear),
        Err(DocumentError::SharedFormulaConflict { .. })
    ));
    doc.set_edit_protection(EditProtection::Encrypted);
    assert!(matches!(
        doc.set_formula_cached_value(&id, addr("A1"), None),
        Err(DocumentError::WorkbookProtected { .. })
    ));
    let mut fidelity = FidelityReport::new();
    fidelity.add_edit_blocker("signed");
    doc = doc.with_fidelity(fidelity);
    assert!(matches!(
        doc.set_formula_cached_value(&id, addr("A1"), None),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    assert!(matches!(
        doc.apply_spill_anchor_edit(&id, addr("A1"), CellEdit::Clear),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    assert_eq!(doc.revision(), before);
}

#[test]
fn clearing_keeps_the_style_and_removing_drops_it() {
    let styled = |value| Cell::from_value(value).with_style_index(3);
    let mut workbook = workbook_with_sheet();
    let sheet = sheet_id("Sheet1");
    let data = workbook.sheet_mut(&sheet).expect("sheet").data_mut();
    let one = CellValue::Number(1.0);
    data.insert(addr("A1"), styled(one.clone()).with_metadata_cm(1));
    data.insert(
        addr("B1"),
        Cell::from_value(one.clone()).with_metadata_vm(2),
    );
    let mut doc =
        WorkbookDocument::new(package_with_archive(), workbook, Limits::default()).expect("doc");
    for (edit, outcome) in [
        (CellEdit::Clear, EditOutcome::Applied),
        (CellEdit::Clear, EditOutcome::Unchanged),
        (CellEdit::SetValue(CellValue::Empty), EditOutcome::Unchanged),
    ] {
        assert_eq!(doc.apply_a1_edit(&sheet, "A1", edit), Ok(outcome));
        assert_eq!(
            doc.cell(&sheet, addr("A1")),
            Some(&styled(CellValue::Empty))
        );
    }
    // Metadata alone describes the old value, so nothing remains to store.
    assert_eq!(
        doc.apply_a1_edit(&sheet, "B1", CellEdit::Clear),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.cell(&sheet, addr("B1")), None);
    assert_eq!(
        doc.apply_a1_edit(&sheet, "A1", CellEdit::SetValue(one.clone())),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(doc.cell(&sheet, addr("A1")), Some(&styled(one)));
    assert_eq!(
        doc.remove_cell(&sheet, addr("A1")),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(
        doc.remove_cell(&sheet, addr("A1")),
        Ok(EditOutcome::Unchanged)
    );
    assert_eq!(doc.cell(&sheet, addr("A1")), None);
    assert!(
        doc.changes()
            .get(&sheet, addr("A1"))
            .expect("change")
            .is_deletion()
    );
}

#[test]
fn spill_ownership_follows_anchor_edits_and_rollbacks() {
    let mut workbook = workbook_with_sheet();
    let sheet = sheet_id("Sheet1");
    let data = workbook.sheet_mut(&sheet).expect("sheet").data_mut();
    for (anchor, range) in [("A1", "A1:A3"), ("C1", "C1:C3")] {
        let range = RangeRef::parse_a1(range).expect("range");
        data.insert(
            addr(anchor),
            Cell::from_formula(Formula::new(
                "SEQUENCE(3)",
                FormulaKind::dynamic_array(Some(range)),
            )),
        );
    }
    let mut doc =
        WorkbookDocument::new(package_with_archive(), workbook, Limits::default()).expect("doc");
    let owner = |doc: &WorkbookDocument, cell| doc.spill_owner(&sheet, addr(cell)).map(|o| o.0);
    let before = doc.clone();
    doc.apply_spill_anchor_edit(
        &sheet,
        addr("A1"),
        CellEdit::SetFormula(Formula::normal("")),
    )
    .expect_err("empty formula");
    assert_eq!(doc, before);
    assert_eq!(owner(&doc, "A2"), Some(addr("A1")));
    doc.apply_spill_anchor_edit(&sheet, addr("A1"), CellEdit::Clear)
        .expect("clear anchor");
    assert_eq!(owner(&doc, "A2"), None);
    assert_eq!(owner(&doc, "C2"), Some(addr("C1")));
    let one = CellValue::Number(1.0);
    assert_eq!(
        doc.apply_a1_edit(&sheet, "A2", CellEdit::SetValue(one.clone())),
        Ok(EditOutcome::Applied)
    );
    assert!(matches!(
        doc.apply_a1_edit(&sheet, "C2", CellEdit::SetValue(one)),
        Err(DocumentError::SpillOwnedCell { .. })
    ));
}
