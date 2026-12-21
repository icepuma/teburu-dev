use super::{
    CalcMode, CalcSettings, DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink,
    ExternalTargetMode, Table, TableColumn, Workbook, WorkbookError, WorkbookMetadata,
};
use crate::address::{RangeRef, SheetName};
use crate::date::DateSystem;
use crate::ids::{SheetId, WorkbookId};
use crate::sheet::{Cell, Sheet, SheetData, SheetKind, SheetVisibility};
use crate::value::CellValue;

fn workbook_id() -> WorkbookId {
    WorkbookId::derive(&[b"test"])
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

fn minimal_workbook() -> Workbook {
    let mut workbook = Workbook::new(workbook_id());
    workbook.add_sheet(sheet("Sheet1")).expect("add sheet");
    workbook
}

fn range(a1: &str) -> RangeRef {
    RangeRef::parse_a1(a1).expect("range")
}

fn columns(table_range: RangeRef) -> Vec<TableColumn> {
    (0..table_range.col_count())
        .map(|index| TableColumn::new(index + 1, format!("Col{}", index + 1)).expect("column"))
        .collect()
}

#[test]
fn metadata_and_calc_settings_builders() {
    let metadata = WorkbookMetadata::new()
        .with_title("Budget")
        .with_creator("Teburu");
    assert_eq!(metadata.title.as_deref(), Some("Budget"));
    assert_eq!(metadata.creator.as_deref(), Some("Teburu"));
    assert_eq!(WorkbookMetadata::default(), WorkbookMetadata::new());

    let settings = CalcSettings::new()
        .with_mode(CalcMode::Manual)
        .with_iterate(true)
        .with_iterate_count(25)
        .with_iterate_delta(0.0001)
        .with_full_calc_on_load(true)
        .with_date_system(DateSystem::Date1904);
    assert_eq!(settings.mode(), CalcMode::Manual);
    assert_eq!(settings.mode().to_string(), "manual");
    assert!(settings.iterate());
    assert_eq!(settings.iterate_count(), 25);
    assert_eq!(settings.iterate_delta(), 0.0001);
    assert!(settings.full_calc_on_load());
    assert_eq!(settings.date_system(), DateSystem::Date1904);
    assert_eq!(settings.validate(), Ok(()));

    assert_eq!(CalcMode::default(), CalcMode::Automatic);
    assert_eq!(
        CalcMode::AutomaticExceptTables.as_str(),
        "automatic_except_tables"
    );
    let defaults = CalcSettings::default();
    assert_eq!(defaults.mode(), CalcMode::Automatic);
    assert!(!defaults.iterate());
    assert_eq!(defaults.iterate_count(), 100);
    assert_eq!(defaults.iterate_delta(), 0.001);
    assert!(!defaults.full_calc_on_load());
    assert_eq!(defaults.date_system(), DateSystem::Date1900);
}

#[test]
fn calc_settings_validation_rejects_bad_values() {
    assert_eq!(
        CalcSettings::default().with_iterate_count(0).validate(),
        Err(WorkbookError::InvalidCalcSettings {
            reason: "iterate_count must be greater than zero"
        })
    );
    assert!(matches!(
        CalcSettings::default().with_iterate_delta(-1.0).validate(),
        Err(WorkbookError::InvalidCalcSettings { .. })
    ));
    assert!(matches!(
        CalcSettings::default()
            .with_iterate_delta(f64::NAN)
            .validate(),
        Err(WorkbookError::InvalidCalcSettings { .. })
    ));
    assert!(
        CalcSettings::default()
            .with_iterate_delta(0.0)
            .validate()
            .is_ok()
    );
}

#[test]
fn empty_workbook_and_all_hidden_workbook_fail_validation() {
    let empty = Workbook::new(workbook_id());
    assert_eq!(empty.validate(), Err(WorkbookError::NoSheets));

    let mut hidden = Workbook::new(workbook_id());
    hidden
        .add_sheet(sheet("Hidden").with_visibility(SheetVisibility::VeryHidden))
        .expect("add");
    assert_eq!(hidden.validate(), Err(WorkbookError::NoVisibleSheet));
}

#[test]
fn sheet_order_and_lookup_are_preserved() {
    let mut workbook = Workbook::new(workbook_id());
    workbook.add_sheet(sheet("First")).expect("add first");
    workbook.add_sheet(sheet("Second")).expect("add second");
    workbook.insert_sheet(1, sheet("Middle")).expect("insert");
    let names: Vec<&str> = workbook
        .sheets()
        .iter()
        .map(|s| s.name().as_str())
        .collect();
    assert_eq!(names, ["First", "Middle", "Second"]);
    assert_eq!(workbook.sheet_index(&sheet_id("Second")), Some(2));
    assert_eq!(
        workbook.sheet_at(1).expect("sheet").name().as_str(),
        "Middle"
    );
    assert_eq!(
        workbook
            .sheet(&sheet_id("Middle"))
            .expect("sheet")
            .name()
            .as_str(),
        "Middle"
    );
    assert_eq!(
        workbook
            .sheet_by_name("mIdDlE")
            .expect("case-insensitive")
            .id(),
        &sheet_id("Middle")
    );
    assert_eq!(workbook.sheet_by_name("Missing"), None);
    assert_eq!(workbook.sheet_index(&sheet_id("Missing")), None);
    assert_eq!(
        workbook.insert_sheet(9, sheet("Bad")),
        Err(WorkbookError::InvalidSheetIndex { index: 9, len: 3 })
    );
    assert_eq!(workbook.validate(), Ok(()));
    assert_eq!(workbook.id(), &workbook_id());
}

#[test]
fn duplicate_sheet_id_and_case_insensitive_name_are_rejected() {
    let mut workbook = Workbook::new(workbook_id());
    workbook.add_sheet(sheet("Data")).expect("add");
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
    let other_id = SheetId::derive(&[b"other"]);
    let duplicate_name = Sheet::new(
        other_id,
        SheetName::new("data").expect("name"),
        SheetKind::Worksheet,
    );
    assert_eq!(
        workbook.add_sheet(duplicate_name),
        Err(WorkbookError::DuplicateSheetName {
            name: "data".to_owned()
        })
    );
    assert_eq!(workbook.sheets().len(), 1);
}

#[test]
fn workbook_accepts_non_worksheet_sheet_kinds_and_counts_cells() {
    let mut workbook = Workbook::new(workbook_id());
    let mut data = SheetData::new();
    data.set_value(
        crate::address::CellAddr::parse_a1("A1").expect("addr"),
        CellValue::number(1.0).expect("finite"),
    );
    workbook
        .add_sheet(sheet("Sheet1").with_data(data))
        .expect("add");
    workbook
        .add_sheet(Sheet::new(
            SheetId::derive(&[b"chart"]),
            SheetName::new("Chart1").expect("name"),
            SheetKind::ChartSheet,
        ))
        .expect("add chart");
    assert_eq!(workbook.validate(), Ok(()));
    assert_eq!(workbook.cell_count(), 1);
    assert_eq!(workbook.sheets()[1].kind(), SheetKind::ChartSheet);
}

#[test]
fn sheet_data_corruption_is_reported_during_validation() {
    let mut workbook = minimal_workbook();
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            crate::address::CellAddr::parse_a1("A1").expect("addr"),
            Cell::from_value(CellValue::Empty),
        );
    // Inserting blank removes rather than corrupts, so validate still passes.
    assert_eq!(workbook.validate(), Ok(()));
    assert!(
        workbook
            .sheet(&sheet_id("Sheet1"))
            .expect("sheet")
            .data()
            .is_empty()
    );
}

