//! Integration tests for the semantic workbook, sparse sheet, package, and
//! workbook-document models exposed through the public `teburu_core` API.

use teburu_core::{
    CONTENT_TYPES_PART_NAME, CalcMode, CalcSettings, Cell, CellAddr, CellEdit, CellOverlay,
    CellValue, ChangeSet, CompressionMethod, DefinedName, DefinedNameScope, Diagnostic,
    DiagnosticCategory, DiagnosticLocation, DocumentEdit, DocumentError, EditOutcome,
    EmissionReadiness, ExternalBookRef, ExternalLink, FidelityReport, Formula, FormulaKind, Limits,
    OverlayKind, Package, PackageError, PackagePart, PartName, PartNameError, PartRole,
    ROOT_RELATIONSHIPS_PART_NAME, RangeRef, Revision, Sheet, SheetData, SheetId, SheetKind,
    SheetName, SheetVisibility, StructuralChange, Table, TableColumn, VBA_PROJECT_PART_NAME,
    Workbook, WorkbookCapabilities, WorkbookDocument, WorkbookError, WorkbookId, WorkbookMetadata,
    ZipEntryMetadata,
};

fn workbook_id() -> WorkbookId {
    WorkbookId::derive(&[b"integration-model"])
}

fn sheet_id(name: &str) -> SheetId {
    SheetId::derive_for_workbook(&workbook_id(), name)
}

fn sheet(name: &str) -> Sheet {
    Sheet::new(
        sheet_id(name),
        SheetName::new(name).expect("sheet name"),
        SheetKind::Worksheet,
    )
}

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("cell address")
}

fn part_name(name: &str) -> PartName {
    PartName::new(name).expect("part name")
}

fn package() -> Package {
    Package::from_parts(
        vec![
            PackagePart::new(part_name(CONTENT_TYPES_PART_NAME), b"<Types/>".to_vec())
                .with_role(PartRole::ContentTypes)
                .with_content_type("application/xml"),
            PackagePart::new(part_name(ROOT_RELATIONSHIPS_PART_NAME), b"<Rels/>".to_vec())
                .with_role(PartRole::Relationships),
            PackagePart::new(part_name("xl/workbook.xml"), b"<workbook/>".to_vec())
                .with_role(PartRole::Workbook),
        ],
        Some(b"original-archive-bytes".to_vec()),
    )
    .expect("package")
}

fn workbook() -> Workbook {
    let mut workbook = Workbook::new(workbook_id())
        .with_metadata(
            WorkbookMetadata::new()
                .with_title("Integration")
                .with_creator("Tests"),
        )
        .with_calc_settings(
            CalcSettings::new()
                .with_mode(CalcMode::Automatic)
                .with_full_calc_on_load(true),
        );
    workbook.add_sheet(sheet("Sheet1")).expect("add Sheet1");
    workbook
}

fn document() -> WorkbookDocument {
    WorkbookDocument::new(package(), workbook(), Limits::default()).expect("document")
}

