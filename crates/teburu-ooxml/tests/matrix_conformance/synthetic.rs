use super::*;

#[test]
fn synthetic_import_export_matrix_f0_reemit_validators_and_reimport() {
    let limits = Limits::default();
    let fixtures = synthetic_matrix_fixtures();
    assert!(fixtures.len() >= 10);
    for (name, bytes, editable) in &fixtures {
        let report = validate_bytes(bytes, &limits);
        assert!(
            report.is_valid(),
            "{name}: synthetic fixture failed own validator: {:#?}",
            report.errors()
        );
        let package = read_package(bytes, &limits)
            .unwrap_or_else(|error| panic!("{name}: read failed: {error}"));
        assert_eq!(package.emit().expect("F0 emit"), *bytes, "{name}: F0");
        let summary_before = summarize_package(&package, &limits)
            .unwrap_or_else(|error| panic!("{name}: summary failed: {error}"));
        let repeat_summary = summarize_package(&package, &limits).expect("repeat summary");
        assert_eq!(
            summary_before, repeat_summary,
            "{name}: deterministic summary"
        );
        let mut document = import_document(&package, &limits)
            .unwrap_or_else(|error| panic!("{name}: import_document failed: {error}"));
        if !editable {
            assert!(
                document.fidelity().blocks_edits(),
                "{name}: expected edit blocker"
            );
            let error = edit_first_worksheet_cell(&mut document, "AA100", CellValue::Number(123.0))
                .expect_err("signed edit blocked");
            assert!(
                matches!(error, teburu_core::DocumentError::UnsupportedEdit { .. }),
                "{name}: unexpected error: {error}"
            );
            let emitted =
                emit_document(&document, EmitOptions::default(), &limits).expect("F0 signed");
            assert_eq!(emitted.bytes, *bytes, "{name}: signed F0");
            continue;
        }
        let outcome = edit_first_worksheet_cell(&mut document, "AA100", CellValue::Number(123.0))
            .unwrap_or_else(|error| panic!("{name}: edit failed: {error}"));
        assert_eq!(outcome, EditOutcome::Applied, "{name}");
        let emitted = emit_document(&document, EmitOptions::default(), &limits)
            .unwrap_or_else(|error| panic!("{name}: emit failed: {error}"));
        assert_ne!(emitted.bytes, *bytes, "{name}: edit changed archive");
        assert!(!emitted.report.f0_byte_identical, "{name}");
        let emitted_report = validate_bytes(&emitted.bytes, &limits);
        assert!(
            emitted_report.is_valid(),
            "{name}: emitted package failed validator: {:#?}",
            emitted_report.errors()
        );
        let reimported = read_package(&emitted.bytes, &limits)
            .unwrap_or_else(|error| panic!("{name}: reimport read failed: {error}"));
        assert_eq!(
            reimported.emit().expect("F0 reimported"),
            emitted.bytes,
            "{name}: emitted bytes are valid F0 archive"
        );
        let summary_after = summarize_package(&reimported, &limits)
            .unwrap_or_else(|error| panic!("{name}: reimport summary failed: {error}"));
        let summary_diff = diff_summaries(&summary_before, &summary_after);
        let cell_changes: Vec<_> = summary_diff
            .changes
            .iter()
            .filter(|change| change.section == SummarySection::Cell)
            .collect();
        assert_eq!(cell_changes.len(), 1, "{name}: cell diff {cell_changes:?}");
        assert_eq!(cell_changes[0].key, "Sheet1!AA100", "{name}");
        assert_eq!(cell_changes[0].kind, SummaryChangeKind::Added, "{name}");
        let after_sheet = summary_after.sheet("Sheet1").expect("Sheet1 after");
        assert_eq!(
            after_sheet
                .cell(addr("AA100"))
                .and_then(|cell| cell.value.clone()),
            Some(CellValue::Number(123.0)),
            "{name}"
        );

        let allowed = [
            "xl/worksheets/sheet1.xml",
            "xl/workbook.xml",
            "xl/calcChain.xml",
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
        ];
        let hash_diff = verify_untouched_parts(package.package(), reimported.package(), &allowed)
            .unwrap_or_else(|diff| {
                panic!(
                    "{name}: unexpected untouched part changes: {:?}",
                    diff.unexpected_changes(&allowed)
                )
            });
        for unchanged in &hash_diff.unchanged {
            if !allowed.contains(&unchanged.as_str()) {
                assert!(
                    !hash_diff.changed_names().contains(unchanged),
                    "{name}: {unchanged} both unchanged and changed"
                );
            }
        }
        let changed: BTreeSet<String> = hash_diff.changed_names().into_iter().collect();
        assert!(
            changed.iter().all(|part| allowed.contains(&part.as_str())),
            "{name}: changed parts {changed:?}"
        );
        for unchanged_part in &hash_diff.unchanged {
            let before_part = package
                .package()
                .part_by_name(unchanged_part)
                .expect("before unchanged part");
            let after_part = reimported
                .package()
                .part_by_name(unchanged_part)
                .expect("after unchanged part");
            assert_eq!(
                before_part.payload(),
                after_part.payload(),
                "{name}: {unchanged_part}"
            );
            let before_meta = before_part.metadata();
            let after_meta = after_part.metadata();
            assert_eq!(
                before_meta.compression_method, after_meta.compression_method,
                "{name}: {unchanged_part} compression"
            );
            assert_eq!(
                before_meta.crc32, after_meta.crc32,
                "{name}: {unchanged_part} crc"
            );
            assert_eq!(
                before_meta.compressed_size, after_meta.compressed_size,
                "{name}: {unchanged_part} compressed size"
            );
            assert_eq!(
                before_meta.uncompressed_size, after_meta.uncompressed_size,
                "{name}: {unchanged_part} uncompressed size"
            );
            assert_eq!(
                before_meta.dos_date, after_meta.dos_date,
                "{name}: {unchanged_part} dos date"
            );
            assert_eq!(
                before_meta.dos_time, after_meta.dos_time,
                "{name}: {unchanged_part} dos time"
            );
            assert_eq!(
                before_meta.comment, after_meta.comment,
                "{name}: {unchanged_part} comment"
            );
            if *name != "zip64" {
                assert_eq!(
                    before_meta.extra, after_meta.extra,
                    "{name}: {unchanged_part} extra"
                );
            }
        }

        // Re-import semantic equivalence between edited document and emitted
        // package (only calcPr fullCalcOnLoad may differ due recalculation mark).
        let expected_summary = summarize_document(&document);
        let equivalence_diff = diff_summaries(&expected_summary, &summary_after);
        let non_calc_changes: Vec<_> = equivalence_diff
            .changes
            .iter()
            .filter(|change| change.section != SummarySection::CalcSettings)
            .collect();
        assert!(
            non_calc_changes.is_empty(),
            "{name}: re-import semantic mismatch: {non_calc_changes:#?}"
        );
    }
}