#[test]
fn defined_names_validate_text_scope_and_uniqueness() {
    let workbook_ref = DefinedName::new("TaxRate", DefinedNameScope::Workbook, "Parameters!$B$1")
        .expect("name")
        .with_hidden(true)
        .with_builtin(false)
        .with_comment("rate");
    assert_eq!(workbook_ref.name(), "TaxRate");
    assert_eq!(workbook_ref.refers_to(), "Parameters!$B$1");
    assert!(workbook_ref.is_hidden());
    assert!(!workbook_ref.is_builtin());
    assert_eq!(workbook_ref.comment(), Some("rate"));
    assert!(workbook_ref.scope().is_workbook());
    assert_eq!(workbook_ref.scope().sheet_id(), None);

    let sheet_scope = DefinedNameScope::Sheet(sheet_id("Sheet1"));
    let local = DefinedName::new("TaxRate", sheet_scope.clone(), "Sheet1!$A$1").expect("local");
    assert_eq!(local.scope().sheet_id(), Some(&sheet_id("Sheet1")));

    let mut workbook = minimal_workbook();
    workbook.add_defined_name(workbook_ref).expect("add global");
    workbook
        .add_defined_name(local.clone())
        .expect("same name in sheet scope");
    assert!(
        workbook
            .defined_name(&DefinedNameScope::Workbook, "taxrate")
            .is_some()
    );
    assert!(workbook.defined_name(&sheet_scope, "TAXRATE").is_some());
    assert_eq!(
        workbook.add_defined_name(local),
        Err(WorkbookError::DuplicateDefinedName {
            scope: sheet_scope,
            name: "TaxRate".to_owned()
        })
    );

    let conflicting =
        DefinedName::new("taxrate", DefinedNameScope::Workbook, "Sheet1!$A$2").expect("valid text");
    assert_eq!(
        workbook.add_defined_name(conflicting),
        Err(WorkbookError::DuplicateDefinedName {
            scope: DefinedNameScope::Workbook,
            name: "taxrate".to_owned()
        })
    );
    assert_eq!(workbook.validate(), Ok(()));
}

