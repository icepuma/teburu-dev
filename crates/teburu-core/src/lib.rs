//! Core domain primitives for Teburu: deterministic identifiers, Excel addresses,
//! cell values and errors, date serial conversions, shared limits, diagnostics,
//! a self-contained SHA-256 implementation, sparse sheets, the semantic workbook
//! model, the OPC package model, and the workbook document lifecycle.
//!
//! `teburu-core` is target-agnostic (`std` only, zero external dependencies,
//! `unsafe` forbidden) and deterministic: it performs no ambient I/O, reads no
//! clock/RNG/locale, and exposes no randomized-map ordering. Higher-level crates
//! (`teburu-graph`, `teburu-formula`, `teburu-calc`, `teburu-runtime`,
//! `teburu-ooxml`, `teburu-wire`, `teburu-vba`) build on these primitives.
//!
//! # Modules
//!
//! - [`address`] — Excel grid limits, `CellAddr`, `CellRef`, ranges, sheet
//!   qualification/quoting, and 3D references with strict A1 parse/format.
//! - [`date`] — `DateSystem` (1900/1904), civil dates/times, Excel serial
//!   conversions including the 1900 leap-year bug and documented bounds policies.
//! - [`diagnostic`] — `Severity`, `DiagnosticCategory`, `DiagnosticLocation`, and
//!   `Diagnostic` with stable codes and deterministic ordering.
//! - [`document`] — `WorkbookDocument` lifecycle: package + semantic model,
//!   revisions, committed cell edits, `ChangeSet`, overlays, diagnostics, and
//!   capability/fidelity reports.
//! - [`ids`] — `WorkbookId`, `SheetId`, `NodeId`, `EdgeId` (domain-separated
//!   SHA-256 derived, prefixed lowercase hex) and `Revision`.
//! - [`limits`] — shared `Limits` defaults/builders/validation for package, model,
//!   calculation, runtime, capability, and VBA resource budgets.
//! - [`package`] — `PartName`, `PackagePart`, `Package`, ZIP entry metadata,
//!   original archive bytes, and dirty tracking (no ZIP/XML parsing).
//! - [`mod@sha256`] — dependency-free FIPS 180-4 SHA-256 hasher/helpers.
//! - [`sheet`] — deterministic sparse `SheetData`, `Cell`, `Formula`/`FormulaKind`,
//!   `Sheet`, kinds, and visibility.
//! - [`value`] — `CellValue`/`ScalarValue` and exhaustive `ExcelError` literals.
//! - [`workbook`] — semantic `Workbook` model: metadata, calculation settings,
//!   defined names, tables/columns, external links, and validation invariants.
//!
//! # Example
//!
//! ```
//! use teburu_core::{
//!     CellAddr, CellValue, Diagnostic, DiagnosticCategory, DiagnosticLocation,
//!     Revision, SheetId, WorkbookId,
//! };
//!
//! let workbook = WorkbookId::derive(&[b"example-workbook"]);
//! let sheet = SheetId::derive_for_workbook(&workbook, "Sheet1");
//! assert!(sheet.to_text().starts_with("sh_"));
//! assert_eq!(Revision::new(3).next(), Revision::new(4));
//!
//! let cell = CellAddr::parse_a1("B2").expect("valid address");
//! let value = CellValue::number(42.5).expect("finite number");
//! assert_eq!(value.as_number(), Some(42.5));
//!
//! let diagnostic = Diagnostic::warning(
//!     "TB-DEMO-001",
//!     DiagnosticCategory::Validation,
//!     "cell is blank",
//!     DiagnosticLocation::sheet_cell("Sheet1", cell),
//! );
//! assert_eq!(diagnostic.severity.as_str(), "warning");
//! ```
//!
//! # Document example
//!
//! ```
//! use teburu_core::{
//!     CellValue, DocumentEdit, EditOutcome, Limits, Package, PackagePart, PartName,
//!     Revision, Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookDocument,
//!     WorkbookId,
//! };
//!
//! let workbook_id = WorkbookId::derive(&[b"doc-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let mut workbook = Workbook::new(workbook_id);
//! workbook
//!     .add_sheet(Sheet::new(
//!         sheet_id.clone(),
//!         SheetName::new("Sheet1").expect("sheet name"),
//!         SheetKind::Worksheet,
//!     ))
//!     .expect("sheet added");
//! let package = Package::from_parts(
//!     vec![PackagePart::new(
//!         PartName::new("xl/workbook.xml").expect("part name"),
//!         b"<workbook/>".to_vec(),
//!     )],
//!     Some(b"original-archive".to_vec()),
//! )
//! .expect("package");
//! let mut document =
//!     WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
//! assert!(document.is_f0_eligible());
//! let edit = DocumentEdit::set_value(
//!     sheet_id,
//!     teburu_core::CellAddr::parse_a1("A1").expect("address"),
//!     CellValue::number(1.0).expect("finite"),
//! );
//! assert_eq!(document.apply_edit(edit), Ok(EditOutcome::Applied));
//! assert_eq!(document.revision(), Revision::new(1));
//! ```

