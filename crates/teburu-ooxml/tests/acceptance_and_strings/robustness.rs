use super::*;

#[test]
fn seeded_fuzz_transactional_mutations_validate_reimport_or_fail_typed() {
    let bytes = simple_workbook();
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("package");
    let mut state = 0xDEAD_BEEFu64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state
    };
    let sheet = "Sheet1";
    for iteration in 0..40 {
        let mut doc = package.clone().into_document(&limits).expect("doc");
        let sheet_id = sid(&doc, sheet);
        let before = doc.clone();
        let count = (next() % 5 + 1) as usize;
        let mut tx = doc.begin_transaction();
        for _ in 0..count {
            let row = ((next() % 40) + 1) as u32;
            let col = ((next() % 12) + 1) as u32;
            let target = CellAddr::new(row, col).expect("addr");
            match next() % 7 {
                0 => {
                    tx.set_value(&sheet_id, target, val((next() % 1000) as f64 / 3.0));
                }
                1 => {
                    let formula = format!("={}+{}*{}", target.to_a1(), next() % 9, next() % 5);
                    // Avoid self-reference for deterministic emission; parser
                    // accepts self refs, but keep formulas simple.
                    let formula = if formula.contains(&format!("={}", target.to_a1())) {
                        format!("={}+{}", next() % 7, next() % 4)
                    } else {
                        formula
                    };
                    tx.set_formula(&sheet_id, target, Formula::normal(formula));
                }
                2 => {
                    tx.clear(&sheet_id, target);
                }
                3 => {
                    tx.set_formula(
                        &sheet_id,
                        target,
                        Formula::normal("=XLOOKUP(A1,A1:A2,A1:A2)"),
                    );
                }
                4 => {
                    tx.set_computed_result(&sheet_id, target, CellValue::text("overlay"));
                }
                5 => {
                    tx.set_cached_value(&sheet_id, target, Some(val(3.0)));
                }
                _ => {
                    // Invalid operation triggers atomic rollback.
                    tx.set_value(&SheetId::derive(&[b"missing-sheet"]), target, val(1.0));
                }
            }
        }
        if let Ok(outcome) = tx.commit() {
            assert_eq!(outcome.revision, doc.revision(), "iteration {iteration}");
            let emitted = emit_document(&doc, EmitOptions::default(), &limits)
                .unwrap_or_else(|error| panic!("iteration {iteration}: emit {error}"));
            let validation = validate_bytes(&emitted.bytes, &limits);
            assert!(
                validation.is_valid(),
                "iteration {iteration}: invalid emitted bytes: {:#?}",
                validation.errors()
            );
            let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
            assert!(
                import_workbook(&reimported, &limits).is_ok(),
                "iteration {iteration}: reimport"
            );
            assert_eq!(
                emit_document(
                    &reimported.into_document(&limits).expect("doc"),
                    EmitOptions::default(),
                    &limits
                )
                .expect("reemit")
                .bytes,
                emitted.bytes,
                "iteration {iteration}: F0 idempotence"
            );
        } else {
            assert_eq!(
                doc, before,
                "iteration {iteration}: failed tx must roll back"
            );
            assert_eq!(
                emit_document(&doc, EmitOptions::default(), &limits)
                    .expect("F0")
                    .bytes,
                bytes,
                "iteration {iteration}: archive untouched"
            );
        }
    }
}

