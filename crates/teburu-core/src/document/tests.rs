mod edits;

use super::{
    CellEdit, CellOverlay, ChangeSet, DocumentEdit, DocumentError, EditOutcome, EmissionReadiness,
    FidelityReport, OverlayKind, StructuralChange, WorkbookCapabilities, WorkbookDocument,
};
use crate::address::{CellAddr, RangeRef, SheetName};
use crate::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use crate::ids::{Revision, SheetId, WorkbookId};
use crate::limits::Limits;
use crate::package::{Package, PackagePart, PartName, PartRole};
use crate::sheet::{Cell, Formula, FormulaKind, Sheet, SheetData, SheetKind, SheetVisibility};
use crate::value::CellValue;
use crate::workbook::{CalcSettings, Workbook, WorkbookMetadata};

fn workbook_id() -> WorkbookId {
    WorkbookId::derive(&[b"document-test"])
}

fn sheet_id(name: &str) -> SheetId {
    SheetId::derive_for_workbook(&workbook_id(), name)
}

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("addr")
}

fn sheet(name: &str) -> Sheet {
    Sheet::new(
        sheet_id(name),
        SheetName::new(name).expect("name"),
        SheetKind::Worksheet,
    )
}

fn package_with_archive() -> Package {
    Package::from_parts(
        vec![
            PackagePart::new(
                PartName::new("[Content_Types].xml").expect("name"),
                b"<Types/>".to_vec(),
            )
            .with_role(PartRole::ContentTypes),
            PackagePart::new(
                PartName::new("xl/workbook.xml").expect("name"),
                b"<workbook/>".to_vec(),
            )
            .with_role(PartRole::Workbook),
        ],
        Some(b"PK-original-archive".to_vec()),
    )
    .expect("package")
}

fn workbook_with_sheet() -> Workbook {
    let mut workbook =
        Workbook::new(workbook_id()).with_metadata(WorkbookMetadata::new().with_title("Doc"));
    workbook.add_sheet(sheet("Sheet1")).expect("add sheet");
    workbook
}

fn document() -> WorkbookDocument {
    WorkbookDocument::new(
        package_with_archive(),
        workbook_with_sheet(),
        Limits::default(),
    )
    .expect("document")
}

#[test]
fn new_validates_limits_workbook_and_package_resources() {
    let limits = Limits::default().with_max_xml_depth(0);
    assert_eq!(
        WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), limits,),
        Err(DocumentError::Limit(crate::limits::LimitError::Zero {
            field: "max_xml_depth"
        }))
    );

    let invalid_workbook = Workbook::new(workbook_id());
    assert_eq!(
        WorkbookDocument::new(package_with_archive(), invalid_workbook, Limits::default()),
        Err(DocumentError::Workbook(
            crate::workbook::WorkbookError::NoSheets
        ))
    );

    let small_limit = Limits::default().with_max_cells(1);
    let mut workbook = workbook_with_sheet();
    {
        let data = workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut();
        let _ = data.set_value(addr("A1"), CellValue::number(1.0).expect("finite"));
        let _ = data.set_value(addr("B1"), CellValue::number(2.0).expect("finite"));
    }
    assert!(matches!(
        WorkbookDocument::new(package_with_archive(), workbook, small_limit),
        Err(DocumentError::ResourceLimitExceeded {
            limit: "max_cells",
            actual: 2,
            maximum: 1
        })
    ));

    let archive_limit = Limits::default().with_max_archive_bytes(2);
    assert!(matches!(
        WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), archive_limit),
        Err(DocumentError::ResourceLimitExceeded {
            limit: "max_archive_bytes",
            ..
        })
    ));
    let entry_limit = Limits::default().with_max_archive_entries(1);
    assert!(matches!(
        WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), entry_limit),
        Err(DocumentError::ResourceLimitExceeded {
            limit: "max_archive_entries",
            ..
        })
    ));
    let part_limit = Limits::default().with_max_entry_bytes(3);
    assert!(matches!(
        WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), part_limit),
        Err(DocumentError::ResourceLimitExceeded {
            limit: "max_entry_bytes",
            ..
        })
    ));
    let total_limit = Limits::default().with_max_uncompressed_bytes(5);
    assert!(matches!(
        WorkbookDocument::new(package_with_archive(), workbook_with_sheet(), total_limit),
        Err(DocumentError::ResourceLimitExceeded {
            limit: "max_uncompressed_bytes",
            ..
        })
    ));
}