#![forbid(unsafe_code)]

pub mod address;
pub mod date;
pub mod diagnostic;
pub mod document;
pub mod ids;
pub mod limits;
pub mod package;
pub mod sha256;
pub mod sheet;
pub mod value;
pub mod workbook;

pub use address::{
    AddressError, CellAddr, CellRef, ColumnRef, MAX_COLS, MAX_ROWS, MAX_SHEET_NAME_LEN,
    QualifiedCellRef, QualifiedRangeRef, RangeRef, RowRef, SheetName, SheetNameError,
    SheetQualifier, column_from_letters, column_to_letters,
};
pub use date::{
    CivilDate, CivilTime, DATE_1904_OFFSET, DateError, DateResult, DateSystem,
    EXCEL_1900_LEAP_DAY_SERIAL, MAX_SERIAL_1900, MAX_SERIAL_1904, MAX_YEAR, MIN_YEAR,
    days_in_month, is_leap_year,
};
pub use diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
pub use document::{
    BatchOutcome, CellChange, CellEdit, CellOverlay, ChangeSet, DocumentEdit, DocumentError,
    DocumentTransaction, EditOutcome, EditProtection, EmissionReadiness, FidelityReport,
    MAX_FORMULA_TEXT_BYTES, OverlayKind, SpillAnchorOutcome, SpillRangeInfo, StructuralChange,
    TransactionOutcome, WorkbookCapabilities, WorkbookDocument,
};
pub use ids::{
    EdgeId, ID_HEX_LEN, ID_SCHEME_VERSION, IdDomain, IdParseError, NodeId, Revision,
    RevisionParseError, SheetId, WorkbookId, derive_digest,
};
pub use limits::{LimitError, Limits, MIB};
pub use package::{
    CONTENT_TYPES_PART_NAME, CompressionMethod, Package, PackageError, PackagePart, PartName,
    PartNameError, PartRole, ROOT_RELATIONSHIPS_PART_NAME, VBA_PROJECT_PART_NAME,
    VbaProjectMetadata, VbaProjectProtection, ZipEntryMetadata,
};
pub use sha256::{DIGEST_LEN, Sha256, sha256, sha256_hex};
pub use sheet::{
    Cell, CellBounds, CellContent, Formula, FormulaKind, Sheet, SheetData, SheetDataError,
    SheetKind, SheetVisibility,
};
pub use value::{CellValue, ExcelError, ExcelErrorParseError, ScalarValue, ValueError};
pub use workbook::{
    CalcMode, CalcSettings, DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink,
    ExternalTargetMode, MAX_NAME_LEN, Table, TableColumn, Workbook, WorkbookError,
    WorkbookMetadata,
};
