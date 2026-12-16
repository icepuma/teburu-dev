use super::*;

#[test]
fn wild_corpus_manifest_driven_parse_only_validator_and_f0_matrix() {
    let root = wild_root();
    assert!(root.is_dir(), "wild corpus root missing: {root:?}");
    let entries = wild_manifest_workbooks();
    assert!(
        entries.len() >= 70,
        "expected manifest-workbook entries, got {}",
        entries.len()
    );
    let limits = Limits::default();
    let mut imported = 0usize;
    let mut typed_parse_failures = 0usize;
    let mut read_failures = 0usize;
    let mut validator_failures: Vec<(String, String, Vec<&'static str>, Vec<String>)> = Vec::new();
    let mut macro_files_seen = 0usize;
    let mut adversarial_files_seen = 0usize;

    for entry in &entries {
        let path = root.join(&entry.local_path);
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("{}: read failed: {error}", entry.id));
        assert_eq!(
            bytes.len() as u64,
            entry.bytes,
            "{}: manifest size mismatch",
            entry.id
        );
        assert_eq!(
            sha256_hex(&bytes),
            entry.sha256,
            "{}: manifest hash mismatch",
            entry.id
        );
        if entry.category == "vba" || entry.local_path.ends_with(".xlsm") {
            macro_files_seen += 1;
        }
        if entry.category == "adversarial" {
            adversarial_files_seen += 1;
        }

        match read_package(&bytes, &limits) {
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{}: typed read error has empty message",
                    entry.id
                );
                let report = validate_bytes(&bytes, &limits);
                assert!(
                    !report.is_valid(),
                    "{}: read failed but validator reported valid",
                    entry.id
                );
                read_failures += 1;
            }
            Ok(package) => {
                assert_eq!(
                    package.emit().expect("F0 package emit"),
                    bytes,
                    "{}: F0 exact bytes",
                    entry.id
                );
                let report = validate_package(&package, &limits);
                match import_workbook(&package, &limits) {
                    Ok(workbook) => {
                        if !report.is_valid() {
                            validator_failures.push((
                                entry.id.clone(),
                                entry.local_path.clone(),
                                report.error_codes(),
                                report.errors().iter().map(ToString::to_string).collect(),
                            ));
                        }
                        assert_eq!(workbook.validate(), Ok(()), "{}", entry.id);
                        let repeated = import_workbook(&package, &limits).expect("repeat import");
                        assert_eq!(repeated, workbook, "{}: deterministic import", entry.id);
                        let summary = summarize_workbook(&workbook);
                        let summary_from_package =
                            summarize_package(&package, &limits).expect("summary from package");
                        assert_eq!(summary, summary_from_package, "{}", entry.id);
                        let document = import_document(&package, &limits).expect("import document");
                        assert!(document.is_f0_eligible(), "{}", entry.id);
                        let emitted = emit_document(&document, EmitOptions::default(), &limits)
                            .expect("F0 emit document");
                        assert_eq!(emitted.bytes, bytes, "{}: document F0", entry.id);
                        assert!(emitted.report.pass_through, "{}", entry.id);
                        if let Some(vba) = package.vba_project() {
                            assert_eq!(vba.sha256(), sha256_hex(vba.bytes()));
                            assert!(
                                document
                                    .fidelity()
                                    .opaque_features()
                                    .iter()
                                    .any(|feature| feature == "vba_project"),
                                "{}: vba reported preserved",
                                entry.id
                            );
                        }
                        imported += 1;
                    }
                    Err(error) => {
                        assert!(
                            !error.to_string().is_empty(),
                            "{}: typed import error has empty message",
                            entry.id
                        );
                        typed_parse_failures += 1;
                    }
                }
            }
        }
    }

    assert!(
        imported >= 50,
        "expected most wild workbooks to import; imported={imported}"
    );
    assert!(
        read_failures + typed_parse_failures > 0,
        "adversarial wild fixtures should produce typed failures"
    );
    assert!(
        macro_files_seen > 0,
        "wild macro fixtures should be covered"
    );
    assert!(
        adversarial_files_seen > 0,
        "wild adversarial fixtures should be covered"
    );
    assert!(
        validator_failures.is_empty(),
        "own validator false positives on imported wild fixtures: {validator_failures:#?}"
    );
}