#[test]
fn accessors_revision_and_initial_state() {
    let doc = document();
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(doc.changes().is_empty());
    assert!(!doc.has_committed_edits());
    assert!(!doc.has_overlays());
    assert!(!doc.is_dirty());
    assert!(doc.is_pristine());
    assert!(doc.is_f0_eligible());
    assert_eq!(doc.emission_readiness(), EmissionReadiness::PassThrough);
    assert_eq!(doc.emission_readiness().as_str(), "pass_through");
    assert_eq!(doc.workbook().metadata().title.as_deref(), Some("Doc"));
    assert_eq!(
        doc.sheet(&sheet_id("Sheet1")).expect("sheet").data().len(),
        0
    );
    assert_eq!(doc.limits(), &Limits::default());
    assert_eq!(
        doc.package().original_archive(),
        Some(b"PK-original-archive".as_slice())
    );
    assert!(!doc.capabilities().has_vba_project);
}

#[test]
fn revision_and_capabilities_can_be_preset() {
    let doc = WorkbookDocument::new_with_revision(
        package_with_archive(),
        workbook_with_sheet(),
        Limits::default(),
        Revision::new(7),
    )
    .expect("doc")
    .with_revision(Revision::new(9))
    .with_capabilities(WorkbookCapabilities {
        has_vba_project: true,
        ..WorkbookCapabilities::default()
    })
    .with_fidelity(FidelityReport::new())
    .with_diagnostics([
        Diagnostic::warning(
            "TB-DOC-002",
            DiagnosticCategory::Validation,
            "second",
            DiagnosticLocation::part("xl/workbook.xml"),
        ),
        Diagnostic::warning(
            "TB-DOC-001",
            DiagnosticCategory::Validation,
            "first",
            DiagnosticLocation::part("xl/workbook.xml"),
        ),
    ]);
    assert_eq!(doc.revision(), Revision::new(9));
    assert!(doc.capabilities().has_vba_project);
    assert_eq!(doc.diagnostics().len(), 2);
    assert_eq!(doc.diagnostics()[0].code, "TB-DOC-001");
    assert!(doc.is_pristine());
}

#[test]
fn capabilities_detect_package_and_workbook_features() {
    let mut workbook = workbook_with_sheet();
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("A1"),
            Cell::from_formula(Formula::new(
                "SUM(B1:B2)",
                FormulaKind::shared(1, None, None),
            )),
        );
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("B1"),
            Cell::from_formula(Formula::new(
                "A1:A2",
                FormulaKind::array(Some(RangeRef::parse_a1("B1:B2").expect("range"))),
            )),
        );
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("C1"),
            Cell::from_formula(Formula::new(
                "TABLE(D1,E1)",
                FormulaKind::data_table(None, true, false),
            )),
        );
    workbook
        .sheet_mut(&sheet_id("Sheet1"))
        .expect("sheet")
        .data_mut()
        .insert(
            addr("D1"),
            Cell::from_formula(Formula::new(
                "SEQUENCE(3)",
                FormulaKind::dynamic_array(None),
            )),
        );
    workbook
        .add_sheet(
            sheet("Hidden")
                .with_visibility(SheetVisibility::Hidden)
                .with_data(SheetData::new()),
        )
        .expect("hidden sheet");
    workbook
        .add_sheet(Sheet::new(
            SheetId::derive(&[b"chart"]),
            SheetName::new("Chart1").expect("name"),
            SheetKind::ChartSheet,
        ))
        .expect("chart");
    let package = Package::from_parts(
        vec![
            PackagePart::new(
                PartName::new("xl/vbaProject.bin").expect("name"),
                b"macro".to_vec(),
            ),
            PackagePart::new(
                PartName::new("[Content_Types].xml").expect("name"),
                b"<Types/>".to_vec(),
            ),
        ],
        None,
    )
    .expect("package");
    let capabilities = WorkbookCapabilities::detect(&workbook, &package);
    assert!(capabilities.has_vba_project);
    assert!(capabilities.has_shared_formulas);
    assert!(capabilities.has_array_formulas);
    assert!(capabilities.has_data_table_formulas);
    assert!(capabilities.has_dynamic_array_formulas);
    assert!(capabilities.has_non_worksheet_sheets);
    assert!(capabilities.has_hidden_sheets);
    assert!(!capabilities.has_tables);
    assert!(!capabilities.has_defined_names);
    assert!(!capabilities.has_external_links);
}

