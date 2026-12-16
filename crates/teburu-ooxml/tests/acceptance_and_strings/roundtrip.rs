use super::*;

#[test]
fn reimport_idempotence_matrix_plain_value_formula_clear_and_all_cached_modes() {
    for (name, bytes, _) in category_fixtures() {
        if name != "plain" {
            continue;
        }
        for mode in [
            CachedValueMode::PreserveCached,
            CachedValueMode::MarkRecalc,
            CachedValueMode::WriteComputed,
        ] {
            let mut doc = import_document(
                &read_package(&bytes, &Limits::default()).expect("pkg"),
                &Limits::default(),
            )
            .expect("doc");
            let sheet = sid(&doc, "Sheet1");
            doc.apply_edits([
                DocumentEdit::set_value(sheet.clone(), addr("C1"), val(12.5)),
                DocumentEdit::set_formula(
                    sheet.clone(),
                    addr("C2"),
                    Formula::normal("=SUM(A1:A2)").with_cached_value(val(3.0)),
                ),
                DocumentEdit::set_formula(sheet.clone(), addr("C3"), Formula::normal("=A1*2")),
                DocumentEdit::clear(sheet.clone(), addr("A2")),
            ])
            .expect("edits");
            assert_reimport_equivalence_and_f0(&mut doc, name, mode);
        }
    }
}

#[test]
fn reimport_idempotence_matrix_all_categories_unrelated_edit_and_modes() {
    for (name, bytes, _) in category_fixtures() {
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
            doc.apply_edit(DocumentEdit::set_value(
                sheet,
                addr("AA50"),
                CellValue::text(format!("{name}-{mode}")),
            ))
            .expect("edit");
            assert_reimport_equivalence_and_f0(&mut doc, name, mode);
        }
    }
}

#[test]
fn reimport_idempotence_shared_formula_member_conversion() {
    let bytes = category_fixtures()
        .into_iter()
        .find(|(name, _, _)| *name == "shared-formulas")
        .expect("fixture")
        .1;
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    teburu_ooxml::convert_shared_formula_member(&mut doc, &sheet, addr("B2"), &Limits::default())
        .expect("convert");
    assert_reimport_equivalence_and_f0(
        &mut doc,
        "shared-formulas",
        CachedValueMode::PreserveCached,
    );
    assert_reimport_equivalence_and_f0(&mut doc, "shared-formulas", CachedValueMode::MarkRecalc);
}

#[test]
fn reimport_idempotence_dynamic_spill_anchor_edit() {
    let bytes = category_fixtures()
        .into_iter()
        .find(|(name, _, _)| *name == "dynamic-spills")
        .expect("fixture")
        .1;
    let mut doc = import_document(
        &read_package(&bytes, &Limits::default()).expect("pkg"),
        &Limits::default(),
    )
    .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    let error = doc
        .apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("D2"),
            val(99.0),
        ))
        .expect_err("spill child refused");
    assert!(matches!(error, DocumentError::SpillOwnedCell { .. }));
    doc.apply_spill_anchor_edit(&sheet, addr("D1"), CellEdit::SetValue(val(8.0)))
        .expect("anchor edit");
    assert_reimport_equivalence_and_f0(&mut doc, "dynamic", CachedValueMode::PreserveCached);
    assert_reimport_equivalence_and_f0(&mut doc, "dynamic", CachedValueMode::MarkRecalc);
}

#[test]
fn structural_acceptance_untouched_parts_and_tokens_preserved_for_all_categories() {
    for (name, bytes, _) in category_fixtures() {
        let limits = Limits::default();
        assert!(
            validate_bytes(&bytes, &limits).is_valid(),
            "{name}: source fixture valid"
        );
        let package = read_package(&bytes, &limits).expect("package");
        let mut doc = package.clone().into_document(&limits).expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(
            sheet,
            addr("AB99"),
            CellValue::text("acceptance"),
        ))
        .expect("edit");
        let emitted = emit_document(&doc, EmitOptions::default(), &limits).expect("emit");
        assert!(validate_bytes(&emitted.bytes, &limits).is_valid(), "{name}");
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        // Only worksheet/workbook/calc-chain/content-types/relationships plus
        // calculated metadata parts may change; untouched parts stay identical.
        let hash_diff = diff_package_parts(package.package(), reimported.package());
        for part_name in hash_diff.changed_names() {
            let allowed = part_name.starts_with("xl/worksheets/")
                || part_name == "xl/workbook.xml"
                || part_name == "xl/calcChain.xml"
                || part_name == "[Content_Types].xml"
                || part_name == "xl/_rels/workbook.xml.rels"
                || part_name == "xl/metadata.xml";
            assert!(allowed, "{name}: unexpected modified part {part_name:?}");
        }
        // Tokenization remains lossless for edited and untouched XML parts.
        for part in package.package().parts() {
            if !part.name().as_str().ends_with(".xml") {
                continue;
            }
            let Some(after) = reimported.package().part_by_name(part.name().as_str()) else {
                continue;
            };
            let Ok(tokens) = tokenize_xml(after.payload()) else {
                continue;
            };
            let reconstructed: String = tokens.iter().map(|token| token.text.as_str()).collect();
            assert_eq!(
                reconstructed.as_bytes(),
                after.payload(),
                "{name}: lossless tokenization {}",
                part.name()
            );
        }
        // Untouched parts helper agrees with the allowed change set.
        let allowed_names: BTreeSet<String> = hash_diff.changed_names().into_iter().collect();
        let allowed_refs: Vec<&str> = allowed_names.iter().map(String::as_str).collect();
        let _ = verify_untouched_parts(package.package(), reimported.package(), &allowed_refs)
            .unwrap_or_else(|diff| {
                panic!(
                    "{name}: unexpected untouched part changes: {:?}",
                    diff.unexpected_changes(&allowed_refs)
                )
            });
    }
}