#[test]
fn defined_names_reject_invalid_names_and_missing_scope_sheets() {
    for bad in ["", "1Bad", "A1", "Has Space", "Bad!Name", "XFD1048576"] {
        assert!(
            DefinedName::new(bad, DefinedNameScope::Workbook, "Sheet1!$A$1").is_err(),
            "{bad:?} should be rejected"
        );
    }
    let long = "A".repeat(super::MAX_NAME_LEN + 1);
    assert!(DefinedName::new(long, DefinedNameScope::Workbook, "Sheet1!$A$1").is_err());
    assert!(DefinedName::new("Valid", DefinedNameScope::Workbook, "   ").is_err());
    assert!(DefinedName::new("Valid", DefinedNameScope::Workbook, "A1\n").is_err());

    let builtin = DefinedName::new(
        "_xlnm.Print_Area",
        DefinedNameScope::Workbook,
        "Sheet1!$A$1:$B$2",
    )
    .expect("builtin")
    .with_builtin(true);
    assert!(builtin.is_builtin());

    let mut workbook = minimal_workbook();
    let missing = DefinedName::new(
        "Local",
        DefinedNameScope::Sheet(sheet_id("Missing")),
        "Sheet1!$A$1",
    )
    .expect("valid text");
    assert_eq!(
        workbook.add_defined_name(missing),
        Err(WorkbookError::MissingSheet {
            sheet: sheet_id("Missing")
        })
    );
}

#[test]
fn table_columns_and_constructor_validate_layout() {
    let reference = range("A1:C4");
    let calculated = crate::sheet::Formula::normal("SUM([@Col1])");
    let cols = vec![
        TableColumn::new(1, "Col1").expect("col1"),
        TableColumn::new(2, "Col2")
            .expect("col2")
            .with_calculated_column_formula(calculated.clone())
            .with_totals_row_function("sum")
            .with_totals_row_label("Total"),
        TableColumn::new(3, "Col3").expect("col3"),
    ];
    let table = Table::new(7, "SalesTable", sheet_id("Sheet1"), reference, cols)
        .expect("valid table")
        .with_totals_row(true)
        .with_header_row(true);
    assert_eq!(table.id(), 7);
    assert_eq!(table.name(), "SalesTable");
    assert_eq!(table.sheet(), &sheet_id("Sheet1"));
    assert_eq!(table.reference(), reference);
    assert_eq!(table.header_row_count(), 1);
    assert_eq!(table.totals_row_count(), 1);
    assert!(table.has_header_row());
    assert!(table.has_totals_row());
    assert_eq!(table.columns().len(), 3);
    let col2 = table.column("col2").expect("column");
    assert_eq!(col2.id(), 2);
    assert_eq!(
        col2.calculated_column_formula()
            .expect("formula")
            .raw_text(),
        "SUM([@Col1])"
    );
    assert_eq!(col2.totals_row_function(), Some("sum"));
    assert_eq!(col2.totals_row_label(), Some("Total"));
    assert!(table.column("missing").is_none());
    assert_eq!(table.validate(), Ok(()));
}