#[test]
fn sparse_sheet_storage_is_deterministic_and_tracks_bounds() {
    let mut data = SheetData::new();
    let entries = [
        (
            "C3",
            Cell::from_value(CellValue::number(3.0).expect("finite")),
        ),
        ("A1", Cell::from_value(CellValue::text("start"))),
        ("B2", Cell::from_formula(Formula::normal("A1"))),
        ("XFD1048576", Cell::from_value(CellValue::boolean(true))),
    ];
    for (a1, cell) in entries {
        let _ = data.insert(addr(a1), cell);
    }
    assert_eq!(data.len(), 4);
    assert!(!data.is_empty());
    let row_major: Vec<String> = data.iter().map(|(a, _)| a.to_a1()).collect();
    assert_eq!(row_major, ["A1", "B2", "C3", "XFD1048576"]);
    let used = data.used_range().expect("used range");
    assert_eq!(used.to_string(), "A1:XFD1048576");
    assert_eq!(used.top_left(), addr("A1"));
    assert_eq!(used.bottom_right(), addr("XFD1048576"));
    assert!(data.contains_key(addr("C3")));
    assert!(data.get(addr("D4")).is_none());
    assert!(data.memory_estimate_bytes() < 8192);

    let in_range: Vec<String> = data
        .iter_range(RangeRef::parse_a1("A1:C3").expect("range"))
        .map(|(a, _)| a.to_a1())
        .collect();
    assert_eq!(in_range, ["A1", "B2", "C3"]);

    let removed = data.remove(addr("XFD1048576")).expect("removed");
    assert_eq!(removed.value(), Some(&CellValue::boolean(true)));
    assert_eq!(data.used_range().expect("range").to_string(), "A1:C3");
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn formula_kinds_and_raw_text_survive_sheet_storage() {
    let range = RangeRef::parse_a1("B1:B3").expect("range");
    let cases = [
        (
            Formula::normal("=SUM(A1:A3)")
                .with_cached_value(CellValue::number(6.0).expect("finite")),
            "normal",
        ),
        (
            Formula::new(
                "A1*2",
                FormulaKind::shared(7, Some(addr("B1")), Some(range)),
            ),
            "shared",
        ),
        (
            Formula::new("{1,2;3,4}", FormulaKind::array(Some(range))),
            "array",
        ),
        (
            Formula::new(
                "TABLE(C1,D1)",
                FormulaKind::data_table(Some(range), true, true),
            ),
            "data_table",
        ),
        (
            Formula::new("SEQUENCE(3)", FormulaKind::dynamic_array(Some(range))),
            "dynamic_array",
        ),
    ];
    let mut data = SheetData::new();
    for (index, (formula, _)) in cases.iter().enumerate() {
        let a1 = format!("A{}", index + 1);
        let _ = data.insert(
            addr(&a1),
            Cell::from_formula(formula.clone()).with_style_index(index as u32),
        );
    }
    for (index, (formula, kind_name)) in cases.iter().enumerate() {
        let a1 = format!("A{}", index + 1);
        let cell = data.get(addr(&a1)).expect("cell");
        let stored = cell.formula().expect("formula");
        assert_eq!(stored, formula);
        assert_eq!(stored.raw_text(), formula.raw_text());
        assert_eq!(stored.kind().name(), *kind_name);
        assert_eq!(cell.style_index(), Some(index as u32));
        assert_eq!(cell.cached_value(), formula.cached_value());
    }
}

#[test]
fn workbook_orders_sheets_and_rejects_case_insensitive_duplicates() {
    let mut workbook = workbook();
    workbook.add_sheet(sheet("Data")).expect("add Data");
    workbook.insert_sheet(1, sheet("Middle")).expect("insert");
    let names: Vec<&str> = workbook
        .sheets()
        .iter()
        .map(|s| s.name().as_str())
        .collect();
    assert_eq!(names, ["Sheet1", "Middle", "Data"]);
    assert_eq!(
        workbook.sheet_by_name("middle").expect("lookup").id(),
        &sheet_id("Middle")
    );
    assert_eq!(workbook.sheet_index(&sheet_id("Data")), Some(2));

    let duplicate_id = Sheet::new(
        sheet_id("Data"),
        SheetName::new("Other").expect("name"),
        SheetKind::Worksheet,
    );
    assert_eq!(
        workbook.add_sheet(duplicate_id),
        Err(WorkbookError::DuplicateSheetId {
            sheet: sheet_id("Data")
        })
    );
    let duplicate_name = Sheet::new(
        SheetId::derive(&[b"other-id"]),
        SheetName::new("DATA").expect("name"),
        SheetKind::Worksheet,
    );
    assert_eq!(
        workbook.add_sheet(duplicate_name),
        Err(WorkbookError::DuplicateSheetName {
            name: "DATA".to_owned()
        })
    );
    assert_eq!(workbook.validate(), Ok(()));
}

#[test]
fn workbook_models_names_tables_and_external_links() {
    let mut workbook = workbook();
    let scope = DefinedNameScope::Sheet(sheet_id("Sheet1"));
    let local = DefinedName::new("Rate", scope.clone(), "Sheet1!$B$1")
        .expect("name")
        .with_hidden(true)
        .with_comment("local rate");
    workbook.add_defined_name(local).expect("add name");
    let global = DefinedName::new("TaxRate", DefinedNameScope::Workbook, "Sheet1!$B$2")
        .expect("name")
        .with_builtin(false);
    workbook.add_defined_name(global).expect("add global");
    assert_eq!(
        workbook
            .defined_name(&scope, "rate")
            .expect("local")
            .comment(),
        Some("local rate")
    );
    assert!(
        workbook
            .defined_name(&DefinedNameScope::Workbook, "RATE")
            .is_none()
    );

    let table_range = RangeRef::parse_a1("D1:E4").expect("range");
    let columns = vec![
        TableColumn::new(1, "Item").expect("column"),
        TableColumn::new(2, "Amount")
            .expect("column")
            .with_calculated_column_formula(Formula::normal("SUM([@Item])"))
            .with_totals_row_function("sum"),
    ];
    let table = Table::new(3, "Ledger", sheet_id("Sheet1"), table_range, columns)
        .expect("table")
        .with_totals_row(true);
    workbook.add_table(table).expect("add table");
    let stored = workbook.table_by_name("ledger").expect("table lookup");
    assert!(stored.has_header_row());
    assert!(stored.has_totals_row());
    assert_eq!(
        stored
            .column("amount")
            .expect("column")
            .calculated_column_formula()
            .expect("formula")
            .raw_text(),
        "SUM([@Item])"
    );

    let link = ExternalLink::new(
        1,
        ExternalBookRef::new("https://example.invalid/rates.xlsx")
            .expect("book")
            .with_relationship_id("rId9")
            .with_sheet_names(["Rates"]),
    )
    .expect("link");
    workbook.add_external_link(link).expect("add link");
    assert_eq!(workbook.external_links()[0].index(), 1);
    assert_eq!(workbook.external_links()[0].book().sheet_names(), ["Rates"]);
    assert_eq!(workbook.validate(), Ok(()));
    assert_eq!(workbook.id(), &workbook_id());
}

#[test]
fn workbook_validation_covers_tables_calc_settings_and_names() {
    let mut workbook = workbook();
    workbook
        .add_sheet(sheet("Hidden").with_visibility(SheetVisibility::VeryHidden))
        .expect("add hidden");
    assert_eq!(workbook.validate(), Ok(()));

    workbook.set_calc_settings(CalcSettings::new().with_iterate_delta(-0.5));
    assert!(matches!(
        workbook.validate(),
        Err(WorkbookError::InvalidCalcSettings { .. })
    ));
    workbook.set_calc_settings(CalcSettings::new().with_iterate(true));
    assert_eq!(workbook.validate(), Ok(()));

    let range = RangeRef::parse_a1("A1:B2").expect("range");
    let columns = vec![
        TableColumn::new(1, "A").expect("column"),
        TableColumn::new(2, "B").expect("column"),
    ];
    let table = Table::new(7, "T", sheet_id("Sheet1"), range, columns).expect("table");
    workbook.add_table(table).expect("add table");
    let conflicting =
        DefinedName::new("t", DefinedNameScope::Workbook, "Sheet1!$A$1").expect("name text");
    assert!(matches!(
        workbook.add_defined_name(conflicting),
        Err(WorkbookError::InvalidDefinedName { .. })
    ));
    assert_eq!(workbook.validate(), Ok(()));

    let bad_table = Table::new(8, "T2", sheet_id("Sheet1"), range, Vec::new());
    assert!(matches!(bad_table, Err(WorkbookError::InvalidTable { .. })));
}

#[test]
fn package_part_name_policy_normalizes_and_rejects_unsafe_names() {
    let normalized = PartName::new("/xl/worksheets/sheet1.xml").expect("normalized");
    assert_eq!(normalized.as_str(), "xl/worksheets/sheet1.xml");
    assert_eq!(normalized.opc_name(), "/xl/worksheets/sheet1.xml");
    assert_eq!(
        normalized,
        PartName::new("xl/worksheets/sheet1.xml").expect("plain")
    );

    let rejected = [
        ("", PartNameError::Empty),
        ("/", PartNameError::Empty),
        ("//xl/a.xml", PartNameError::MultipleLeadingSlashes),
        ("xl/a.xml/", PartNameError::TrailingSlash),
        ("xl//a.xml", PartNameError::EmptySegment),
        ("../a.xml", PartNameError::Traversal),
        ("xl/./a.xml", PartNameError::Traversal),
        ("xl/%2e%2e/a.xml", PartNameError::Traversal),
        ("xl\\a.xml", PartNameError::Backslash),
        ("C:/temp/a.xml", PartNameError::Colon),
        ("http://example.invalid/a.xml", PartNameError::Colon),
        ("xl/a b.xml", PartNameError::ForbiddenCharacter(' ')),
    ];
    for (input, expected) in rejected {
        assert_eq!(PartName::new(input), Err(expected), "input {input:?}");
    }
}

#[test]
fn package_lifecycle_preserves_original_archive_and_dirty_tracking() {
    let mut package = package();
    assert!(package.is_pristine());
    assert_eq!(
        package.original_archive(),
        Some(b"original-archive-bytes".as_slice())
    );
    let order: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
    assert_eq!(
        order,
        [
            CONTENT_TYPES_PART_NAME,
            ROOT_RELATIONSHIPS_PART_NAME,
            "xl/workbook.xml"
        ]
    );

    // Identical replacement is a no-op.
    let identical = PackagePart::new(part_name("xl/workbook.xml"), b"<workbook/>".to_vec())
        .with_role(PartRole::Workbook);
    assert_eq!(package.replace_part(identical), Ok(None));
    assert!(package.is_pristine());

    // Changed replacement marks part/package dirty while preserving order.
    let replacement = PackagePart::new(
        part_name("xl/workbook.xml"),
        b"<workbook v=\"2\"/>".to_vec(),
    )
    .with_role(PartRole::Workbook);
    let previous = package
        .replace_part(replacement)
        .expect("replace")
        .expect("previous part");
    assert_eq!(previous.payload(), b"<workbook/>");
    assert!(package.is_dirty());
    assert!(!package.is_pristine());
    assert_eq!(
        package.original_archive(),
        Some(b"original-archive-bytes".as_slice())
    );
    assert_eq!(package.dirty_parts().count(), 1);
    assert_eq!(
        package.dirty_parts().next().expect("dirty").name().as_str(),
        "xl/workbook.xml"
    );

    package
        .insert_part(PackagePart::new(
            part_name("xl/styles.xml"),
            b"<styleSheet/>".to_vec(),
        ))
        .expect("insert");
    assert!(package.contains_name("xl/styles.xml"));
    assert_eq!(
        package.insert_part(PackagePart::new(part_name("xl/Styles.xml"), b"x".to_vec())),
        Err(PackageError::CaseConflict {
            existing: part_name("xl/styles.xml"),
            incoming: part_name("xl/Styles.xml"),
        })
    );
    let removed = package
        .remove_part(&part_name("xl/styles.xml"))
        .expect("remove");
    assert_eq!(removed.payload(), b"<styleSheet/>");
    assert_eq!(package.removed_parts(), &[part_name("xl/styles.xml")]);
    assert!(!package.contains_name("xl/styles.xml"));
}

#[test]
fn package_helpers_expose_raw_vba_content_types_and_relationships() {
    let mut parts = package().parts().to_vec();
    let metadata = ZipEntryMetadata {
        crc32: 0x1234_5678,
        compressed_size: 20,
        uncompressed_size: 40,
        compression_method: CompressionMethod::Deflated,
        dos_time: 1,
        dos_date: 2,
        flags: 0,
        comment: Some(b"vba".to_vec()),
        extra: None,
    };
    parts.push(
        PackagePart::new(
            part_name(VBA_PROJECT_PART_NAME),
            b"\xd0\xcf\x11\xe0raw-vba".to_vec(),
        )
        .with_metadata(metadata),
    );
    let package = Package::from_parts(parts, Some(b"archive".to_vec())).expect("package");
    assert_eq!(
        package.vba_project_bytes(),
        Some(b"\xd0\xcf\x11\xe0raw-vba".as_slice())
    );
    let vba = package.vba_project_part().expect("vba part");
    assert_eq!(
        vba.metadata().compression_method,
        CompressionMethod::Deflated
    );
    assert_eq!(vba.metadata().comment.as_deref(), Some(b"vba".as_slice()));
    // Read-only accessor returns borrowed bytes; the backing part remains intact.
    assert_eq!(package.vba_project_part().expect("vba").payload().len(), 11);
    assert_eq!(package.content_types_bytes(), Some(b"<Types/>".as_slice()));
    assert_eq!(
        package.root_relationships_bytes(),
        Some(b"<Rels/>".as_slice())
    );
    assert_eq!(
        package.content_type_for(&part_name(CONTENT_TYPES_PART_NAME)),
        Some("application/xml")
    );
    assert_eq!(
        package.content_type_for(&part_name("xl/workbook.xml")),
        None
    );
}

#[test]
fn document_f0_eligibility_revision_and_noop_semantics() {
    let mut document = document();
    assert!(document.is_pristine());
    assert!(document.is_f0_eligible());
    assert_eq!(
        document.emission_readiness(),
        EmissionReadiness::PassThrough
    );
    assert_eq!(document.revision(), Revision::ZERO);
    let sheet = sheet_id("Sheet1");

    let edit = DocumentEdit::set_value(
        sheet.clone(),
        addr("A1"),
        CellValue::number(42.0).expect("finite"),
    );
    assert_eq!(document.apply_edit(edit.clone()), Ok(EditOutcome::Applied));
    assert_eq!(document.revision(), Revision::new(1));
    assert_eq!(document.emission_readiness(), EmissionReadiness::Modified);
    assert!(!document.is_f0_eligible());

    // Identical content is a no-op.
    assert_eq!(document.apply_edit(edit), Ok(EditOutcome::Unchanged));
    assert_eq!(document.revision(), Revision::new(1));
    assert_eq!(document.changes().len(), 1);

    // Clear returns cell to baseline absence but revision still advanced.
    assert_eq!(
        document.apply_a1_edit(&sheet, "A1", CellEdit::Clear),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(document.revision(), Revision::new(2));
    assert!(document.changes().is_empty());
    assert!(!document.is_pristine());
    assert!(document.is_dirty());
    assert_eq!(document.emission_readiness(), EmissionReadiness::Modified);
}

#[test]
fn document_tracks_baseline_changes_and_dirty_sheets_in_tab_order() {
    let mut workbook = workbook();
    workbook.add_sheet(sheet("Second")).expect("add second");
    let data = workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut();
    let _ = data.set_value(addr("A1"), CellValue::number(1.0).expect("finite"));
    let mut document =
        WorkbookDocument::new(package(), workbook, Limits::default()).expect("document");
    let second = sheet_id("Second");
    let first = sheet_id("Sheet1");

    assert_eq!(
        document.apply_edit(DocumentEdit::set_value(
            second.clone(),
            addr("B2"),
            CellValue::text("later sheet")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(
        document.apply_edit(DocumentEdit::set_value(
            first.clone(),
            addr("A1"),
            CellValue::number(2.0).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    let dirty_sheets: Vec<&SheetId> = document.dirty_sheets();
    assert_eq!(dirty_sheets, vec![&first, &second]);
    let mut sorted_sheets = vec![first.clone(), second.clone()];
    sorted_sheets.sort();
    assert_eq!(document.changes().dirty_sheets(), sorted_sheets);

    let mut entries: Vec<(SheetId, CellAddr)> = document
        .changes()
        .iter()
        .map(|change| (change.sheet().clone(), change.addr()))
        .collect();
    entries.sort();
    let mut expected_entries = vec![(first.clone(), addr("A1")), (second.clone(), addr("B2"))];
    expected_entries.sort();
    assert_eq!(entries, expected_entries);
    let changed = document
        .changes()
        .get(&first, addr("A1"))
        .expect("A1 change");
    assert_eq!(
        changed.baseline().and_then(Cell::value),
        Some(&CellValue::number(1.0).expect("finite"))
    );
    assert_eq!(
        changed.current().and_then(Cell::value),
        Some(&CellValue::number(2.0).expect("finite"))
    );

    // Reverting first sheet leaves only second sheet dirty.
    assert_eq!(
        document.apply_edit(DocumentEdit::set_value(
            first.clone(),
            addr("A1"),
            CellValue::number(1.0).expect("finite")
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(document.dirty_sheets(), vec![&second]);
    assert_eq!(document.changes().len(), 1);
    assert_eq!(document.revision(), Revision::new(3));
}

#[test]
fn document_batch_edits_roll_back_atomically_and_respect_limits() {
    let mut document =
        WorkbookDocument::new(package(), workbook(), Limits::default().with_max_cells(2))
            .expect("document");
    let sheet = sheet_id("Sheet1");
    let outcome = document
        .apply_edits([
            DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.0).expect("finite"),
            ),
            DocumentEdit::set_formula(sheet.clone(), addr("B1"), Formula::normal("A1+1")),
            DocumentEdit::set_value(
                sheet.clone(),
                addr("B1"),
                CellValue::number(2.0).expect("finite"),
            ),
        ])
        .expect("batch");
    assert_eq!(outcome.applied, 3);
    assert_eq!(outcome.unchanged, 0);
    assert_eq!(outcome.revision, Revision::new(3));
    assert_eq!(document.sheet(&sheet).expect("sheet").cell_count(), 2);

    // Adding a third cell exceeds max_cells; the whole batch rolls back.
    let before = document.clone();
    let error = document
        .apply_edits([
            DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(9.0).expect("finite"),
            ),
            DocumentEdit::set_value(
                sheet.clone(),
                addr("C1"),
                CellValue::number(3.0).expect("finite"),
            ),
        ])
        .expect_err("batch over limit");
    assert_eq!(
        error,
        DocumentError::ResourceLimitExceeded {
            limit: "max_cells",
            actual: 3,
            maximum: 2,
        }
    );
    assert_eq!(document, before);
}

#[test]
fn document_rejects_unknown_sheet_out_of_bounds_and_structural_changes() {
    let mut document = document();
    let before = document.clone();
    let sheet = sheet_id("Sheet1");

    assert_eq!(
        document.apply_edit(DocumentEdit::clear(
            SheetId::derive(&[b"missing"]),
            addr("A1")
        )),
        Err(DocumentError::UnknownSheet {
            sheet: SheetId::derive(&[b"missing"])
        })
    );
    assert!(matches!(
        document.apply_a1_edit(
            &sheet,
            "A1048577",
            CellEdit::SetValue(CellValue::boolean(true))
        ),
        Err(DocumentError::InvalidCellAddress { .. })
    ));
    assert!(matches!(
        document.apply_a1_edit(&sheet, "XFE1", CellEdit::SetValue(CellValue::boolean(true))),
        Err(DocumentError::InvalidCellAddress { .. })
    ));
    assert_eq!(
        document.apply_structural_change(StructuralChange::RenameSheet {
            sheet: sheet.clone(),
            new_name: "Renamed".to_owned(),
        }),
        Err(DocumentError::UnsupportedStructuralChange {
            operation: "rename_sheet"
        })
    );
    assert_eq!(
        document.apply_structural_change(StructuralChange::InsertColumns {
            sheet,
            at_col: 1,
            count: 2,
        }),
        Err(DocumentError::UnsupportedStructuralChange {
            operation: "insert_columns"
        })
    );
    assert_eq!(document, before);
}

#[test]
fn document_complex_formula_edits_fail_closed_and_normal_formulas_edit() {
    let mut workbook = workbook();
    let data = workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut();
    let range = RangeRef::parse_a1("A1:A2").expect("range");
    let _ = data.insert(
        addr("A1"),
        Cell::from_formula(Formula::new(
            "B1*2",
            FormulaKind::shared(1, Some(addr("A1")), Some(range)),
        )),
    );
    let _ = data.insert(
        addr("B1"),
        Cell::from_value(CellValue::number(2.0).expect("finite")),
    );
    let mut document =
        WorkbookDocument::new(package(), workbook, Limits::default()).expect("document");
    let sheet = sheet_id("Sheet1");
    let shared_before = document.cell(&sheet, addr("A1")).cloned();
    let error = document
        .apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::number(5.0).expect("finite"),
        ))
        .expect_err("complex formula edit must fail closed");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    assert!(error.to_string().contains("shared"));
    assert_eq!(document.revision(), Revision::ZERO);
    assert_eq!(document.cell(&sheet, addr("A1")).cloned(), shared_before);

    // Normal formula cells are editable.
    assert_eq!(
        document.apply_edit(DocumentEdit::set_formula(
            sheet.clone(),
            addr("B1"),
            Formula::normal("SUM(A1:A2)")
                .with_cached_value(CellValue::number(4.0).expect("finite"))
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(document.revision(), Revision::new(1));
}

#[test]
fn document_overlays_are_distinct_from_committed_edits() {
    let mut document = document();
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        document.set_overlay(
            &sheet,
            addr("A1"),
            CellValue::number(10.0).expect("finite"),
            OverlayKind::RuntimeInput,
        ),
        Ok(true)
    );
    assert_eq!(
        document.set_overlay(
            &sheet,
            addr("A1"),
            CellValue::number(10.0).expect("finite"),
            OverlayKind::RuntimeInput,
        ),
        Ok(false)
    );
    assert_eq!(
        document.set_overlay(
            &sheet,
            addr("A1"),
            CellValue::number(11.0).expect("finite"),
            OverlayKind::CalculationResult,
        ),
        Ok(true)
    );
    assert_eq!(document.revision(), Revision::ZERO);
    assert!(document.changes().is_empty());
    assert!(document.has_overlays());
    assert!(!document.is_f0_eligible());
    assert_eq!(document.emission_readiness(), EmissionReadiness::Modified);
    assert!(document.cell(&sheet, addr("A1")).is_none());
    let overlay = document.overlay(&sheet, addr("A1")).expect("overlay");
    assert_eq!(overlay.kind(), OverlayKind::CalculationResult);
    assert_eq!(overlay.value(), &CellValue::number(11.0).expect("finite"));

    // Committed edit is tracked separately while overlay remains present.
    assert_eq!(
        document.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A2"),
            CellValue::number(20.0).expect("finite"),
        )),
        Ok(EditOutcome::Applied)
    );
    assert_eq!(document.changes().len(), 1);
    assert_eq!(document.overlay_count(), 1);
    assert_eq!(
        document.cell(&sheet, addr("A2")).and_then(Cell::value),
        Some(&CellValue::number(20.0).expect("finite"))
    );
    assert!(document.clear_overlay(&sheet, addr("A1")));
    document.clear_overlays();
    assert!(!document.has_overlays());
    let overlays: Vec<&CellOverlay> = document.overlays().collect();
    assert!(overlays.is_empty());
}

#[test]
fn document_capabilities_fidelity_and_diagnostics_and_limits() {
    let mut doc_workbook = workbook();
    let range = RangeRef::parse_a1("A1:B2").expect("range");
    let table = Table::new(
        1,
        "T",
        sheet_id("Sheet1"),
        range,
        vec![
            TableColumn::new(1, "A").expect("column"),
            TableColumn::new(2, "B").expect("column"),
        ],
    )
    .expect("table");
    doc_workbook.add_table(table).expect("table");
    let mut parts = package().parts().to_vec();
    parts.push(
        PackagePart::new(part_name(VBA_PROJECT_PART_NAME), b"macro".to_vec())
            .with_role(PartRole::VbaProject),
    );
    let doc_package = Package::from_parts(parts, Some(b"archive".to_vec())).expect("package");
    let capabilities = WorkbookCapabilities::detect(&doc_workbook, &doc_package);
    assert!(capabilities.has_vba_project);
    assert!(capabilities.has_tables);
    assert!(!capabilities.has_shared_formulas);

    let fidelity = {
        let mut fidelity = FidelityReport::new();
        fidelity.add_opaque_feature("drawing");
        fidelity.add_edit_blocker("encrypted");
        fidelity.add_note("pass-through only");
        fidelity
    };
    let mut document = WorkbookDocument::new(doc_package, doc_workbook, Limits::default())
        .expect("document")
        .with_fidelity(fidelity);
    assert!(document.capabilities().has_tables);
    assert!(document.fidelity().blocks_edits());
    assert_eq!(document.fidelity().opaque_features(), ["drawing"]);
    let before = document.clone();
    assert!(matches!(
        document.apply_edit(DocumentEdit::clear(sheet_id("Sheet1"), addr("A1"))),
        Err(DocumentError::UnsupportedEdit { .. })
    ));
    assert_eq!(document, before);

    document.push_diagnostic(Diagnostic::warning(
        "TB-Z-002",
        DiagnosticCategory::Validation,
        "later",
        DiagnosticLocation::sheet("Sheet1"),
    ));
    document.push_diagnostic(Diagnostic::info(
        "TB-A-001",
        DiagnosticCategory::Validation,
        "earlier",
        DiagnosticLocation::sheet("Sheet1"),
    ));
    assert_eq!(document.diagnostics()[0].code, "TB-A-001");
    assert_eq!(document.diagnostics()[1].code, "TB-Z-002");
    document.clear_diagnostics();
    assert!(document.diagnostics().is_empty());

    let invalid_limits =
        WorkbookDocument::new(package(), workbook(), Limits::default().with_max_cells(1));
    assert!(invalid_limits.is_ok(), "no cells stored yet");
    assert!(matches!(
        WorkbookDocument::new(package(), Workbook::new(workbook_id()), Limits::default()),
        Err(DocumentError::Workbook(WorkbookError::NoSheets))
    ));
}

#[test]
fn document_preserves_style_metadata_and_cached_values_on_edits() {
    let mut workbook = workbook();
    let data = workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut();
    let _ = data.insert(
        addr("A1"),
        Cell::from_value(CellValue::number(1.0).expect("finite"))
            .with_style_index(9)
            .with_metadata_cm(3)
            .with_metadata_vm(4),
    );
    let _ = data.insert(
        addr("B1"),
        Cell::from_formula(
            Formula::normal("A1+1").with_cached_value(CellValue::number(2.0).expect("finite")),
        ),
    );
    let mut document =
        WorkbookDocument::new(package(), workbook, Limits::default()).expect("document");
    let sheet = sheet_id("Sheet1");
    let formula =
        Formula::normal("A1*2").with_cached_value(CellValue::number(2.0).expect("finite"));
    assert_eq!(
        document.apply_edit(DocumentEdit::set_formula(
            sheet.clone(),
            addr("B1"),
            formula.clone()
        )),
        Ok(EditOutcome::Applied)
    );
    let cell = document.cell(&sheet, addr("B1")).expect("cell");
    assert_eq!(cell.formula(), Some(&formula));
    assert_eq!(
        cell.cached_value(),
        Some(&CellValue::number(2.0).expect("finite"))
    );
    assert_eq!(cell.style_index(), None);

    assert_eq!(
        document.apply_edit(DocumentEdit::set_value(
            sheet.clone(),
            addr("A1"),
            CellValue::text("updated")
        )),
        Ok(EditOutcome::Applied)
    );
    let cell = document.cell(&sheet, addr("A1")).expect("cell");
    assert_eq!(cell.style_index(), Some(9));
    assert_eq!(cell.metadata_cm(), Some(3));
    assert_eq!(cell.metadata_vm(), Some(4));
    assert_eq!(cell.value(), Some(&CellValue::text("updated")));
}

#[test]
fn changeset_is_deterministic_and_constructor_supports_explicit_revision() {
    let mut document = WorkbookDocument::new_with_revision(
        package(),
        workbook(),
        Limits::default(),
        Revision::new(5),
    )
    .expect("document")
    .with_revision(Revision::new(8));
    assert_eq!(document.revision(), Revision::new(8));
    assert!(document.is_pristine());
    assert_eq!(
        document.emission_readiness(),
        EmissionReadiness::PassThrough
    );
    let sheet = sheet_id("Sheet1");
    for (a1, value) in [("C3", 3.0), ("A1", 1.0), ("B2", 2.0)] {
        document
            .apply_edit(DocumentEdit::set_value(
                sheet.clone(),
                addr(a1),
                CellValue::number(value).expect("finite"),
            ))
            .expect("edit");
    }
    let changes: &ChangeSet = document.changes();
    let addresses: Vec<String> = changes.iter().map(|c| c.addr().to_a1()).collect();
    assert_eq!(addresses, ["A1", "B2", "C3"]);
    assert_eq!(document.revision(), Revision::new(11));
    let outcome = document
        .apply_edits([
            DocumentEdit::set_value(
                sheet.clone(),
                addr("A1"),
                CellValue::number(1.0).expect("finite"),
            ),
            DocumentEdit::clear(sheet, addr("Z9")),
        ])
        .expect("batch");
    assert_eq!(outcome.applied, 0);
    assert_eq!(outcome.unchanged, 2);
    assert_eq!(outcome.revision, Revision::new(11));
}