#[test]
fn unmodeled_in_sheet_features_survive_lossless_cell_edit_with_tokens_and_whitelist() {
    let bytes = rich_preservation_fixture();
    let limits = Limits::default();
    assert!(validate_bytes(&bytes, &limits).is_valid());
    let package = read_package(&bytes, &limits).expect("package");
    let before_summary = summarize_package(&package, &limits).expect("summary");
    let before_sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet part")
        .payload()
        .to_vec();
    let before_sheet_text = std::str::from_utf8(&before_sheet).expect("utf8");

    let mut document = import_document(&package, &limits).expect("document");
    assert_eq!(
        edit_first_worksheet_cell(&mut document, "A1", CellValue::Number(999.0)).expect("edit"),
        EditOutcome::Applied
    );
    let emitted = emit_document(&document, EmitOptions::default(), &limits).expect("emit");
    assert!(!emitted.report.f0_byte_identical);
    assert!(
        emitted
            .report
            .preserved_opaque_features
            .iter()
            .any(|f| f == "comments")
            && emitted
                .report
                .preserved_opaque_features
                .iter()
                .any(|f| f == "drawings")
            && emitted
                .report
                .preserved_opaque_features
                .iter()
                .any(|f| f == "charts")
            && emitted
                .report
                .preserved_opaque_features
                .iter()
                .any(|f| f == "pivot_tables")
    );

    let report = validate_bytes(&emitted.bytes, &limits);
    assert!(
        report.is_valid(),
        "emitted validation: {:#?}",
        report.errors()
    );
    let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
    let hash_diff = verify_untouched_parts(
        package.package(),
        reimported.package(),
        &["xl/worksheets/sheet1.xml"],
    )
    .expect("only sheet1.xml should change");
    assert_eq!(
        hash_diff.changed_names(),
        vec!["xl/worksheets/sheet1.xml".to_owned()]
    );
    for part in [
        "xl/comments1.xml",
        "xl/drawings/vmlDrawing1.vml",
        "xl/drawings/drawing1.xml",
        "xl/charts/chart1.xml",
        "xl/pivotTables/pivotTable1.xml",
        "xl/pivotCache/pivotCacheDefinition1.xml",
        "xl/tables/table1.xml",
        "xl/styles.xml",
        "xl/sharedStrings.xml",
        "xl/connections.xml",
        "xl/queryTables/queryTable1.xml",
        "customXml/item1.xml",
        "xl/future/opaque.bin",
    ] {
        let before = package
            .package()
            .part_by_name(part)
            .unwrap_or_else(|| panic!("missing before part {part}"));
        let after = reimported
            .package()
            .part_by_name(part)
            .unwrap_or_else(|| panic!("missing after part {part}"));
        assert_eq!(
            before.payload(),
            after.payload(),
            "{part} raw bytes changed"
        );
    }

    let after_sheet = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet after")
        .payload();
    let after_sheet_text = std::str::from_utf8(after_sheet).expect("utf8");
    for marker in [
        "<extLst>",
        "<x:futureSheet",
        "keep-me",
        "<conditionalFormatting",
        "<dataValidations",
        "<hyperlinks>",
        "<mergeCells",
        "<autoFilter",
        "<tableParts",
        "<drawing",
        "<legacyDrawing",
        "<c r=\"C1\" t=\"s\">",
        "q=\"'single'\"",
    ] {
        assert!(
            after_sheet_text.contains(marker),
            "sheet XML lost preserved marker {marker:?}"
        );
    }
    // Everything outside the edited A1 cell must be token-identical.
    let before_cell_start = before_sheet_text
        .find("<c r=\"A1\"")
        .expect("before A1 cell");
    let before_cell_end = before_cell_start
        + before_sheet_text[before_cell_start..]
            .find("</c>")
            .expect("before A1 close")
        + 4;
    let after_cell_start = after_sheet_text.find("<c r=\"A1\"").expect("after A1 cell");
    let after_cell_end = after_cell_start
        + after_sheet_text[after_cell_start..]
            .find("</c>")
            .expect("after A1 close")
        + 4;
    let whitelist = XmlChangeWhitelist::with_change(
        before_cell_start..before_cell_end,
        after_cell_start..after_cell_end,
    );
    let verified =
        verify_xml_diff(&before_sheet, after_sheet, &whitelist, &limits).expect("sheet token diff");
    assert!(
        verified.is_allowed(),
        "unexpected token changes outside A1 cell: {:?}",
        verified.unexpected_hunks
    );
    assert!(!verified.diff.is_identical());
    assert!(
        verified
            .diff
            .hunks
            .iter()
            .all(|hunk| hunk.before_span.start >= before_cell_start
                && hunk.before_span.end <= before_cell_end
                && hunk.after_span.start >= after_cell_start
                && hunk.after_span.end <= after_cell_end),
        "diff hunks escaped the whitelisted cell span"
    );

    let after_summary = summarize_package(&reimported, &limits).expect("after summary");
    let summary_diff = diff_summaries(&before_summary, &after_summary);
    assert_eq!(summary_diff.len(), 1, "{:?}", summary_diff.changes);
    assert_eq!(summary_diff.changes[0].section, SummarySection::Cell);
    assert_eq!(summary_diff.changes[0].key, "Sheet1!A1");
    assert_eq!(summary_diff.changes[0].kind, SummaryChangeKind::Changed);

    // Re-import equivalence with the edited document (no calcPr change since
    // the fixture has no formula cells).
    let document_summary = summarize_document(&document);
    assert!(diff_summaries(&document_summary, &after_summary).is_empty());
    let before_again = teburu_ooxml::emit_document(
        &import_document(&package, &limits).expect("fresh doc"),
        EmitOptions::default(),
        &limits,
    )
    .expect("fresh F0");
    assert_eq!(before_again.bytes, bytes);
}

