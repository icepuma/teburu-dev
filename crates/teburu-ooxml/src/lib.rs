//! Lossless OOXML/OPC package reading, detection, and package-level emission
//! for Teburu.
//!
//! This crate is the single owner of ZIP/OPC container plumbing for the
//! workspace (ADR-0015). It implements the preserve-then-patch foundation
//! (ADR-0001):
//!
//! - **F0 pass-through:** [`OoxmlPackage::emit_original`] / [`OoxmlPackage::emit`]
//!   return the original archive bytes exactly for an untouched package,
//!   including encrypted or digitally signed archives.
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
//! Formula text and references are preserved verbatim without AST parsing in
//! this crate; XML patching, cell/formula mutation, and emission of edits are
//! later milestones.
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

mod crc32;
mod detect;
mod error;
mod import;
mod info;
mod opc;
mod package;
mod reader;
mod writer;
mod xml;

pub use detect::{
    CONTENT_TYPE_WORKBOOK_XLSB, CONTENT_TYPE_WORKBOOK_XLSM, CONTENT_TYPE_WORKBOOK_XLSX,
    CONTENT_TYPE_WORKBOOK_XLTM, CONTENT_TYPE_WORKBOOK_XLTX, FormatDetection,
    NAMESPACE_SPREADSHEETML_STRICT, NAMESPACE_SPREADSHEETML_TRANSITIONAL, NamespaceFlavor,
    OLE_CFB_MAGIC, OoxmlFormat, OoxmlWorkbookKind, detect_format,
};
pub use error::{OoxmlError, OoxmlResult};
pub use import::{import_document, import_workbook};
pub use info::{OoxmlCapabilities, OoxmlInfo};
pub use opc::{
    CONTENT_TYPES_STREAM, ContentTypes, OoxmlMetadata, OoxmlPartInfo, ROOT_RELATIONSHIPS_STREAM,
    Relationship, RelationshipSource, RelationshipTarget, Relationships,
    relationships_part_for_part, source_for_relationships_part,
};
pub use package::{OoxmlPackage, VbaProjectView, emit_original};
pub use reader::{read_package, read_package_owned};
pub use writer::emit_package;
