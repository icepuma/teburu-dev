use super::*;

#[test]
fn shared_strings_plain_rich_phonetic_fixture_import_and_raw_package_preservation() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let plain = builder.add_shared_string("plain value");
    let rich = builder.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" "),
        RichTextRun::italic("italic"),
    ]);
    let phonetic = builder.add_phonetic_shared_string("東京", "トウキョウ");
    let escaped = builder.add_shared_string("line1\nline2 & <tag>");
    builder.add_shared_string_fixture(SharedStringFixture::Plain(String::new()));
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", plain).expect("A1");
    sheet.set_shared_string("A2", rich).expect("A2");
    sheet.set_shared_string("A3", phonetic).expect("A3");
    sheet.set_shared_string("A4", escaped).expect("A4");
    sheet.set_shared_string("A5", 4).expect("empty");
    sheet
        .set_inline_rich_string(
            "B1",
            &[
                RichTextRun::styled("in", true, false),
                RichTextRun::styled("line", false, true),
            ],
        )
        .expect("B1");
    let bytes = builder.build().expect("build");
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let shared_raw = package
        .package()
        .part_by_name("xl/sharedStrings.xml")
        .expect("shared strings")
        .payload()
        .to_vec();
    let shared_text = std::str::from_utf8(&shared_raw).expect("utf8");
    assert!(shared_text.contains("<rPh"));
    assert!(shared_text.contains("トウキョウ"));
    assert!(shared_text.contains("<rPr><b/></rPr>"));
    let workbook = import_workbook(&package, &Limits::default()).expect("import");
    let sheet = workbook.sheet_at(0).expect("sheet");
    assert_eq!(
        sheet.cell(addr("A1")).and_then(|c| c.value()),
        Some(&CellValue::text("plain value"))
    );
    assert_eq!(
        sheet.cell(addr("A2")).and_then(|c| c.value()),
        Some(&CellValue::text("Bold italic"))
    );
    assert_eq!(sheet.data().phonetic(addr("A3")), Some("トウキョウ"));
    // The base text and raw XML stay intact.
    assert_eq!(
        sheet.cell(addr("A3")).and_then(|c| c.value()),
        Some(&CellValue::text("東京"))
    );
    assert_eq!(
        sheet.cell(addr("A4")).and_then(|c| c.value()),
        Some(&CellValue::text("line1\nline2 & <tag>"))
    );
    assert_eq!(
        sheet.cell(addr("A5")).and_then(|c| c.value()),
        Some(&CellValue::text(""))
    );
    assert_eq!(
        sheet.cell(addr("B1")).and_then(|c| c.value()),
        Some(&CellValue::text("inline"))
    );

    // Editing an unrelated cell leaves sharedStrings.xml byte-identical.
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet_id = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(sheet_id, addr("Z10"), val(10.0)))
        .expect("edit");
    let emitted = emit_mode(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(
        reimported
            .package()
            .part_by_name("xl/sharedStrings.xml")
            .expect("shared after")
            .payload(),
        shared_raw.as_slice()
    );
}

#[test]
fn shared_strings_cells_edited_to_new_strings_use_inline_and_never_rewrite_dictionary() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let shared = builder.add_shared_string("old shared");
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_shared_string("A1", shared)
        .expect("A1");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let original_shared = package
        .package()
        .part_by_name("xl/sharedStrings.xml")
        .expect("shared")
        .payload()
        .to_vec();
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edits([
        DocumentEdit::set_value(sheet.clone(), addr("A1"), CellValue::text("new & string")),
        DocumentEdit::set_value(sheet.clone(), addr("B1"), CellValue::text(" spaced ")),
        DocumentEdit::set_value(sheet.clone(), addr("C2"), CellValue::text("")),
    ])
    .expect("edits");
    let emitted = emit_mode(&doc, CachedValueMode::PreserveCached);
    assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(
        reimported
            .package()
            .part_by_name("xl/sharedStrings.xml")
            .expect("shared")
            .payload(),
        original_shared.as_slice()
    );
    let sheet_text = std::str::from_utf8(
        reimported
            .package()
            .part_by_name("xl/worksheets/sheet1.xml")
            .expect("sheet")
            .payload(),
    )
    .expect("utf8");
    assert!(
        sheet_text.contains(r#"t="inlineStr"><is><t>new &amp; string</t></is>"#),
        "{sheet_text}"
    );
    assert!(
        sheet_text.contains(r#"<t xml:space="preserve"> spaced </t>"#),
        "{sheet_text}"
    );
    let imported = import_workbook(&reimported, &Limits::default()).expect("import");
    let grid = imported.sheet_at(0).expect("sheet");
    assert_eq!(
        grid.cell(addr("A1")).and_then(|c| c.value()),
        Some(&CellValue::text("new & string"))
    );
    assert_eq!(
        grid.cell(addr("B1")).and_then(|c| c.value()),
        Some(&CellValue::text(" spaced "))
    );
    assert_eq!(
        grid.cell(addr("C2")).and_then(|c| c.value()),
        Some(&CellValue::text(""))
    );
}

#[test]
fn shared_strings_fixture_rich_runs_preserved_when_editing_other_cells_in_all_modes() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let rich = builder.add_rich_shared_string(&[
        RichTextRun::bold("Bold"),
        RichTextRun::plain(" "),
        RichTextRun::italic("Italic"),
    ]);
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_shared_string("A1", rich)
        .expect("A1");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let shared_before = package
        .package()
        .part_by_name("xl/sharedStrings.xml")
        .expect("shared")
        .payload()
        .to_vec();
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
        doc.apply_edit(DocumentEdit::set_value(
            sheet,
            addr("B2"),
            CellValue::text("new"),
        ))
        .expect("edit");
        let emitted = emit_mode(&doc, mode);
        assert!(validate_bytes(&emitted, &Limits::default()).is_valid());
        let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
        assert_eq!(
            reimported
                .package()
                .part_by_name("xl/sharedStrings.xml")
                .expect("shared")
                .payload(),
            shared_before.as_slice(),
            "{mode}"
        );
    }
}

#[test]
fn shared_strings_out_of_range_and_malformed_remain_typed_with_fixture_builder() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let index = builder.add_shared_string("only");
    let sheet = builder.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", index).expect("valid");
    let bytes = builder.build().expect("build");
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let imported = import_workbook(&package, &Limits::default()).expect("import");
    assert_eq!(
        imported
            .sheet_at(0)
            .and_then(|s| s.cell(addr("A1")))
            .and_then(|c| c.value()),
        Some(&CellValue::text("only"))
    );
    let mut bad =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let index = bad.add_shared_string("only");
    let sheet = bad.sheet_mut(0).expect("sheet");
    sheet.set_shared_string("A1", index).expect("valid");
    sheet
        .set_shared_string("A2", 99)
        .expect("builder stores index");
    let error = bad.build().expect_err("out of range index fails build");
    assert!(matches!(error, OoxmlError::InvalidSharedStrings { .. }));
}