#[test]
fn seeded_fuzz_invalid_and_unsupported_operations_never_mutate_archive() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet
        .set_dynamic_array_formula("B1", "B1:B3", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_value("B2", val(2.0)).expect("B2");
    sheet
        .set_shared_formula_master("C1", 0, "C1:C2", "A1*2")
        .expect("master");
    sheet
        .set_shared_formula_member("C2", 0, Some(val(4.0)))
        .expect("member");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet_id = sid(&doc, "Sheet1");
    let valid_emitted = emit_document(&doc, EmitOptions::default(), &Limits::default())
        .expect("F0")
        .bytes;
    assert_eq!(valid_emitted, bytes);

    let invalid_ops = vec![
        DocumentEdit::set_value(SheetId::derive(&[b"missing"]), addr("A1"), val(2.0)),
        DocumentEdit::set_value(sheet_id.clone(), addr("B2"), val(9.0)),
        DocumentEdit::set_value(sheet_id.clone(), addr("B3"), val(9.0)),
        DocumentEdit::set_value(sheet_id.clone(), addr("B1"), val(9.0)),
        DocumentEdit::set_formula(sheet_id.clone(), addr("C1"), Formula::normal("1+1")),
        DocumentEdit::set_value(sheet_id.clone(), addr("C2"), val(9.0)),
        DocumentEdit::set_formula(sheet_id.clone(), addr("C2"), Formula::normal("1+1")),
        DocumentEdit::set_formula(sheet_id.clone(), addr("A2"), Formula::normal("=SUM(")),
        DocumentEdit::set_formula(
            sheet_id.clone(),
            addr("A3"),
            Formula::new("1+1", FormulaKind::array(None)),
        ),
    ];
    for (index, edit) in invalid_ops.into_iter().enumerate() {
        let before = doc.clone();
        let result = doc.apply_edit(edit.clone());
        if index == 7 {
            // Syntactically invalid formula passes core basic validation and
            // fails closed at emission before producing bytes.
            assert!(result.is_ok(), "core basic validation for index 7");
            let error = emit_document(&doc, EmitOptions::default(), &Limits::default())
                .expect_err("invalid formula emit");
            assert!(matches!(error, OoxmlError::InvalidFormula { .. }));
            // Restore via revert edit.
            doc = before.clone();
        } else {
            assert!(result.is_err(), "index {index}: expected typed failure");
            assert_eq!(doc, before, "index {index}: exact state untouched");
        }
        assert_eq!(
            emit_document(&doc, EmitOptions::default(), &Limits::default())
                .expect("F0 unchanged")
                .bytes,
            bytes,
            "index {index}: archive untouched"
        );
    }
    // Structural changes always fail typed and leave state untouched.
    let before = doc.clone();
    assert!(matches!(
        doc.apply_structural_change(teburu_core::StructuralChange::InsertRows {
            sheet: sheet_id,
            at_row: 1,
            count: 1,
        }),
        Err(DocumentError::UnsupportedStructuralChange { .. })
    ));
    assert_eq!(doc, before);
}

#[test]
fn seeded_wild_corpus_mutations_are_bounded_typed_and_never_panic() {
    let limits = Limits::default();
    let paths = [
        "opencalc/minimal.xlsx",
        "poi/StructuredReferences.xlsx",
        "poi/SampleSS.strict.xlsx",
        "calamine/shared_formulas.xlsx",
        "calamine/rich_text_shared_strings.xlsx",
        "calamine/vba.xlsm",
        "poi/WithDrawing.xlsx",
        "poi/ExcelPivotTableSample.xlsx",
        "wolfxl/pivot_cf_table.xlsx",
        "excelize/SharedStrings.xlsx",
    ];
    let mut state = 0x5EED_C0DEu64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        state
    };
    let mut checked = 0usize;
    for path in paths {
        let Some(bytes) = read_wild(path) else {
            continue;
        };
        let package = match read_package(&bytes, &limits) {
            Ok(package) => package,
            Err(error) => {
                assert!(!error.to_string().is_empty());
                continue;
            }
        };
        // Wild macros are never executed or rewritten here (parse-only).
        let Ok(mut doc) = package.clone().into_document(&limits) else {
            continue;
        };
        let baseline_bytes = emit_document(&doc, EmitOptions::default(), &limits)
            .expect("wild F0")
            .bytes;
        assert_eq!(baseline_bytes, bytes, "{path}: F0");
        if doc.fidelity().blocks_edits() {
            continue;
        }
        let Some(sheet) = doc
            .workbook()
            .sheets()
            .iter()
            .find(|sheet| sheet.kind() == teburu_core::SheetKind::Worksheet)
            .map(|sheet| sheet.id().clone())
        else {
            continue;
        };
        for _ in 0..4 {
            let row = ((next() % 80) + 1) as u32;
            let col = ((next() % 20) + 1) as u32;
            let target = CellAddr::new(row, col).expect("addr");
            let before = doc.clone();
            let result: Result<(), DocumentError> = match next() % 4 {
                0 => doc
                    .apply_edit(DocumentEdit::set_value(
                        sheet.clone(),
                        target,
                        val((next() % 100) as f64),
                    ))
                    .map(|_| ()),
                1 => doc
                    .apply_formula_text(&sheet, target, &format!("={}+1", (next() % 100) as u32))
                    .map(|_| ()),
                2 => doc
                    .apply_edit(DocumentEdit::clear(sheet.clone(), target))
                    .map(|_| ()),
                _ => doc
                    .apply_spill_anchor_edit(&sheet, target, CellEdit::Clear)
                    .map(|_| ()),
            };
            match result {
                Ok(_) => {
                    if let Ok(emitted) = emit_document(&doc, EmitOptions::default(), &limits) {
                        let report = validate_bytes(&emitted.bytes, &limits);
                        assert!(
                            report.is_valid(),
                            "{path}: emitted failed validator: {:#?}",
                            report.errors()
                        );
                        let reimported =
                            read_package(&emitted.bytes, &limits).expect("reimport wild");
                        assert_eq!(
                            reimported.emit().expect("F0 reimported"),
                            emitted.bytes,
                            "{path}"
                        );
                        checked += 1;
                    } else {
                        // Emission may fail closed for unprovable layouts; the
                        // document must remain usable/valid.
                        assert_eq!(doc.workbook().validate(), Ok(()));
                    }
                }
                Err(error) => {
                    // Failed mutation is typed and leaves state untouched.
                    assert!(!error.to_string().is_empty());
                    assert_eq!(doc, before, "{path}: failed edit mutated document");
                }
            }
        }
        // Macro-enabled wild fixtures preserve VBA bytes when present.
        if let Some(vba) = package.vba_project() {
            assert_eq!(
                doc.package().vba_project_bytes(),
                Some(vba.bytes()),
                "{path}: VBA untouched"
            );
            assert_eq!(
                sha256_hex(vba.bytes()),
                vba.metadata().sha256,
                "{path}: VBA hash stable"
            );
        }
    }
    assert!(
        checked > 0,
        "expected at least one wild seeded mutation to validate"
    );
}

