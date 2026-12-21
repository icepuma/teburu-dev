//! Lossless OOXML/OPC package reading, detection, and package-level emission
//! for Teburu.
//!
//! This crate is the single owner of ZIP/OPC container plumbing for the
//! workspace (ADR-0015). It implements the preserve-then-patch foundation
//! (ADR-0001):
//!
//! - **F0 pass-through:** [`OoxmlPackage::emit_original`] / [`OoxmlPackage::emit`]
//!   return the original archive bytes exactly for an untouched package,
//!   including digitally signed packages. Encrypted entries fail during import.
//! - **F1 package emission:** dirty packages are emitted as valid OPC ZIPs in
//!   part order, raw-copying untouched entries from the original archive when
//!   possible and preserving raw payloads and ZIP metadata as far as the `zip`
//!   writer allows.
//! - **Hardened reading:** duplicate/case-conflicting names, absolute or
//!   traversal entry names, backslashes, encrypted entries, unsupported
//!   compression methods, CRC/size mismatches, and archive/entry/total-size
//!   limits are rejected with typed [`OoxmlError`] values. Nothing is ever
//!   extracted to the filesystem.
//! - **OPC metadata:** `[Content_Types].xml`, relationships streams, safe
//!   relative/absolute/external target resolution, workbook main-part
//!   discovery, workbook flavor/content type (`xlsx`/`xlsm`/`xltx`/`xltm`),
//!   strict vs transitional namespace detection, and capability/opaque-part
//!   reporting.
//! - **Read-only VBA payload access:** raw `vbaProject.bin` bytes are exposed
//!   through [`OoxmlPackage::vba_project`] and the core package helper, and are
//!   never rewritten.
//! - **Semantic import:** [`import_workbook`] parses the workbook main part,
//!   shared strings, worksheets (streaming cell/formula decoding), tables,
//!   defined names, calculation settings, and external-link references into
//!   the core [`teburu_core::Workbook`] model without mutating the package.
//!   [`import_document`] / [`OoxmlPackage::into_document`] wrap the imported
//!   model and untouched package in a [`teburu_core::WorkbookDocument`] with
//!   capability and fidelity reports.
//!
//! - **Lossless XML patching (F1):** [`patch_worksheet`] /
//!   [`WorksheetPatcher`] surgically edit worksheet XML bytes using raw byte
//!   spans over a hardened quick-xml scan. The XML declaration, whitespace,
//!   comments, PIs, CDATA/entity spellings, attribute order/quotes, namespace
//!   prefixes (transitional and strict SpreadsheetML, arbitrary prefixes), and
//!   every unrelated byte region are preserved exactly. Cell values use
//!   `n`/`inlineStr`/`b`/`e`, normal formulas use escaped `<f>` text, and
//!   `s`/`cm`/`vm`/unknown cell attributes are preserved. Rows/cells added to
//!   missing positions are inserted in sorted order and `<dimension>` is
//!   expanded when needed; unprovable implicit-order layouts fail closed.
//! - **Edited-workbook emission (F0/F1):** [`emit_document`] returns the exact
//!   original archive bytes when there are no committed edits (F0), otherwise
//!   patches only affected worksheet parts, updates workbook `calcPr`
//!   (`fullCalcOnLoad`/`forceFullCalc`) and removes stale `calcChain.xml` plus
//!   its relationship/content-type override for calc-affecting edits, and
//!   raw-copies all untouched parts (shared strings, styles, VBA project,
//!   charts, pivots, drawings, unmodeled XML/parts). The returned
//!   [`EmittedWorkbook`] carries an [`EmissionReport`] with modified parts,
//!   hashes, changed cells, preserved opaque features, and notes.
//! - **Own validators and semantic diff tools (M3-28):** [`validate`] provides
//!   structural OPC/content-type/relationship validation, hardened XML
//!   well-formedness and basic SpreadsheetML namespace/schema-order checks,
//!   normalized workbook summary snapshots/diffs, untouched-part SHA-256 hash
//!   comparison, and bounded token-level XML diffing with an intended-change
//!   whitelist.
//! - **Synthetic fixture builders (M3-26/M3-27):** [`fixtures`] provides
//!   deterministic builders for minimal and feature-rich
//!   `.xlsx`/`.xlsm`/`.xltx`/`.xltm` packages (transitional/strict, shared and
//!   rich strings, shared/array/data-table/dynamic formulas, tables, defined
//!   names, external links, multiple sheet kinds/visibility, comments,
//!   drawings/charts, pivots, DV/CF, connections/query tables, customXml,
//!   metadata, VBA/signature markers, unknown `extLst`, odd ZIP metadata,
//!   ZIP64) plus adversarial raw ZIP/OLE fixtures.
//!
//! # Current F1 scope and fail-closed boundaries
//!
//! Covered now: scalar cell value/formula/clear edits on ordinary worksheet
//! cells (including dates-as-numbers with preserved style indexes), XML token
//! preservation, sorted cell/row insertion, formula cached-value modes
//! ([`CachedValueMode`]), `calcPr` patching, and safe `calcChain` removal.
//! Fail-closed (typed errors, no bytes emitted): shared/array/data-table/
//! dynamic-array formula cells, editing cells owned by complex formulas,
//! malformed or non-worksheet XML, missing worksheet parts/relationships,
//! unprovable implicit row/cell ordering, signed-workbook edit blockers,
//! structural edits (F3: rows/columns/sheets), dynamic-array spill cache or
//! metadata writes, and unsupported XML encodings (only UTF-8/UTF-16 with or
//! without BOM are supported). New/edited strings are written as `inlineStr`
//! rather than modifying `sharedStrings.xml`; shared-string XML is preserved
//! byte-for-byte. Desktop-Excel "opens without repair" acceptance remains
//! deferred and is verified here only by our own structural/token checks and
//! re-import equivalence.
//!
//! # Examples
//!
//! ```
//! use teburu_core::Limits;
//! use teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind, read_package};
//!
//! # fn build_minimal_xlsx() -> Vec<u8> {
//! #     use std::io::{Cursor, Write};
//! #     use zip::write::SimpleFileOptions;
//! #     let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
//! #     let options = SimpleFileOptions::default();
//! #     let entries: [(&str, &[u8]); 5] = [
//! #         ("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#),
//! #         ("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
//! #         ("xl/workbook.xml", br#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#),
//! #         ("xl/worksheets/sheet1.xml", br#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"/>"#),
//! #         ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
//! #     ];
//! #     for (name, payload) in entries {
//! #         writer.start_file(name, options).expect("start");
//! #         writer.write_all(payload).expect("write");
//! #     }
//! #     writer.finish().expect("finish").into_inner()
//! # }
//! let bytes = build_minimal_xlsx();
//! let package = read_package(&bytes, &Limits::default()).expect("valid package");
//! assert_eq!(package.kind(), OoxmlWorkbookKind::Xlsx);
//! assert_eq!(package.namespace_flavor(), NamespaceFlavor::Transitional);
//! assert_eq!(package.emit().expect("emit"), bytes);
//! ```