#[test]
fn capabilities_detect_tables_names_and_external_links() {
    let mut workbook = workbook_with_sheet();
    workbook
        .add_defined_name(
            crate::workbook::DefinedName::new(
                "Rate",
                crate::workbook::DefinedNameScope::Workbook,
                "Sheet1!$A$1",
            )
            .expect("defined name"),
        )
        .expect("add name");
    let range = RangeRef::parse_a1("A1:B2").expect("range");
    let columns = vec![
        crate::workbook::TableColumn::new(1, "A").expect("col"),
        crate::workbook::TableColumn::new(2, "B").expect("col"),
    ];
    workbook
        .add_table(
            crate::workbook::Table::new(1, "T", sheet_id("Sheet1"), range, columns).expect("table"),
        )
        .expect("add table");
    workbook
        .add_external_link(
            crate::workbook::ExternalLink::new(
                1,
                crate::workbook::ExternalBookRef::new("other.xlsx").expect("book"),
            )
            .expect("link"),
        )
        .expect("add link");
    let capabilities = WorkbookCapabilities::detect(&workbook, &package_with_archive());
    assert!(capabilities.has_defined_names);
    assert!(capabilities.has_tables);
    assert!(capabilities.has_external_links);
    assert!(!capabilities.has_vba_project);
}

#[test]
fn overlays_are_tracked_separately_from_committed_edits() {
    let mut doc = document();
    let sheet = sheet_id("Sheet1");
    assert_eq!(
        doc.set_overlay(
            &sheet,
            addr("A1"),
            CellValue::number(5.0).expect("finite"),
            OverlayKind::RuntimeInput
        ),
        Ok(true)
    );
    assert_eq!(
        doc.set_overlay(
            &sheet,
            addr("A1"),
            CellValue::number(5.0).expect("finite"),
            OverlayKind::RuntimeInput
        ),
        Ok(false)
    );
    assert_eq!(
        doc.set_overlay(
            &sheet,
            addr("A1"),
            CellValue::number(5.0).expect("finite"),
            OverlayKind::CalculationResult
        ),
        Ok(true)
    );
    assert_eq!(doc.overlay_count(), 1);
    assert!(doc.has_overlays());
    assert!(doc.is_dirty());
    assert!(!doc.is_pristine());
    assert!(!doc.is_f0_eligible());
    assert_eq!(doc.revision(), Revision::ZERO);
    assert!(doc.changes().is_empty());
    assert!(doc.cell(&sheet, addr("A1")).is_none());
    let overlay = doc.overlay(&sheet, addr("A1")).expect("overlay");
    assert_eq!(overlay.sheet(), &sheet);
    assert_eq!(overlay.addr(), addr("A1"));
    assert_eq!(overlay.value(), &CellValue::number(5.0).expect("finite"));
    assert_eq!(overlay.kind(), OverlayKind::CalculationResult);
    assert_eq!(overlay.kind().as_str(), "calculation_result");

    assert_eq!(
        doc.set_overlay(
            &sheet,
            addr("B2"),
            CellValue::text("input"),
            OverlayKind::RuntimeInput
        ),
        Ok(true)
    );
    let overlays: Vec<CellAddr> = doc.overlays().map(CellOverlay::addr).collect();
    assert_eq!(overlays, [addr("A1"), addr("B2")]);
    assert!(doc.clear_overlay(&sheet, addr("A1")));
    assert!(!doc.clear_overlay(&sheet, addr("A1")));
    assert_eq!(doc.overlay_count(), 1);
    doc.clear_overlays();
    assert!(!doc.has_overlays());
    assert!(doc.is_f0_eligible());

    let missing = SheetId::derive(&[b"missing"]);
    assert_eq!(
        doc.set_overlay(
            &missing,
            addr("A1"),
            CellValue::Empty,
            OverlayKind::RuntimeInput
        ),
        Err(DocumentError::UnknownSheet { sheet: missing })
    );
}