#[test]
fn structural_acceptance_tables_names_strict_and_extension_categories_preserve_raw_parts() {
    let fixtures = category_fixtures();
    let limits = Limits::default();
    for name in [
        "tables-names",
        "strict-ooxml",
        "charts-pivots-comments-extlst",
        "unknown-extensions",
    ] {
        let bytes = fixtures
            .iter()
            .find(|(fixture_name, _, _)| *fixture_name == name)
            .expect("fixture")
            .1
            .clone();
        let package = read_package(&bytes, &limits).expect("package");
        let mut doc = package.clone().into_document(&limits).expect("doc");
        let sheet = sid(&doc, "Sheet1");
        doc.apply_edit(DocumentEdit::set_value(sheet, addr("AC101"), val(123.0)))
            .expect("edit");
        let emitted = emit_document(&doc, EmitOptions::default(), &limits).expect("emit");
        let reimported = read_package(&emitted.bytes, &limits).expect("reimport");
        let preserved_parts: Vec<String> = package
            .package()
            .parts()
            .iter()
            .filter(|part| {
                let pname = part.name().as_str();
                !pname.starts_with("xl/worksheets/")
                    && pname != "xl/workbook.xml"
                    && pname != "xl/calcChain.xml"
                    && pname != "[Content_Types].xml"
                    && pname != "xl/_rels/workbook.xml.rels"
                    && pname != "xl/metadata.xml"
                    && pname != "xl/calcChain.xml"
            })
            .map(|part| part.name().to_string())
            .collect();
        let allowed: Vec<&str> = vec![
            "xl/worksheets/sheet1.xml",
            "xl/workbook.xml",
            "xl/calcChain.xml",
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
            "xl/metadata.xml",
        ];
        let diff = verify_untouched_parts(package.package(), reimported.package(), &allowed)
            .unwrap_or_else(|diff| {
                panic!(
                    "{name}: unexpected changes {:?}",
                    diff.unexpected_changes(&allowed)
                )
            });
        for part in preserved_parts {
            assert!(
                !diff.changed_names().contains(&part),
                "{name}: preserved part {part} changed"
            );
            let before = package.package().part_by_name(&part).expect("before");
            let after = reimported.package().part_by_name(&part).expect("after");
            assert_eq!(before.payload(), after.payload(), "{name}: {part}");
        }
    }
}

#[test]
fn structural_acceptance_comments_extlst_and_unknown_markup_tokens_survive_edit() {
    let bytes = category_fixtures()
        .into_iter()
        .find(|(name, _, _)| *name == "charts-pivots-comments-extlst")
        .expect("fixture")
        .1;
    let package = read_package(&bytes, &Limits::default()).expect("package");
    let original_sheet = package
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .payload()
        .to_vec();
    let mut doc = package
        .clone()
        .into_document(&Limits::default())
        .expect("doc");
    let sheet = sid(&doc, "Sheet1");
    doc.apply_edit(DocumentEdit::set_value(sheet, addr("A1"), val(55.0)))
        .expect("edit");
    let emitted = emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
    let reimported = read_package(&emitted.bytes, &Limits::default()).expect("reimport");
    let after_sheet = reimported
        .package()
        .part_by_name("xl/worksheets/sheet1.xml")
        .expect("sheet")
        .payload();
    let before_text = std::str::from_utf8(&original_sheet).expect("utf8");
    let after_text = std::str::from_utf8(after_sheet).expect("utf8");
    for marker in [
        "<extLst>",
        "<x:keep xmlns:x=\"urn:teburu:ext\">token</x:keep>",
        "<drawing",
        "<legacyDrawing",
        "<pivot",
    ] {
        if before_text.contains(marker) || marker.starts_with("<x:keep") {
            assert!(
                after_text.contains(marker),
                "lost marker {marker}: {after_text}"
            );
        }
    }
    assert!(after_text.contains("token"));
    // Everything before A1's cell span must be byte-identical.
    let before_a1 = before_text.find("<c r=\"A1\"").expect("before A1");
    let after_a1 = after_text.find("<c r=\"A1\"").expect("after A1");
    assert_eq!(
        &before_text[..before_a1.min(after_a1)],
        &after_text[..before_a1.min(after_a1)]
    );
}

#[test]
fn structural_acceptance_transaction_and_overlay_matrix_on_synthetic_categories() {
    for (name, bytes, _) in category_fixtures() {
        let package = read_package(&bytes, &Limits::default()).expect("package");
        let mut doc = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet = sid(&doc, "Sheet1");
        let mut tx = doc.begin_transaction();
        tx.set_value(&sheet, addr("AD200"), val(4.5))
            .set_computed_result(&sheet, addr("AE200"), val(9.0));
        let outcome = tx.commit().expect("transaction");
        assert_eq!(outcome.applied, 1, "{name}");
        assert_eq!(outcome.overlays_changed, 1, "{name}");
        let emitted =
            emit_document(&doc, EmitOptions::default(), &Limits::default()).expect("emit");
        assert!(
            validate_bytes(&emitted.bytes, &Limits::default()).is_valid(),
            "{name}"
        );
        // Overlay only document emits original bytes F0.
        let mut overlay_only = package
            .clone()
            .into_document(&Limits::default())
            .expect("doc");
        let sheet2 = sid(&overlay_only, "Sheet1");
        overlay_only
            .set_overlay(&sheet2, addr("AD200"), val(1.0), OverlayKind::RuntimeInput)
            .expect("overlay");
        assert_eq!(
            emit_mode(&overlay_only, CachedValueMode::PreserveCached),
            bytes,
            "{name}"
        );
    }
}
