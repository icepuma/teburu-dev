use super::*;

#[test]
fn vba_protected_marker_and_macro_template_edits_preserve_raw_bytes() {
    let vba = dummy_vba();
    for kind in [
        OoxmlWorkbookKind::Xlsm,
        OoxmlWorkbookKind::Xltm,
        OoxmlWorkbookKind::Xltx,
    ] {
        let mut builder = WorkbookFixtureBuilder::new(kind, NamespaceFlavor::Transitional);
        if kind != OoxmlWorkbookKind::Xltx {
            builder.set_vba_project(vba.clone());
            builder.enable_vba_project_signature_marker(b"signature-marker".to_vec());
        }
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", val(1.0))
            .expect("cell");
        let bytes = builder.build().expect("build");
        let package = read_package(&bytes, &Limits::default()).expect("read");
        assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        if kind != OoxmlWorkbookKind::Xltx {
            let view = doc.package().vba_project_part().expect("vba part");
            assert_eq!(view.payload(), vba.as_slice());
            let package_for_view = read_package(&bytes, &Limits::default()).expect("pkg");
            let package_view = package_for_view.vba_project().expect("view");
            assert_eq!(
                package_view.protection(),
                VbaProjectProtection::ProtectedMarker
            );
            assert!(package_view.is_protected_marker());
            assert_eq!(
                package_view.metadata().signature_parts,
                vec![teburu_core::PartName::new("xl/vbaProjectSignature.bin").expect("part")]
            );
        }
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(sheet, addr("A2"), val(2.0)))
            .expect("edit macro/template doc");
        let emitted =
            emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit edited");
        assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
        let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
        assert_eq!(reimported.kind(), kind);
        if kind != OoxmlWorkbookKind::Xltx {
            assert_eq!(
                reimported.vba_project().expect("vba").bytes(),
                vba.as_slice()
            );
            assert_eq!(
                part_payload(reimported.package(), "xl/vbaProjectSignature.bin"),
                Some(b"signature-marker".as_slice())
            );
            assert!(emitted.report.vba_project_preserved);
            assert_eq!(emitted.report.vba_project_sha256, Some(sha256_hex(&vba)));
        }
        assert_eq!(
            part_payload(reimported.package(), "[Content_Types].xml"),
            part_payload(package.package(), "[Content_Types].xml")
        );
    }
}

#[test]
fn irm_protection_marker_refuses_edits_and_preserves_f0() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_irm_protection_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("read");
    assert!(package.capabilities().has_irm_protection);
    assert!(validate_bytes(&bytes, &Limits::default()).is_valid());
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    assert_eq!(doc.edit_protection(), EditProtection::Irm);
    assert!(doc.fidelity().blocks_edits());
    let sheet = sid(&doc, "Sheet1");
    let error = doc
        .apply_edit(DocumentEdit::set_value(sheet.clone(), addr("A2"), val(2.0)))
        .expect_err("irm blocked");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    // Explicitly clearing fidelity still leaves typed protection guardrail.
    doc.set_fidelity(FidelityReport::new());
    let error = doc
        .apply_edit(DocumentEdit::set_value(sheet, addr("A2"), val(2.0)))
        .expect_err("typed protection");
    assert_eq!(
        error,
        DocumentError::WorkbookProtected {
            protection: EditProtection::Irm
        }
    );
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("F0");
    assert_eq!(emitted.bytes, bytes);
    assert_eq!(emitted.bytes, bytes);
}

#[test]
fn encrypted_ole_container_is_rejected_typed_and_protection_blocks_edits() {
    let ole = teburu_ooxml::fixtures::encrypted_ole_fixture();
    let error = read_package(&ole, &Limits::default()).expect_err("ole encrypted");
    assert!(matches!(error, OoxmlError::OleOrEncryptedContainer));
    let doc = import(&fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
    ));
    let mut protected = doc.with_edit_protection(EditProtection::Encrypted);
    let sheet = sid(&protected, "Sheet1");
    assert_eq!(
        protected.apply_edit(DocumentEdit::set_value(sheet, addr("A1"), val(2.0),)),
        Err(DocumentError::WorkbookProtected {
            protection: EditProtection::Encrypted
        })
    );
    assert!(
        protected
            .cell(&sid(&protected, "Sheet1"), addr("A1"))
            .is_some()
    );
}