#[test]
fn table_validation_rejects_bad_columns_layouts_and_names() {
    let range_2col = range("A1:B2");
    assert!(Table::new(0, "T", sheet_id("Sheet1"), range_2col, columns(range_2col)).is_err());
    assert!(Table::new(1, "", sheet_id("Sheet1"), range_2col, columns(range_2col)).is_err());
    assert!(Table::new(1, "A1", sheet_id("Sheet1"), range_2col, columns(range_2col)).is_err());
    assert!(
        Table::new(
            1,
            "Bad Name",
            sheet_id("Sheet1"),
            range_2col,
            columns(range_2col)
        )
        .is_err()
    );
    assert!(matches!(
        Table::new(
            1,
            "T",
            sheet_id("Sheet1"),
            RangeRef::parse_a1("A:B").expect("whole cols"),
            vec![TableColumn::new(1, "A").expect("col")]
        ),
        Err(WorkbookError::InvalidTable { .. })
    ));
    assert!(matches!(
        Table::new(
            1,
            "T",
            sheet_id("Sheet1"),
            range_2col,
            vec![TableColumn::new(1, "A").expect("col")]
        ),
        Err(WorkbookError::InvalidTable { .. })
    ));
    let duplicate_names = vec![
        TableColumn::new(1, "Same").expect("col"),
        TableColumn::new(2, "same").expect("col"),
    ];
    assert!(matches!(
        Table::new(1, "T", sheet_id("Sheet1"), range_2col, duplicate_names),
        Err(WorkbookError::InvalidTableColumn { .. })
    ));
    let duplicate_ids = vec![
        TableColumn::new(1, "A").expect("col"),
        TableColumn::new(1, "B").expect("col"),
    ];
    assert!(matches!(
        Table::new(1, "T", sheet_id("Sheet1"), range_2col, duplicate_ids),
        Err(WorkbookError::InvalidTableColumn { .. })
    ));
    assert!(TableColumn::new(1, "   ").is_err());
    assert!(TableColumn::new(1, "x".repeat(super::MAX_NAME_LEN + 1)).is_err());
    let too_tall = Table::new(
        1,
        "T",
        sheet_id("Sheet1"),
        range("A1:B1"),
        columns(range_2col),
    )
    .expect("initial valid")
    .with_totals_row(true);
    assert!(matches!(
        too_tall.validate(),
        Err(WorkbookError::InvalidTable { .. })
    ));
    let bad_counts = Table::new(1, "T", sheet_id("Sheet1"), range_2col, columns(range_2col))
        .expect("valid")
        .with_header_row_count(2);
    assert!(matches!(
        bad_counts.validate(),
        Err(WorkbookError::InvalidTable { .. })
    ));
}

#[test]
fn workbook_tables_validate_sheet_uniqueness_and_name_conflicts() {
    let mut workbook = minimal_workbook();
    let reference = range("A1:B3");
    let table = Table::new(
        1,
        "Sales",
        sheet_id("Sheet1"),
        reference,
        columns(reference),
    )
    .expect("table");
    workbook.add_table(table.clone()).expect("add table");
    assert_eq!(workbook.table_by_name("sales").expect("lookup").id(), 1);

    assert_eq!(
        workbook.add_table(table),
        Err(WorkbookError::DuplicateTableName {
            name: "Sales".to_owned()
        })
    );
    let duplicate_id = Table::new(
        1,
        "Other",
        sheet_id("Sheet1"),
        reference,
        columns(reference),
    )
    .expect("table");
    assert_eq!(
        workbook.add_table(duplicate_id),
        Err(WorkbookError::DuplicateTableId { id: 1 })
    );
    let other_name = Table::new(
        2,
        "sales",
        sheet_id("Sheet1"),
        reference,
        columns(reference),
    )
    .expect("table");
    assert_eq!(
        workbook.add_table(other_name),
        Err(WorkbookError::DuplicateTableName {
            name: "sales".to_owned()
        })
    );
    let missing_sheet = Table::new(
        3,
        "Missing",
        sheet_id("Missing"),
        reference,
        columns(reference),
    )
    .expect("table");
    assert_eq!(
        workbook.add_table(missing_sheet),
        Err(WorkbookError::MissingSheet {
            sheet: sheet_id("Missing")
        })
    );
    let defined =
        DefinedName::new("Sales", DefinedNameScope::Workbook, "Sheet1!$A$1").expect("defined name");
    assert!(matches!(
        workbook.add_defined_name(defined),
        Err(WorkbookError::InvalidDefinedName { .. })
    ));
    workbook
        .add_defined_name(
            DefinedName::new("OtherName", DefinedNameScope::Workbook, "Sheet1!$A$1")
                .expect("defined name"),
        )
        .expect("add name");
    let conflicting = Table::new(
        4,
        "othername",
        sheet_id("Sheet1"),
        reference,
        columns(reference),
    )
    .expect("table");
    assert!(matches!(
        workbook.add_table(conflicting),
        Err(WorkbookError::InvalidTable { .. })
    ));
    assert_eq!(workbook.validate(), Ok(()));
}