#[test]
fn emit_report_changed_parts_and_cells_are_deterministically_sorted() {
    let bytes = simple_workbook();
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    let mut tx = doc.begin_transaction();
    tx.set_value(&sheet, addr("Z1"), val(1.0))
        .set_value(&sheet, addr("A5"), val(2.0))
        .set_formula(&sheet, addr("C1"), Formula::normal("=A1+1"));
    tx.commit().expect("commit");
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    let part_names: Vec<&str> = emitted
        .report
        .modified_parts
        .iter()
        .map(|part| part.part.as_str())
        .collect();
    let mut sorted_parts = part_names.clone();
    sorted_parts.sort_unstable();
    assert_eq!(part_names, sorted_parts);
    let cell_keys: Vec<(u32, u32, String)> = emitted
        .report
        .changed_cells
        .iter()
        .map(|cell| (cell.addr.row(), cell.addr.col(), cell.sheet_name.clone()))
        .collect();
    let mut sorted_cells = cell_keys.clone();
    sorted_cells.sort();
    assert_eq!(cell_keys, sorted_cells);
    assert_eq!(emitted.report.changed_cells.len(), 3);
    assert!(emitted.report.calc_metadata_updated || emitted.report.recalc_marked);
    assert!(!emitted.report.excel_acceptance_verified);
}

#[test]
fn repeated_emit_and_reimport_is_byte_stable_across_all_mutation_modes() {
    let bytes = simple_workbook();
    let package = read_package(&bytes, &Limits::default()).expect("package");
    for mode in [
        CachedValueMode::PreserveCached,
        CachedValueMode::MarkRecalc,
        CachedValueMode::WriteComputed,
    ] {
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edits([
            DocumentEdit::set_formula(
                sheet.clone(),
                addr("C1"),
                Formula::normal("=A1+A2").with_cached_value(val(3.0)),
            ),
            DocumentEdit::set_value(sheet.clone(), addr("D1"), CellValue::text("stable")),
        ])
        .expect("edits");
        let first = emit_mode(&doc, mode);
        let second = emit_mode(&doc, mode);
        assert_eq!(first, second, "{mode}: deterministic emit");
        let doc2 = read_package(&first, &Limits::default())
            .expect("reimport")
            .into_document(&Limits::default())
            .expect("doc2");
        assert_eq!(
            emit_mode(&doc2, CachedValueMode::PreserveCached),
            first,
            "{mode}"
        );
    }
}