#[test]
fn write_computed_rejects_shared_formula_member_conversion() {
    let bytes = shared_fixture();
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    teburu_ooxml::convert_shared_formula_member(&mut doc, &sheet, addr("B2"), &Limits::default())
        .expect("convert");
    let eligibility =
        check_write_computed_eligibility(&doc, &Limits::default()).expect("eligibility");
    assert!(!eligibility.eligible);
    assert!(
        eligibility
            .issues
            .iter()
            .any(|issue| issue.addr == addr("B2"))
    );
    let error = emit_document(
        &doc,
        EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect_err("converted shared member");
    assert!(matches!(error, OoxmlError::UnsupportedEdit { .. }));
}

#[test]
fn signed_package_explicit_opt_in_requires_clearing_both_blockers() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_signature_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let mut doc = import(&bytes);
    assert_eq!(doc.edit_protection(), EditProtection::DigitalSignature);
    assert!(doc.fidelity().blocks_edits());
    let sheet = sid(&doc, "Sheet1");
    assert!(matches!(
        doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("A1"), val(2.0))),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    // Clearing only protection still hits the fidelity blocker.
    doc.set_edit_protection(EditProtection::None);
    assert!(matches!(
        doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("A1"), val(2.0))),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    // Explicitly clearing both allows editing while preserving signature parts.
    doc.set_fidelity(FidelityReport::new());
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(sheet, addr("A1"), val(2.0))),
        Ok(EditOutcome::Applied)
    );
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
    assert!(
        reimported
            .package()
            .contains_name("_xmlsignatures/origin.sigs")
    );
    assert!(reimported.capabilities().has_signatures);
}

#[test]
fn metadata_part_and_cm_formula_attributes_survive_preserve_cached_edit() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    builder.enable_metadata_skeleton();
    let sheet_b = builder.sheet_mut(0).expect("sheet");
    sheet_b
        .set_formula_cached("A1", "_xlfn.SEQUENCE(2)", Some(val(1.0)))
        .expect("formula");
    sheet_b.set_cell_metadata("A1", Some(1), None).expect("cm");
    let bytes = builder.build().expect("build");
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let metadata_before = part_payload(package.package(), "xl/metadata.xml")
        .expect("metadata")
        .to_vec();
    let mut doc = package.into_document(&Limits::default()).expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_formula(
        sheet,
        addr("A1"),
        Formula::normal("=_xlfn.SEQUENCE(3)").with_cached_value(val(1.0)),
    ))
    .expect("edit formula preserving cm");
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    assert!(validate_bytes(&emitted.bytes, &Limits::default()).is_valid());
    let pkg = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
    assert_eq!(
        part_payload(pkg.package(), "xl/metadata.xml").expect("metadata after"),
        metadata_before.as_slice()
    );
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(
        text.contains(r#"<c r="A1" cm="1"><f>_xlfn.SEQUENCE(3)</f></c>"#),
        "{text}"
    );
}

#[test]
fn raw_untouched_formula_separators_and_whitespace_survive_unrelated_edit() {
    let bytes = fixture_with_sheet_xml(
        r#"<row r="1"><c r="A1"><f>SUM( 1 ; 2 )</f><v>3</v></c><c r="B1"><v>1</v></c></row>"#,
    );
    let mut doc = import(&bytes);
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(sheet.clone(), addr("C1"), val(5.0)))
        .expect("edit");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(
        text.contains("<f>SUM( 1 ; 2 )</f>"),
        "raw formula preserved: {text}"
    );
    // New formula in same sheet canonicalizes separators.
    doc.apply_formula_text(&sheet, addr("D1"), "=SUM( 1 ; 2 )")
        .expect("formula");
    let emitted = emit(&doc, CachedValueMode::PreserveCached);
    let pkg = read_package(&emitted, &Limits::default()).expect("pkg");
    let text =
        std::str::from_utf8(part_payload(pkg.package(), "xl/worksheets/sheet1.xml").unwrap())
            .unwrap();
    assert!(text.contains("<f>SUM( 1 ; 2 )</f>"));
    assert!(text.contains("<f>SUM(1,2)</f>"), "{text}");
}

#[test]
fn document_package_exposes_vba_metadata_without_ooxml_wrapper() {
    let vba = dummy_vba();
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(vba.clone());
    builder.enable_vba_project_signature_marker(b"sig".to_vec());
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", val(1.0))
        .expect("cell");
    let bytes = builder.build().expect("build");
    let doc = import(&bytes);
    let metadata = doc
        .package()
        .vba_project_metadata()
        .expect("vba metadata from document package");
    assert_eq!(metadata.size, vba.len());
    assert_eq!(metadata.sha256, sha256_hex(&vba));
    assert!(metadata.cfb_container);
    assert_eq!(metadata.protection, VbaProjectProtection::ProtectedMarker);
    assert_eq!(
        doc.package().vba_project_part().expect("part").payload(),
        vba.as_slice()
    );
}