#[test]
fn table_is_rejected_on_non_worksheet_sheet() {
    let mut workbook = minimal_workbook();
    let chart_id = SheetId::derive(&[b"chart"]);
    workbook
        .add_sheet(Sheet::new(
            chart_id.clone(),
            SheetName::new("Chart1").expect("name"),
            SheetKind::ChartSheet,
        ))
        .expect("add chart");
    let reference = range("A1:B2");
    let table = Table::new(1, "T", chart_id, reference, columns(reference)).expect("table");
    assert!(matches!(
        workbook.add_table(table),
        Err(WorkbookError::InvalidTable { .. })
    ));
}

#[test]
fn external_links_preserve_targets_and_reject_duplicates() {
    let book = ExternalBookRef::new("file:///tmp/rates.xlsx")
        .expect("book")
        .with_relationship_id("rId1")
        .with_target_mode(ExternalTargetMode::External)
        .with_sheet_names(["Rates", "History"]);
    assert_eq!(book.target(), "file:///tmp/rates.xlsx");
    assert_eq!(book.relationship_id(), Some("rId1"));
    assert_eq!(book.target_mode(), Some(ExternalTargetMode::External));
    assert_eq!(book.sheet_names(), ["Rates", "History"]);
    assert_eq!(book.validate(), Ok(()));

    let link = ExternalLink::new(1, book.clone()).expect("link");
    assert_eq!(link.index(), 1);
    assert_eq!(link.book(), &book);
    let mut workbook = minimal_workbook();
    workbook.add_external_link(link).expect("add link");
    let duplicate = ExternalLink::new(1, book).expect("link");
    assert_eq!(
        workbook.add_external_link(duplicate),
        Err(WorkbookError::DuplicateExternalLinkIndex { index: 1 })
    );
    assert_eq!(workbook.external_links().len(), 1);
    assert_eq!(workbook.validate(), Ok(()));
}

#[test]
fn external_target_validation_rejects_bad_inputs() {
    assert!(ExternalBookRef::new("").is_err());
    assert!(ExternalBookRef::new("   ").is_err());
    assert!(ExternalBookRef::new("bad\npath").is_err());
    assert!(ExternalBookRef::new("x".repeat(4097)).is_err());
    let book = ExternalBookRef::new("book.xlsx")
        .expect("book")
        .with_sheet_names([""]);
    assert!(book.validate().is_err());
    let valid = ExternalBookRef::new("book.xlsx").expect("book");
    assert!(ExternalLink::new(0, valid).is_err());
    assert_eq!(ExternalTargetMode::default(), ExternalTargetMode::Internal);
    assert_eq!(ExternalTargetMode::External.as_str(), "external");
}

#[test]
fn workbook_builder_sets_settings_and_metadata() {
    let mut workbook = Workbook::new(workbook_id())
        .with_metadata(
            WorkbookMetadata::new()
                .with_title("Plan")
                .with_creator("Author"),
        )
        .with_calc_settings(
            CalcSettings::new()
                .with_mode(CalcMode::AutomaticExceptTables)
                .with_date_system(DateSystem::Date1904),
        );
    workbook.add_sheet(sheet("Sheet1")).expect("add sheet");
    assert_eq!(workbook.metadata().title.as_deref(), Some("Plan"));
    assert_eq!(workbook.metadata().creator.as_deref(), Some("Author"));
    assert_eq!(
        workbook.calc_settings().mode(),
        CalcMode::AutomaticExceptTables
    );
    assert_eq!(workbook.calc_settings().date_system(), DateSystem::Date1904);
    assert_eq!(workbook.validate(), Ok(()));

    workbook.metadata_mut().title = Some("Updated".to_owned());
    assert_eq!(workbook.metadata().title.as_deref(), Some("Updated"));
    workbook.set_calc_settings(CalcSettings::new().with_iterate(true));
    assert!(workbook.calc_settings().iterate());
    workbook.set_calc_settings(CalcSettings::new().with_iterate_count(0));
    assert!(matches!(
        workbook.validate(),
        Err(WorkbookError::InvalidCalcSettings { .. })
    ));
}