#[test]
fn fidelity_blockers_reject_edits_and_lists_features() {
    let mut fidelity = FidelityReport::new();
    assert!(fidelity.is_empty());
    assert!(!fidelity.blocks_edits());
    fidelity.add_opaque_feature("drawing");
    fidelity.add_opaque_feature("drawing");
    fidelity.add_opaque_feature("pivot_table");
    fidelity.add_edit_blocker("digital signature");
    fidelity.add_edit_blocker("digital signature");
    fidelity.add_note("signed workbook");
    assert!(fidelity.blocks_edits());
    assert_eq!(fidelity.opaque_features(), ["drawing", "pivot_table"]);
    assert_eq!(fidelity.edit_blockers(), ["digital signature"]);
    assert_eq!(fidelity.notes(), ["signed workbook"]);

    let mut doc = document().with_fidelity(fidelity);
    let sheet = sheet_id("Sheet1");
    let before = doc.clone();
    let error = doc
        .apply_edit(DocumentEdit::set_value(
            sheet,
            addr("A1"),
            CellValue::boolean(true),
        ))
        .expect_err("blocked edit");
    assert!(matches!(error, DocumentError::UnsupportedEdit { .. }));
    assert!(error.to_string().contains("digital signature"));
    assert_eq!(doc, before);
    assert_eq!(doc.revision(), Revision::ZERO);

    doc.set_fidelity(FidelityReport::new());
    assert_eq!(
        doc.apply_edit(DocumentEdit::set_value(
            sheet_id("Sheet1"),
            addr("A1"),
            CellValue::boolean(true)
        )),
        Ok(EditOutcome::Applied)
    );
    doc.set_capabilities(WorkbookCapabilities::default());
    assert!(!doc.capabilities().has_tables);
}

#[test]
fn diagnostics_sort_deterministically_and_can_be_cleared() {
    let mut doc = document();
    let diagnostics = [
        Diagnostic::error(
            "TB-Z",
            DiagnosticCategory::Formula,
            "z",
            DiagnosticLocation::sheet("Sheet1"),
        ),
        Diagnostic::info(
            "TB-A",
            DiagnosticCategory::Validation,
            "a",
            DiagnosticLocation::sheet("Sheet1"),
        ),
    ];
    for diagnostic in diagnostics {
        doc.push_diagnostic(diagnostic);
    }
    assert_eq!(doc.diagnostics()[0].code, "TB-A");
    assert_eq!(doc.diagnostics()[1].code, "TB-Z");
    doc.clear_diagnostics();
    assert!(doc.diagnostics().is_empty());
}

#[test]
fn changeset_api_and_empty_document_behavior() {
    let mut changes = ChangeSet::new();
    assert!(changes.is_empty());
    assert_eq!(changes.len(), 0);
    assert_eq!(changes.dirty_sheets(), Vec::<SheetId>::new());
    assert!(changes.get(&sheet_id("Sheet1"), addr("A1")).is_none());
    assert!(!changes.contains_sheet(&sheet_id("Sheet1")));
    assert_eq!(changes.iter().count(), 0);

    let mut doc = document();
    let sheet = sheet_id("Sheet1");
    doc.apply_edit(DocumentEdit::set_value(
        sheet.clone(),
        addr("A1"),
        CellValue::number(1.0).expect("finite"),
    ))
    .expect("edit");
    changes = doc.changes().clone();
    assert_eq!(changes.len(), 1);
    assert!(changes.contains_sheet(&sheet));
    assert_eq!(changes.iter().count(), 1);
    assert!(changes.get(&sheet, addr("A1")).is_some());
}

#[test]
fn document_error_display_and_conversions_are_stable() {
    let errors = [
        DocumentError::UnknownSheet {
            sheet: sheet_id("Sheet1"),
        },
        DocumentError::UnsupportedStructuralChange {
            operation: "add_sheet",
        },
        DocumentError::RevisionOverflow,
        DocumentError::InvalidFormula {
            reason: "formula text cannot be empty",
        },
        DocumentError::ResourceLimitExceeded {
            limit: "max_cells",
            actual: 2,
            maximum: 1,
        },
    ];
    for error in errors {
        assert!(!error.to_string().is_empty());
    }
    let from_limit: DocumentError = crate::limits::LimitError::Zero { field: "max_cells" }.into();
    assert!(matches!(from_limit, DocumentError::Limit(_)));
    let from_workbook: DocumentError = crate::workbook::WorkbookError::NoSheets.into();
    assert!(matches!(from_workbook, DocumentError::Workbook(_)));
}

#[test]
fn calc_settings_round_trip_into_document_validation() {
    let mut workbook = workbook_with_sheet();
    workbook.set_calc_settings(
        CalcSettings::new()
            .with_mode(crate::workbook::CalcMode::Manual)
            .with_full_calc_on_load(true),
    );
    let doc =
        WorkbookDocument::new(package_with_archive(), workbook, Limits::default()).expect("doc");
    assert_eq!(
        doc.workbook().calc_settings().mode(),
        crate::workbook::CalcMode::Manual
    );
    assert!(doc.workbook().calc_settings().full_calc_on_load());
}