#[test]
fn shared_formula_import_member_before_master_fixture_and_conversion() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", val(1.0)).expect("A1");
    sheet.set_value("A2", val(2.0)).expect("A2");
    sheet
        .set_shared_formula_master("B2", 0, "B1:B2", "A2*2")
        .expect("master");
    sheet
        .set_shared_formula_member("B1", 0, Some(val(0.0)))
        .expect("member");
    let bytes = builder.build().expect("build");
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet_id = sid(&doc, "Sheet1");
    let range = RangeRef::parse_a1("B1:B2").expect("range");
    for target in ["B1", "B2"] {
        assert_eq!(
            doc.cell(&sheet_id, addr(target))
                .and_then(|c| c.formula())
                .map(Formula::kind),
            Some(FormulaKind::shared(0, Some(addr("B2")), Some(range)))
        );
    }
    // B1 is above the master -> relative reference A2 shifts to A1.
    let expanded =
        teburu_ooxml::expand_shared_formula_member(&doc, &sheet_id, addr("B1"), &Limits::default())
            .expect("expand");
    assert_eq!(expanded.raw_text(), "A1*2");
    teburu_ooxml::convert_shared_formula_member(
        &mut doc,
        &sheet_id,
        addr("B1"),
        &Limits::default(),
    )
    .expect("convert");
    assert_reimport_equivalence_and_f0(
        &mut doc,
        "shared-before-master",
        CachedValueMode::MarkRecalc,
    );
}

#[test]
fn cached_date_and_error_values_survive_write_computed_roundtrip() {
    let bytes = simple_workbook();
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edits([
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("C1"),
            Formula::normal("=DATE(2024,2,29)").with_cached_value(val(45_351.5)),
        ),
        DocumentEdit::set_formula(
            sheet.clone(),
            addr("C2"),
            Formula::normal("=1/0")
                .with_cached_value(CellValue::error(teburu_core::ExcelError::Div0)),
        ),
    ])
    .expect("edits");
    let emitted = emit_document(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let reimported = import_document(
        &read_package(&emitted.bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet2 = sid(&reimported, "Sheet1");
    assert_eq!(
        reimported
            .cell(&sheet2, addr("C1"))
            .and_then(|c| c.cached_value()),
        Some(&val(45_351.5))
    );
    assert_eq!(
        reimported
            .cell(&sheet2, addr("C2"))
            .and_then(|c| c.cached_value()),
        Some(&CellValue::error(teburu_core::ExcelError::Div0))
    );
    assert_eq!(
        teburu_core::sha256_hex(&emitted.bytes),
        emitted.report.output_sha256
    );
}

#[test]
fn wild_macro_fixture_stays_parse_only_and_bytes_preserved_after_edit() {
    let Some(bytes) = read_wild("calamine/vba.xlsm") else {
        return;
    };
    let limits = Limits::default();
    let package = read_package(&bytes, &limits).expect("wild vba package");
    let Some(vba) = package.vba_project() else {
        return;
    };
    assert!(vba.metadata().cfb_container);
    let vba_before = vba.bytes().to_vec();
    let mut doc = package.clone().into_document(&limits).expect("doc");
    assert!(!doc.fidelity().blocks_edits());
    let sheet = doc
        .workbook()
        .sheets()
        .iter()
        .find(|sheet| sheet.kind() == teburu_core::SheetKind::Worksheet)
        .expect("sheet")
        .id()
        .clone();
    let _ = doc.apply_edit(DocumentEdit::set_value(
        sheet,
        addr("AA200"),
        CellValue::text("parse-only-edit"),
    ));
    if doc.has_committed_edits()
        && let Ok(emitted) = emit_document(&doc, EmitOptions::default(), &limits)
    {
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        assert_eq!(
            reimported.package().vba_project_bytes(),
            Some(vba_before.as_slice())
        );
    }
    // Never modify raw VBA bytes.
    assert_eq!(package.vba_project_bytes(), Some(vba_before.as_slice()));
}