#[test]
fn macro_and_template_content_types_and_vba_bytes_survive_edits() {
    let limits = Limits::default();
    let vba_bytes = {
        let mut bytes = teburu_ooxml::OLE_CFB_MAGIC.to_vec();
        // Include high bytes and bytes that look like XML special characters to
        // prove the OOXML layer never decodes or rewrites the binary part.
        bytes.extend_from_slice(&[0x00, 0xFF, b'<', b'&', b'>', 0x7F, 0x80, 0x01]);
        bytes.extend_from_slice(b"teburu raw macro project");
        bytes
    };
    for (kind, flavor, with_vba) in [
        (OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional, true),
        (OoxmlWorkbookKind::Xltm, NamespaceFlavor::Strict, true),
        (OoxmlWorkbookKind::Xltx, NamespaceFlavor::Strict, false),
    ] {
        let mut builder = WorkbookFixtureBuilder::new(kind, flavor);
        if with_vba {
            builder.set_vba_project(vba_bytes.clone());
        }
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(1.0))
            .expect("cell");
        let bytes = builder.build().expect("build package");
        assert!(validate_bytes(&bytes, &limits).is_valid());
        let package = read_package(&bytes, &limits).expect("read");
        assert_eq!(package.kind(), kind);
        assert_eq!(package.kind().is_macro_enabled(), kind.is_macro_enabled());
        assert_eq!(package.kind().is_template(), kind.is_template());
        assert_eq!(package.emit().expect("F0"), bytes);
        let content_types_before = package
            .package()
            .part_by_name("[Content_Types].xml")
            .expect("content types")
            .payload()
            .to_vec();
        let content_types_text =
            std::str::from_utf8(&content_types_before).expect("content types utf8");
        let expected_ct = match kind {
            OoxmlWorkbookKind::Xlsx => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLSX,
            OoxmlWorkbookKind::Xlsm => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLSM,
            OoxmlWorkbookKind::Xltx => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLTX,
            OoxmlWorkbookKind::Xltm => teburu_ooxml::CONTENT_TYPE_WORKBOOK_XLTM,
        };
        assert!(content_types_text.contains(expected_ct), "{kind}");
        let vba_sha_before = package.vba_project().map(|vba| vba.sha256().to_owned());
        if with_vba {
            let vba = package.vba_project().expect("vba present");
            assert_eq!(vba.bytes(), vba_bytes.as_slice());
            assert_eq!(vba.sha256(), sha256_hex(&vba_bytes), "{kind}: vba hash");
        } else {
            assert!(package.vba_project().is_none());
            assert!(!package.package().contains_name("xl/vbaProject.bin"));
        }

        let mut document = import_document(&package, &limits).expect("document");
        assert_eq!(
            edit_first_worksheet_cell(&mut document, "A1", CellValue::Number(2.0)).expect("edit"),
            EditOutcome::Applied
        );
        let emitted =
            emit_document(&document, EmitOptions::default(), &limits).expect("emit edited package");
        let report = validate_bytes(&emitted.bytes, &limits);
        assert!(
            report.is_valid(),
            "{kind}: emitted validation: {:#?}",
            report.errors()
        );
        if with_vba {
            assert!(emitted.report.vba_project_preserved, "{kind}");
            assert_eq!(emitted.report.vba_project_sha256, vba_sha_before, "{kind}");
        } else {
            assert!(!emitted.report.vba_project_preserved, "{kind}");
            assert!(emitted.report.vba_project_sha256.is_none(), "{kind}");
        }
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        assert_eq!(reimported.kind(), kind, "{kind}: flavor preserved");
        let content_types_after = reimported
            .package()
            .part_by_name("[Content_Types].xml")
            .expect("content types after")
            .payload();
        assert_eq!(
            content_types_after, content_types_before,
            "{kind}: content types unchanged"
        );
        if with_vba {
            let vba = reimported.vba_project().expect("vba preserved");
            assert_eq!(vba.bytes(), vba_bytes.as_slice(), "{kind}: raw vba bytes");
            assert_eq!(vba.sha256(), sha256_hex(&vba_bytes), "{kind}: raw vba hash");
            assert_eq!(
                package
                    .package()
                    .part_by_name("xl/vbaProject.bin")
                    .expect("before vba part")
                    .payload(),
                reimported
                    .package()
                    .part_by_name("xl/vbaProject.bin")
                    .expect("after vba part")
                    .payload(),
                "{kind}: raw payload equality"
            );
        }
        // Workbook relationships keep the vbaProject relationship when present.
        let rels_after = reimported
            .package()
            .part_by_name("xl/_rels/workbook.xml.rels")
            .expect("workbook rels")
            .payload();
        let rels_text = std::str::from_utf8(rels_after).expect("rels utf8");
        if with_vba {
            assert!(
                rels_text.contains("vbaProject") || rels_text.contains("vbaProject.bin"),
                "{kind}: vba relationship missing"
            );
        }
    }
}