#[test]
fn wild_corpus_representative_lossless_edit_and_payload_hash_matrix() {
    let root = wild_root();
    let entries = wild_manifest_workbooks();
    let limits = Limits::default();
    // Deterministic bounded subset: first sheet-bearing demo/vba packages that
    // are not adversarial and successfully import. Macros remain parse-only.
    let selected_paths = [
        "opencalc/minimal.xlsx",
        "formualizer/date1904_x15.xlsx",
        "poi/SampleSS.strict.xlsx",
        "poi/StructuredReferences.xlsx",
        "calamine/shared_formulas.xlsx",
        "calamine/vba.xlsm",
        "wolfxl/external_links_basic.xlsx",
        "ironcalc/template_invoice.xlsx",
    ];
    let mut checked = 0usize;
    let mut failed_closed = 0usize;
    for entry in &entries {
        if !selected_paths.contains(&entry.local_path.as_str()) {
            continue;
        }
        let bytes = std::fs::read(root.join(&entry.local_path)).expect("read wild subset");
        let package = read_package(&bytes, &limits).expect("selected wild package reads");
        let original_summary = summarize_package(&package, &limits).expect("summary");
        let mut document = import_document(&package, &limits).expect("document");
        if document.fidelity().blocks_edits() {
            continue;
        }
        let edit = edit_first_worksheet_cell(&mut document, "AA100", CellValue::Number(7.5));
        match edit {
            Ok(EditOutcome::Applied | EditOutcome::Unchanged) => {
                let emitted = match emit_document(&document, EmitOptions::default(), &limits) {
                    Ok(emitted) => emitted,
                    Err(OoxmlError::UnsupportedEdit { .. }) => {
                        failed_closed += 1;
                        continue;
                    }
                    Err(error) => panic!("{}: unexpected emit error: {error}", entry.id),
                };
                assert_ne!(emitted.bytes, bytes, "{}: edit changes output", entry.id);
                assert!(!emitted.report.f0_byte_identical, "{}", entry.id);
                let report = validate_bytes(&emitted.bytes, &limits);
                assert!(
                    report.is_valid(),
                    "{}: emitted wild edited package failed validator: {:#?}",
                    entry.id,
                    report.errors()
                );
                let reimported =
                    read_package(&emitted.bytes, &limits).expect("reimport edited wild");
                assert_eq!(
                    reimported.emit().expect("F0 on reimported emitted bytes"),
                    emitted.bytes,
                    "{}",
                    entry.id
                );
                let hash_diff = diff_package_parts(package.package(), reimported.package());
                let allowed = [
                    "xl/worksheets/sheet1.xml",
                    "xl/workbook.xml",
                    "xl/calcChain.xml",
                    "[Content_Types].xml",
                    "xl/_rels/workbook.xml.rels",
                ];
                let unexpected: Vec<_> = hash_diff
                    .unexpected_changes(&allowed)
                    .into_iter()
                    .filter(|change| {
                        // Some wild files use non-standard sheet part names; allow
                        // only worksheet XML parts in the sheet directory.
                        !(change.part.starts_with("xl/worksheets/")
                            && change.part.ends_with(".xml"))
                    })
                    .collect();
                assert!(
                    unexpected.is_empty(),
                    "{}: unexpected untouched part changes: {unexpected:?}",
                    entry.id
                );
                let reimported_summary =
                    summarize_package(&reimported, &limits).expect("summary reimported");
                assert!(
                    reimported_summary.sheets.len() == original_summary.sheets.len(),
                    "{}",
                    entry.id
                );
                // Verify our own token diff works on the edited worksheet and
                // that all hunks are bounded by the sheetData region (the only
                // allowed semantic edit is a new cell/dimension update).
                let changed_sheet_name = hash_diff
                    .changed_names()
                    .into_iter()
                    .find(|part| {
                        part.starts_with("xl/worksheets/")
                            && part.ends_with(".xml")
                            && !part.contains("_rels")
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "{}: edited wild package should modify one worksheet",
                            entry.id
                        )
                    });
                let original_sheet = package
                    .package()
                    .part_by_name(&changed_sheet_name)
                    .expect("original worksheet part")
                    .payload();
                let edited_sheet = reimported
                    .package()
                    .part_by_name(&changed_sheet_name)
                    .expect("edited worksheet part")
                    .payload();
                match verify_xml_diff(
                    original_sheet,
                    edited_sheet,
                    &XmlChangeWhitelist::new(),
                    &limits,
                ) {
                    Ok(diff) => {
                        // The diff is non-empty; tokenizer is lossless for unchanged bytes.
                        assert!(!diff.diff.is_identical(), "{}: sheet changed", entry.id);
                    }
                    Err(OoxmlError::DiffLimitExceeded { .. }) => {
                        // Bounded fail-closed token diff limit on large wild sheets.
                    }
                    Err(error) => panic!("{}: unexpected token diff error: {error}", entry.id),
                }
                let original_tokens = tokenize_xml(original_sheet).expect("original tokens");
                let original_reconstructed: String = original_tokens
                    .iter()
                    .map(|token| token.text.as_str())
                    .collect();
                assert_eq!(
                    original_reconstructed.as_bytes(),
                    original_sheet,
                    "{}: lossless tokenization",
                    entry.id
                );
                let tokens = tokenize_xml(edited_sheet).expect("tokens");
                let reconstructed: String =
                    tokens.iter().map(|token| token.text.as_str()).collect();
                assert_eq!(reconstructed.as_bytes(), edited_sheet, "{}", entry.id);
                checked += 1;
            }
            Err(teburu_core::DocumentError::UnsupportedEdit { .. }) => {
                failed_closed += 1;
            }
            Err(error) => panic!("{}: unexpected edit error: {error}", entry.id),
        }
    }
    assert!(
        checked + failed_closed > 0,
        "selected wild subset should be present"
    );
    assert!(
        checked > 0,
        "expected at least one wild lossless edit to pass"
    );
}
