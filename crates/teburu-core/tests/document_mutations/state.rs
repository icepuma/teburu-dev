use super::*;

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