#[test]
fn complex_formula_fixture_edit_of_unrelated_cell_preserves_formula_xml_and_reimports() {
    let limits = Limits::default();
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_value("A1", CellValue::Number(1.0)).expect("cell");
    sheet
        .set_shared_formula_master("B1", 0, "B1:B3", "A1*2")
        .expect("shared master");
    sheet
        .set_shared_formula_member("B2", 0, Some(CellValue::Number(4.0)))
        .expect("shared member");
    sheet
        .set_array_formula("C1", "C1:D2", "A1:A2+1")
        .expect("array");
    sheet
        .set_data_table_formula("E1", "E1:F2", true, true, "TABLE(1,2)")
        .expect("data table");
    sheet
        .set_dynamic_array_formula("G1", "G1:G3", "_xlfn.SEQUENCE(3)")
        .expect("dynamic");
    sheet.set_cell_metadata("G1", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &limits).expect("package");
    let before_summary = summarize_package(&package, &limits).expect("summary");
    let mut document = import_document(&package, &limits).expect("document");
    assert_eq!(
        edit_first_worksheet_cell(&mut document, "A10", CellValue::text("new"))
            .expect("edit unrelated cell"),
        EditOutcome::Applied
    );
    let emitted = emit_document(&document, EmitOptions::default(), &limits).expect("emit");
    let report = validate_bytes(&emitted.bytes, &limits);
    assert!(report.is_valid(), "{:#?}", report.errors());
    let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
    let workbook = import_workbook(&reimported, &limits).expect("import");
    let grid = workbook.sheet_at(0).expect("sheet");
    assert_eq!(
        grid.cell(addr("B1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::shared(
            0,
            Some(addr("B1")),
            Some(teburu_core::RangeRef::parse_a1("B1:B3").expect("range"))
        ))
    );
    assert_eq!(
        grid.cell(addr("C1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::array(Some(
            teburu_core::RangeRef::parse_a1("C1:D2").expect("range")
        )))
    );
    assert_eq!(
        grid.cell(addr("E1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::data_table(
            Some(teburu_core::RangeRef::parse_a1("E1:F2").expect("range")),
            true,
            true
        ))
    );
    assert_eq!(
        grid.cell(addr("G1"))
            .and_then(|cell| cell.formula())
            .map(teburu_core::Formula::kind),
        Some(teburu_core::FormulaKind::dynamic_array(Some(
            teburu_core::RangeRef::parse_a1("G1:G3").expect("range")
        )))
    );
    assert_eq!(
        grid.cell(addr("G1"))
            .and_then(teburu_core::Cell::metadata_cm),
        Some(1)
    );
    let after_summary = summarize_package(&reimported, &limits).expect("after summary");
    let diff = diff_summaries(&before_summary, &after_summary);
    let cell_changes: Vec<_> = diff
        .changes
        .iter()
        .filter(|change| change.section == SummarySection::Cell)
        .collect();
    assert_eq!(cell_changes.len(), 1);
    assert_eq!(cell_changes[0].key, "Sheet1!A10");
    let before_sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("before sheet")
        .payload();
    let after_sheet = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("after sheet")
        .payload();
    // The formula cells' exact XML substrings survive byte-for-byte.
    let before_text = std::str::from_utf8(before_sheet).expect("utf8");
    let after_text = std::str::from_utf8(after_sheet).expect("utf8");
    for formula_xml in [
        "<f t=\"shared\" ref=\"B1:B3\" si=\"0\">A1*2</f>",
        "<f t=\"shared\" si=\"0\"/>",
        "<f t=\"array\" ref=\"C1:D2\">A1:A2+1</f>",
        "<f t=\"dataTable\" ref=\"E1:F2\" dt2D=\"1\" dtr=\"1\">TABLE(1,2)</f>",
        "<f t=\"dynamic\" ref=\"G1:G3\">_xlfn.SEQUENCE(3)</f>",
    ] {
        assert!(
            before_text.contains(formula_xml),
            "fixture missing {formula_xml}"
        );
        assert!(
            after_text.contains(formula_xml),
            "emitted sheet lost formula XML {formula_xml}"
        );
    }
}