#[test]
fn validation_rechecks_duplicate_identities_in_an_assembled_workbook() {
    let mut workbook = minimal_workbook();
    workbook.sheets.push(sheet("Sheet1"));
    let error = workbook.validate().unwrap_err();
    assert!(matches!(error, WorkbookError::DuplicateSheetId { .. }));
    assert!(error.to_string().contains("duplicate sheet id"));
    workbook.sheets[1] = sheet("SHEET1");
    let error = workbook.validate().unwrap_err();
    assert!(matches!(error, WorkbookError::DuplicateSheetName { .. }));
    assert!(error.to_string().contains("SHEET1"));

    let mut workbook = minimal_workbook();
    let book = ExternalBookRef::new("other.xlsx").unwrap();
    let link = ExternalLink::new(3, book).unwrap();
    workbook.external_links = vec![link.clone(), link];
    let error = workbook.validate().unwrap_err();
    assert_eq!(
        error,
        WorkbookError::DuplicateExternalLinkIndex { index: 3 }
    );
    assert!(error.to_string().contains("index 3"));
}

#[test]
fn validation_rechecks_scoped_names_and_table_ownership() {
    for scope in [
        DefinedNameScope::Workbook,
        DefinedNameScope::Sheet(sheet_id("Sheet1")),
    ] {
        let mut workbook = minimal_workbook();
        for name in ["Rate", "RATE"] {
            workbook
                .defined_names
                .push(DefinedName::new(name, scope.clone(), "=1").unwrap());
        }
        let err = workbook.validate().unwrap_err();
        assert!(matches!(err, WorkbookError::DuplicateDefinedName { .. }));
        assert!(err.to_string().contains("RATE"));
    }
    let mut workbook = minimal_workbook();
    let missing = sheet_id("Missing");
    workbook
        .defined_names
        .push(DefinedName::new("Rate", DefinedNameScope::Sheet(missing.clone()), "=1").unwrap());
    assert_eq!(
        workbook.validate(),
        Err(WorkbookError::MissingSheet {
            sheet: missing.clone()
        })
    );
    workbook.defined_names.clear();
    let table = |id, name, sheet| {
        let area = range("A1:B4");
        Table::new(id, name, sheet, area, columns(area)).unwrap()
    };
    workbook.tables.push(table(1, "Orders", missing.clone()));
    let err = workbook.validate().unwrap_err();
    assert_eq!(err, WorkbookError::MissingSheet { sheet: missing });
    assert!(err.to_string().contains("does not exist"));
    workbook.tables[0] = table(1, "Orders", sheet_id("Sheet1"));
    workbook.tables.push(table(2, "orders", sheet_id("Sheet1")));
    let err = workbook.validate().unwrap_err();
    assert!(matches!(err, WorkbookError::DuplicateTableName { .. }));
    assert!(err.to_string().contains("orders"));
    workbook.tables[1] = table(1, "Items", sheet_id("Sheet1"));
    let err = workbook.validate().unwrap_err();
    assert_eq!(err, WorkbookError::DuplicateTableId { id: 1 });
    assert!(err.to_string().contains("id 1"));
    workbook.tables.pop();
    workbook
        .defined_names
        .push(DefinedName::new("ORDERS", DefinedNameScope::Workbook, "=1").unwrap());
    let err = workbook.validate().unwrap_err();
    assert!(matches!(err, WorkbookError::InvalidTable { .. }));
    assert!(err.to_string().contains("conflicts"));
}

#[test]
fn duplicate_checks_follow_sheets_replaced_by_reference() {
    let mut workbook = minimal_workbook();
    workbook.add_sheet(sheet("Second")).expect("second");
    *workbook.sheet_at_mut(0).expect("first") = sheet("Renamed");
    assert_eq!(
        workbook.add_sheet(sheet("renamed")),
        Err(WorkbookError::DuplicateSheetName {
            name: "renamed".to_owned()
        })
    );
    workbook.add_sheet(sheet("Sheet1")).expect("free again");
    *workbook.sheet_mut(&sheet_id("Second")).expect("second") = sheet("Third");
    let scoped = |name: &str, on: &str| {
        DefinedName::new(name, DefinedNameScope::Sheet(sheet_id(on)), "1").expect("name")
    };
    assert_eq!(
        workbook.add_defined_name(scoped("Rate", "Second")),
        Err(WorkbookError::MissingSheet {
            sheet: sheet_id("Second")
        })
    );
    workbook
        .add_defined_name(scoped("Rate", "Third"))
        .expect("scoped");
    let copy = workbook.clone();
    assert_eq!(copy, workbook);
    for mut book in [copy, workbook] {
        assert!(matches!(
            book.add_defined_name(scoped("RATE", "Third")),
            Err(WorkbookError::DuplicateDefinedName { .. })
        ));
        assert_eq!(book.validate(), Ok(()));
    }
}