#![forbid(unsafe_code)]

mod calc;
mod crc32;
mod detect;
mod emit;
mod error;
pub mod fixtures;
pub mod formula;
mod import;
mod info;
mod lossless;
mod opc;
mod options;
mod package;
mod part_store;
pub mod presentation;
mod reader;
pub mod styles;
pub mod validate;
mod worksheet;
mod writer;
mod xml;
mod xstring;

pub use detect::{
    CONTENT_TYPE_WORKBOOK_XLSB, CONTENT_TYPE_WORKBOOK_XLSM, CONTENT_TYPE_WORKBOOK_XLSX,
    CONTENT_TYPE_WORKBOOK_XLTM, CONTENT_TYPE_WORKBOOK_XLTX, FormatDetection,
    NAMESPACE_SPREADSHEETML_STRICT, NAMESPACE_SPREADSHEETML_TRANSITIONAL, NamespaceFlavor,
    OLE_CFB_MAGIC, OoxmlFormat, OoxmlWorkbookKind, detect_format,
};
pub use emit::{
    ChangedCell, ChangedCellKind, EmissionReport, EmittedWorkbook, EmittedWorkbookView,
    ModifiedPart, PartModificationKind, WriteComputedEligibility, WriteComputedIssue,
    check_write_computed_eligibility, emit_document, emit_document_borrowed,
    emit_document_with_default_options, emit_package_only,
};
pub use error::{OoxmlError, OoxmlResult};
pub use formula::{
    FormulaCellForm, FormulaEditClass, FormulaFormKind, FormulaInspection, FormulaMetadataInfo,
    apply_edit_safely, cached_value_kind_name, canonical_formula_text,
    convert_shared_formula_member, expand_shared_formula_member, inspect_formula_cells,
    validate_formula_metadata, write_computed_rejection,
};
pub use import::{import_document, import_workbook};
pub use info::{OoxmlCapabilities, OoxmlInfo};
pub use opc::{
    CONTENT_TYPES_STREAM, ContentTypes, OoxmlMetadata, OoxmlPartInfo, ROOT_RELATIONSHIPS_STREAM,
    Relationship, RelationshipSource, RelationshipTarget, Relationships,
    relationships_part_for_part, source_for_relationships_part,
};
pub use options::{CachedValueMode, EmitOptions};
pub use package::{OoxmlPackage, VbaProjectView, emit_original};
pub use part_store::{PartEntry, PartStore};
pub use reader::{
    ImportProfile, read_document_owned, read_document_profiled, read_package, read_package_owned,
};
pub use teburu_core::{VbaProjectMetadata, VbaProjectProtection};
pub use worksheet::{CellPatch, WorksheetPatcher, patch_worksheet, patch_worksheet_part};
pub use writer::emit_package;
