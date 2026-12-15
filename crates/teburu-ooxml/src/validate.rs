//! Own structural validators, normalized semantic snapshots, and lossless
//! comparison tools (M3-28).
//!
//! No external OOXML engine is consulted. The tools here are deliberately
//! built from our own parser primitives and ECMA-376/ISO 29500 invariants:
//!
//! - [`validate_package`] / [`validate_bytes`] check OPC content-type and
//!   relationship integrity, XML well-formedness (DTD-free and depth-bounded),
//!   and basic SpreadsheetML namespace/schema-order rules, returning a typed
//!   [`ValidationReport`] with errors and warnings.
//! - [`summarize_package`] / [`summarize_workbook`] produce a normalized
//!   [`WorkbookSummary`] covering sheets, cells, formulas, defined names,
//!   tables, external links, and calculation settings, and [`diff_summaries`]
//!   compares two snapshots deterministically.
//! - [`package_part_hashes`] / [`diff_package_parts`] compare raw part payload
//!   SHA-256 digests so callers can prove untouched parts stayed byte-identical.
//! - [`tokenize_xml`] / [`diff_xml_tokens`] / [`verify_xml_diff`] perform a
//!   bounded token-level XML diff with byte spans and an intended-change
//!   whitelist.
//!
//! # Strictness and limitations
//!
//! These validators are **own structural checks**, not a substitute for the
//! deferred desktop-Excel "opens without repair" acceptance gate. Schema-order
//! checks cover the workbook, worksheet, and table top-level child sequences
//! and known SpreadsheetML root elements; DrawingML/chart/pivot bodies are
//! checked for XML well-formedness only. XML token diffing supports UTF-8
//! (with or without BOM) and rejects UTF-16 input fail-closed.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use quick_xml::events::Event;
use teburu_core::{
    CalcMode, CellAddr, CellValue, DateSystem, DefinedNameScope, ExternalTargetMode, FormulaKind,
    Limits, Package, SheetKind, SheetVisibility, Workbook, WorkbookDocument, sha256_hex,
};

use crate::detect::{NamespaceFlavor, OoxmlWorkbookKind};
use crate::error::{OoxmlError, OoxmlResult};
use crate::import::import_workbook;
use crate::opc::{
    CONTENT_TYPES_STREAM, RelationshipSource, RelationshipTarget, parse_content_types,
    parse_relationships, source_for_relationships_part,
};
use crate::package::OoxmlPackage;
use crate::worksheet::{NamespaceScope, is_spreadsheet_namespace, split_qname};
use crate::xml::visit_xml_events;

const EXCEL_MACRO_NS: &str = "http://schemas.microsoft.com/office/excel/2006/main";

/// Severity of a [`ValidationIssue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValidationSeverity {
    /// Structural error: the package violates an OPC/SpreadsheetML invariant.
    Error,
    /// Non-fatal warning (for example a missing optional skeleton element or a
    /// namespace flavor mismatch that can still be parsed).
    Warning,
}

impl ValidationSeverity {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

impl std::fmt::Display for ValidationSeverity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One typed validation finding with a stable code, affected part, and detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    /// Error or warning severity.
    pub severity: ValidationSeverity,
    /// Stable machine-readable issue code (for example `OPC_READ`,
    /// `MISSING_CONTENT_TYPES`, `RELATIONSHIPS_INVALID`, `XML_MALFORMED`,
    /// `DTD_FORBIDDEN`, `NAMESPACE_INVALID`, `SCHEMA_ORDER`).
    pub code: &'static str,
    /// Affected canonical part name, when known.
    pub part: Option<String>,
    /// Human-readable diagnostic detail.
    pub detail: String,
    /// Raw byte offset inside the part, when known.
    pub offset: Option<u64>,
}

impl ValidationIssue {
    /// Returns whether this issue is an error.
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self.severity, ValidationSeverity::Error)
    }

    /// Returns whether this issue is a warning.
    #[must_use]
    pub const fn is_warning(&self) -> bool {
        matches!(self.severity, ValidationSeverity::Warning)
    }
}

impl std::fmt::Display for ValidationIssue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} [{}]", self.severity, self.code)?;
        if let Some(part) = &self.part {
            write!(formatter, " {part}")?;
        }
        if let Some(offset) = self.offset {
            write!(formatter, " @{offset}")?;
        }
        write!(formatter, ": {}", self.detail)
    }
}

/// Typed validation report split into errors and warnings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidationReport {
    errors: Vec<ValidationIssue>,
    warnings: Vec<ValidationIssue>,
}

impl ValidationReport {
    /// Creates an empty report.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Returns whether the validated input had no errors (warnings may exist).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// Returns all error issues in deterministic order.
    #[must_use]
    pub fn errors(&self) -> &[ValidationIssue] {
        &self.errors
    }

    /// Returns all warning issues in deterministic order.
    #[must_use]
    pub fn warnings(&self) -> &[ValidationIssue] {
        &self.warnings
    }

    /// Iterates errors first, then warnings, in deterministic order.
    pub fn issues(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.errors.iter().chain(self.warnings.iter())
    }

    /// Returns the number of errors.
    #[must_use]
    pub fn error_count(&self) -> usize {
        self.errors.len()
    }

    /// Returns the number of warnings.
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.warnings.len()
    }

    /// Returns whether any issue (error or warning) has `code`.
    #[must_use]
    pub fn has_code(&self, code: &str) -> bool {
        self.issues().any(|issue| issue.code == code)
    }

    /// Returns stable codes of all errors in deterministic order.
    #[must_use]
    pub fn error_codes(&self) -> Vec<&'static str> {
        self.errors.iter().map(|issue| issue.code).collect()
    }

    /// Appends an error issue.
    pub fn push_error(
        &mut self,
        code: &'static str,
        part: Option<String>,
        detail: impl Into<String>,
    ) {
        self.errors.push(ValidationIssue {
            severity: ValidationSeverity::Error,
            code,
            part,
            detail: detail.into(),
            offset: None,
        });
    }

    /// Appends a warning issue.
    pub fn push_warning(
        &mut self,
        code: &'static str,
        part: Option<String>,
        detail: impl Into<String>,
    ) {
        self.warnings.push(ValidationIssue {
            severity: ValidationSeverity::Warning,
            code,
            part,
            detail: detail.into(),
            offset: None,
        });
    }

    /// Appends an issue with an explicit raw byte offset.
    pub fn push_error_at(
        &mut self,
        code: &'static str,
        part: String,
        offset: u64,
        detail: impl Into<String>,
    ) {
        self.errors.push(ValidationIssue {
            severity: ValidationSeverity::Error,
            code,
            part: Some(part),
            detail: detail.into(),
            offset: Some(offset),
        });
    }

    /// Merges all issues from `other` into this report.
    pub fn merge(&mut self, other: Self) {
        self.errors.extend(other.errors);
        self.warnings.extend(other.warnings);
        self.sort();
    }

    fn sort(&mut self) {
        let key = |issue: &ValidationIssue| {
            (
                issue.part.clone().unwrap_or_default(),
                issue.offset.unwrap_or(0),
                issue.code,
                issue.detail.clone(),
            )
        };
        self.errors.sort_by_key(key);
        self.warnings.sort_by_key(key);
    }
}

/// Maps an [`OoxmlError`] to a stable validation issue code.
#[must_use]
pub fn error_issue_code(error: &OoxmlError) -> &'static str {
    match error {
        OoxmlError::NotZip => "OPC_NOT_ZIP",
        OoxmlError::OleOrEncryptedContainer => "OPC_OLE_OR_ENCRYPTED",
        OoxmlError::InvalidArchive { .. } => "OPC_INVALID_ARCHIVE",
        OoxmlError::EmptyArchive => "OPC_EMPTY_ARCHIVE",
        OoxmlError::ArchiveTooLarge { .. } => "LIMIT_ARCHIVE_BYTES",
        OoxmlError::TooManyEntries { .. } => "LIMIT_ENTRY_COUNT",
        OoxmlError::PartTooLarge { .. } => "LIMIT_ENTRY_BYTES",
        OoxmlError::TotalUncompressedTooLarge { .. } => "LIMIT_UNCOMPRESSED_BYTES",
        OoxmlError::AllocationFailed { .. } => "OPC_ALLOCATION_FAILED",
        OoxmlError::InvalidLimits { .. } => "INVALID_LIMITS",
        OoxmlError::EncryptedEntry { .. } => "ZIP_ENCRYPTED_ENTRY",
        OoxmlError::UnsupportedCompression { .. } => "ZIP_UNSUPPORTED_COMPRESSION",
        OoxmlError::CrcMismatch { .. } => "ZIP_CRC_MISMATCH",
        OoxmlError::SizeMismatch { .. } => "ZIP_SIZE_MISMATCH",
        OoxmlError::InvalidPartName { .. } => "OPC_INVALID_PART_NAME",
        OoxmlError::DuplicateZipEntry | OoxmlError::DuplicatePart { .. } => "OPC_DUPLICATE_PART",
        OoxmlError::CaseConflict { .. } => "OPC_CASE_CONFLICT",
        OoxmlError::MissingContentTypes => "MISSING_CONTENT_TYPES",
        OoxmlError::MissingRootRelationships => "MISSING_ROOT_RELS",
        OoxmlError::MissingWorkbookPart => "MISSING_WORKBOOK_PART",
        OoxmlError::MissingWorkbookContentType { .. } => "MISSING_WORKBOOK_CONTENT_TYPE",
        OoxmlError::UnsupportedWorkbookContentType { .. } => "UNSUPPORTED_WORKBOOK_CONTENT_TYPE",
        OoxmlError::BinaryWorkbookUnsupported => "XLSB_UNSUPPORTED",
        OoxmlError::Xml { .. } => "XML_MALFORMED",
        OoxmlError::UnsupportedXmlEncoding { .. } => "XML_ENCODING",
        OoxmlError::XmlDepthExceeded { .. } => "XML_DEPTH",
        OoxmlError::DtdForbidden { .. } => "DTD_FORBIDDEN",
        OoxmlError::DuplicateContentTypeDefault { .. }
        | OoxmlError::DuplicateContentTypeOverride { .. }
        | OoxmlError::InvalidContentTypeEntry { .. }
        | OoxmlError::ContentTypeOverrideMissingPart { .. } => "CONTENT_TYPES",
        OoxmlError::InvalidRelationships { .. }
        | OoxmlError::DuplicateRelationshipId { .. }
        | OoxmlError::InvalidRelationship { .. }
        | OoxmlError::InvalidRelationshipTarget { .. }
        | OoxmlError::MissingRelationshipTarget { .. }
        | OoxmlError::AmbiguousWorkbookRelationship { .. } => "RELATIONSHIPS",
        OoxmlError::EmptyPackage
        | OoxmlError::PartNotFound { .. }
        | OoxmlError::InvalidEntryMetadata { .. }
        | OoxmlError::InvalidWorkbook { .. }
        | OoxmlError::InvalidWorksheet { .. }
        | OoxmlError::InvalidSharedStrings { .. }
        | OoxmlError::InvalidTable { .. }
        | OoxmlError::InvalidExternalLink { .. }
        | OoxmlError::SharedStringOutOfRange { .. }
        | OoxmlError::CellLimitExceeded { .. }
        | OoxmlError::Workbook { .. }
        | OoxmlError::Document { .. }
        | OoxmlError::UnsupportedEdit { .. }
        | OoxmlError::InvalidCellValue { .. }
        | OoxmlError::InvalidFormula { .. }
        | OoxmlError::SharedFormulaConflict { .. }
        | OoxmlError::VbaProjectReadOnly { .. }
        | OoxmlError::ExportTooLarge { .. }
        | OoxmlError::WriteFailed { .. }
        | OoxmlError::DiffLimitExceeded { .. } => "OOXML_ERROR",
    }
}

fn issue_from_error(part: Option<String>, error: &OoxmlError) -> ValidationIssue {
    let offset = match error {
        OoxmlError::Xml { offset, .. } => Some(*offset),
        _ => None,
    };
    ValidationIssue {
        severity: ValidationSeverity::Error,
        code: error_issue_code(error),
        part: match error {
            OoxmlError::Xml { part, .. }
            | OoxmlError::UnsupportedXmlEncoding { part, .. }
            | OoxmlError::XmlDepthExceeded { part, .. }
            | OoxmlError::DtdForbidden { part }
            | OoxmlError::InvalidPartName { name: part, .. }
            | OoxmlError::PartTooLarge { part, .. } => Some(part.clone()),
            _ => part,
        },
        detail: error.to_string(),
        offset,
    }
}

/// Validates raw OOXML archive bytes and returns a typed report.
///
/// Archive/package read failures are reported as errors with stable codes
/// derived from the typed [`OoxmlError`]. Successful reads are further checked
/// by [`validate_package`].
#[must_use]
pub fn validate_bytes(bytes: &[u8], limits: &Limits) -> ValidationReport {
    let mut report = ValidationReport::new();
    if let Err(error) = limits.validate() {
        report.push_error("INVALID_LIMITS", None, format!("invalid limits: {error}"));
        return report;
    }
    match crate::read_package(bytes, limits) {
        Ok(package) => validate_package(&package, limits),
        Err(error) => {
            report.errors.push(issue_from_error(None, &error));
            report.sort();
            report
        }
    }
}

/// Validates a parsed [`OoxmlPackage`] structurally.
///
/// Checks:
/// - part-name uniqueness/case conflicts and resource limits;
/// - `[Content_Types].xml` parseability, overrides targeting existing parts,
///   and an effective content type for every part;
/// - relationships streams parseability, duplicate ids, source/owner
///   consistency, and internal target existence;
/// - XML well-formedness (DTD-free, bounded depth/encoding) for every XML
///   part;
/// - basic SpreadsheetML root element, namespace flavor, and schema-order
///   checks for workbook/worksheet/table parts.
#[must_use]
pub fn validate_package(package: &OoxmlPackage, limits: &Limits) -> ValidationReport {
    let mut report = ValidationReport::new();
    if let Err(error) = limits.validate() {
        report.push_error("INVALID_LIMITS", None, format!("invalid limits: {error}"));
        return report;
    }

    let core = package.package();
    if core.is_empty() {
        report.push_error("OPC_EMPTY_PACKAGE", None, "package contains no parts");
        return report;
    }
    if core.len() > limits.max_archive_entries as usize {
        report.push_error(
            "LIMIT_ENTRY_COUNT",
            None,
            format!(
                "package has {} parts, exceeding limit {}",
                core.len(),
                limits.max_archive_entries
            ),
        );
    }

    let mut total_size: u64 = 0;
    let mut folded_names: BTreeSet<String> = BTreeSet::new();
    let mut canonical_names: BTreeMap<String, String> = BTreeMap::new();
    for part in core.parts() {
        let name = part.name().to_string();
        let folded = name.to_ascii_lowercase();
        if let Some(existing) = folded_names.get(&folded) {
            if existing == &folded {
                let existing_name = canonical_names
                    .get(&folded)
                    .cloned()
                    .unwrap_or_else(|| name.clone());
                if existing_name == name {
                    report.push_error(
                        "OPC_DUPLICATE_PART",
                        Some(name.clone()),
                        "duplicate package part name",
                    );
                } else {
                    report.push_error(
                        "OPC_CASE_CONFLICT",
                        Some(name.clone()),
                        format!("part name conflicts by case with {existing_name:?}"),
                    );
                }
            }
        } else {
            folded_names.insert(folded.clone());
            canonical_names.insert(folded, name.clone());
        }

        let size = part.payload().len() as u64;
        if size > limits.max_entry_bytes {
            report.push_error(
                "LIMIT_ENTRY_BYTES",
                Some(name.clone()),
                format!("part size {size} exceeds limit {}", limits.max_entry_bytes),
            );
        }
        total_size = total_size.saturating_add(size);
        if total_size > limits.max_uncompressed_bytes {
            report.push_error(
                "LIMIT_UNCOMPRESSED_BYTES",
                Some(name.clone()),
                format!(
                    "cumulative part size {total_size} exceeds limit {}",
                    limits.max_uncompressed_bytes
                ),
            );
        }
    }

    if core.content_types_part().is_none() {
        report.push_error(
            "MISSING_CONTENT_TYPES",
            Some(CONTENT_TYPES_STREAM.to_owned()),
            "required [Content_Types].xml part is absent",
        );
    }

    let content_types_part = core.part_by_name(CONTENT_TYPES_STREAM);
    let parsed_content_types = content_types_part.and_then(|part| {
        match parse_content_types(CONTENT_TYPES_STREAM, part.payload(), limits) {
            Ok(content_types) => Some(content_types),
            Err(error) => {
                report.errors.push(issue_from_error(
                    Some(CONTENT_TYPES_STREAM.to_owned()),
                    &error,
                ));
                None
            }
        }
    });

    if let Some(content_types) = &parsed_content_types {
        for override_part in content_types.overrides().keys() {
            if !core.contains(override_part) {
                report.push_error(
                    "CONTENT_TYPE_OVERRIDE_MISSING_PART",
                    Some(CONTENT_TYPES_STREAM.to_owned()),
                    format!("content-type override references missing part '{override_part}'"),
                );
            }
        }
        for part in core.parts() {
            if part.name().as_str() == CONTENT_TYPES_STREAM {
                continue;
            }
            if content_types.content_type_for(part.name()).is_none() {
                report.push_error(
                    "CONTENT_TYPE_MISSING",
                    Some(part.name().to_string()),
                    "part has no effective content type (no override or extension default)",
                );
            }
        }
    }

    let mut root_relationships_found = false;
    for part in core.parts() {
        let name = part.name().to_string();
        let is_rels_candidate =
            source_for_relationships_part(part.name()).is_some() || name.ends_with(".rels");
        if !is_rels_candidate {
            continue;
        }
        let Some(source) = source_for_relationships_part(part.name()) else {
            report.push_error(
                "RELATIONSHIPS_SOURCE_INVALID",
                Some(name.clone()),
                "relationships part name does not map to a package or part source",
            );
            continue;
        };
        if let RelationshipSource::Part(owner) = &source
            && !core.contains(owner)
        {
            report.push_error(
                "RELATIONSHIPS_OWNER_MISSING",
                Some(name.clone()),
                format!("relationships stream owner part '{owner}' is missing"),
            );
        }
        if matches!(source, RelationshipSource::Package) {
            root_relationships_found = true;
        }
        match parse_relationships(part.name(), source, part.payload(), limits) {
            Ok(relationships) => {
                for relationship in relationships.items() {
                    match relationship.target() {
                        RelationshipTarget::Internal(target) => {
                            if !core.contains(target) {
                                report.push_error(
                                    "RELATIONSHIP_TARGET_MISSING",
                                    Some(name.clone()),
                                    format!(
                                        "relationship '{}' targets missing part '{target}'",
                                        relationship.id()
                                    ),
                                );
                            }
                        }
                        RelationshipTarget::External(target) => {
                            if target.is_empty() {
                                report.push_error(
                                    "RELATIONSHIPS_INVALID",
                                    Some(name.clone()),
                                    format!(
                                        "relationship '{}' has an empty external target",
                                        relationship.id()
                                    ),
                                );
                            }
                        }
                    }
                }
            }
            Err(error) => {
                report
                    .errors
                    .push(issue_from_error(Some(name.clone()), &error));
            }
        }
    }
    if !root_relationships_found {
        report.push_error(
            "MISSING_ROOT_RELS",
            Some("_rels/.rels".to_owned()),
            "required package relationships stream _rels/.rels is absent",
        );
    }

    if let Some(workbook_part) = core
        .parts()
        .iter()
        .find(|part| package.workbook_part() == part.name())
    {
        if let Some(content_type) = parsed_content_types
            .as_ref()
            .and_then(|types| types.content_type_for(workbook_part.name()))
            && OoxmlWorkbookKind::from_content_type(content_type).is_none()
            && content_type != crate::detect::CONTENT_TYPE_WORKBOOK_XLSB
        {
            report.push_error(
                "UNSUPPORTED_WORKBOOK_CONTENT_TYPE",
                Some(workbook_part.name().to_string()),
                format!("unsupported workbook content type '{content_type}'"),
            );
        }
    } else {
        report.push_error(
            "MISSING_WORKBOOK_PART",
            Some(package.workbook_part().to_string()),
            "resolved workbook main part is absent from the package",
        );
    }

    let flavor = package.namespace_flavor();
    for part in core.parts() {
        let name = part.name().to_string();
        let payload = part.payload();
        let is_rels = source_for_relationships_part(part.name()).is_some()
            || some_rels_candidate(name.as_str());
        let is_xml = !is_rels && is_xml_payload(name.as_str(), part.content_type());
        let expectation =
            classify_expectation(package, part.name(), part.content_type(), is_rels, is_xml);
        if !is_xml && !is_rels && expectation.is_none() {
            continue;
        }
        inspect_part_xml(
            &mut report,
            package,
            &name,
            payload,
            limits,
            flavor,
            expectation,
        );
    }

    report.sort();
    report
}

fn some_rels_candidate(name: &str) -> bool {
    name.ends_with(".rels")
}

fn is_xml_payload(name: &str, content_type: Option<&str>) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".bin")
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".emf")
        || lower.ends_with(".wmf")
        || lower.ends_with(".tif")
        || lower.ends_with(".tiff")
    {
        return false;
    }
    if lower.ends_with(".xml")
        || lower.ends_with(".rels")
        || lower.ends_with(".vml")
        || lower.ends_with(".svg")
    {
        return true;
    }
    content_type.is_some_and(|content_type| {
        let lower = content_type.trim().to_ascii_lowercase();
        lower.ends_with("xml") || lower.ends_with("+xml") || lower == "text/xml"
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SchemaKind {
    None,
    Workbook,
    Worksheet,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartExpectation {
    ContentTypes,
    Relationships,
    Spreadsheet {
        expected_local: &'static str,
        schema: SchemaKind,
    },
}

fn classify_expectation(
    package: &OoxmlPackage,
    part_name: &teburu_core::PartName,
    content_type: Option<&str>,
    is_rels: bool,
    is_xml: bool,
) -> Option<PartExpectation> {
    if !is_xml && !is_rels {
        return None;
    }
    if part_name.as_str() == CONTENT_TYPES_STREAM {
        return Some(PartExpectation::ContentTypes);
    }
    if is_rels {
        return Some(PartExpectation::Relationships);
    }
    let lower_name = part_name.as_str().to_ascii_lowercase();
    let lower_ct = content_type.unwrap_or_default().to_ascii_lowercase();
    if part_name == package.workbook_part() {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "workbook",
            schema: SchemaKind::Workbook,
        });
    }
    if lower_name.starts_with("xl/worksheets/") || lower_ct.contains("spreadsheetml.worksheet+xml")
    {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "worksheet",
            schema: SchemaKind::Worksheet,
        });
    }
    if lower_name.starts_with("xl/chartsheets/") || lower_ct.contains("chartsheet") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "chartsheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/dialogsheets/") || lower_ct.contains("dialogsheet") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "dialogsheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/macrosheets/") || lower_ct.contains("macrosheet") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "macrosheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/sharedstrings.xml" || lower_ct.contains("sharedstrings+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "sst",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/styles.xml" || lower_ct.contains("spreadsheetml.styles+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "styleSheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/tables/") || lower_ct.contains("spreadsheetml.table+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "table",
            schema: SchemaKind::Table,
        });
    }
    if lower_name.starts_with("xl/externallinks/") || lower_ct.contains("externallink+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "externalLink",
            schema: SchemaKind::None,
        });
    }
    if (lower_name.starts_with("xl/comments") && lower_name.ends_with(".xml"))
        || lower_ct.contains("spreadsheetml.comments+xml")
    {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "comments",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/metadata.xml"
        || lower_name == "xl/sheetmetadata.xml"
        || lower_ct.contains("sheetmetadata+xml")
    {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "metadata",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/connections.xml" || lower_ct.contains("connections+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "connections",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/querytables/") || lower_ct.contains("querytable+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "queryTable",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/pivottables/") || lower_ct.contains("pivottable+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "pivotTableDefinition",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/pivotcache/")
        || lower_ct.contains("pivotcachedefinition")
        || lower_ct.contains("pivotcacherecords")
    {
        let expected_local = if lower_name.contains("records") || lower_ct.contains("records") {
            "pivotCacheRecords"
        } else {
            "pivotCacheDefinition"
        };
        return Some(PartExpectation::Spreadsheet {
            expected_local,
            schema: SchemaKind::None,
        });
    }
    None
}

fn inspect_part_xml(
    report: &mut ValidationReport,
    package: &OoxmlPackage,
    part: &str,
    xml: &[u8],
    limits: &Limits,
    flavor: NamespaceFlavor,
    expectation: Option<PartExpectation>,
) {
    let mut scope = NamespaceScope::new();
    let mut root: Option<(String, Option<String>, Option<String>)> = None;
    let mut last_rank: Option<usize> = None;
    let mut last_local: Option<String> = None;
    let mut seen_known: BTreeSet<&'static str> = BTreeSet::new();
    let mut saw_sheet_data = false;
    let schema = expectation
        .and_then(|expectation| match expectation {
            PartExpectation::Spreadsheet { schema, .. } => Some(schema),
            _ => None,
        })
        .unwrap_or(SchemaKind::None);
    let check_schema = schema != SchemaKind::None;

    let result = visit_xml_events(part, xml, limits, |event, depth, span| {
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                scope.push_frame(part, element, span.raw_start)?;
                let raw_name = element.name().into_inner().to_owned();
                let (prefix, local) = split_qname(part, &raw_name, span.raw_start)?;
                let namespace = match &prefix {
                    Some(prefix) => scope.resolve(prefix),
                    None => scope.resolve(""),
                };
                if depth == 1 {
                    root = Some((local.clone(), namespace.clone(), Some(raw_name)));
                    if let Some(expectation) = expectation {
                        check_root(
                            report,
                            package,
                            part,
                            expectation,
                            &local,
                            namespace.as_deref(),
                            flavor,
                        );
                    }
                } else if depth == 2 {
                    if local == "sheetData" {
                        saw_sheet_data = true;
                    }
                    if check_schema {
                        check_schema_child(
                            report,
                            part,
                            schema,
                            &local,
                            &mut last_rank,
                            &mut last_local,
                            &mut seen_known,
                        );
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
            }
            Event::End(_) => {
                scope.pop_frame();
            }
            _ => {}
        }
        Ok(())
    });

    if let Err(error) = result {
        report
            .errors
            .push(issue_from_error(Some(part.to_owned()), &error));
        return;
    }

    match expectation {
        Some(PartExpectation::ContentTypes) => {
            if let Some((local, namespace, _)) = &root
                && (local != "Types"
                    || namespace.as_deref()
                        != Some("http://schemas.openxmlformats.org/package/2006/content-types"))
            {
                report.push_error(
                    "NAMESPACE_INVALID",
                    Some(part.to_owned()),
                    format!(
                        "content-types root must be <Types> in the OPC content-types namespace, found <{local}> with namespace {namespace:?}"
                    ),
                );
            }
        }
        Some(PartExpectation::Relationships) => {
            if let Some((local, namespace, _)) = &root
                && (local != "Relationships"
                    || namespace.as_deref()
                        != Some("http://schemas.openxmlformats.org/package/2006/relationships"))
            {
                report.push_error(
                    "NAMESPACE_INVALID",
                    Some(part.to_owned()),
                    format!(
                        "relationships root must be <Relationships> in the OPC relationships namespace, found <{local}> with namespace {namespace:?}"
                    ),
                );
            }
        }
        _ => {}
    }

    if schema == SchemaKind::Worksheet && !saw_sheet_data {
        report.push_warning(
            "MISSING_SHEET_DATA",
            Some(part.to_owned()),
            "worksheet has no <sheetData> child; empty worksheets may still import",
        );
    }
}

fn check_root(
    report: &mut ValidationReport,
    package: &OoxmlPackage,
    part: &str,
    expectation: PartExpectation,
    local: &str,
    namespace: Option<&str>,
    flavor: NamespaceFlavor,
) {
    let PartExpectation::Spreadsheet {
        expected_local,
        schema,
    } = expectation
    else {
        return;
    };
    let _ = schema;
    if local != expected_local {
        report.push_error(
            "UNEXPECTED_ROOT_ELEMENT",
            Some(part.to_owned()),
            format!("expected <{expected_local}> root element, found <{local}>"),
        );
    }
    let macro_sheet_namespace = expected_local == "macrosheet" && namespace == Some(EXCEL_MACRO_NS);
    if !is_spreadsheet_namespace(namespace) && !macro_sheet_namespace {
        report.push_error(
            "NAMESPACE_INVALID",
            Some(part.to_owned()),
            format!("expected SpreadsheetML transitional or strict namespace, found {namespace:?}"),
        );
        return;
    }
    if macro_sheet_namespace {
        return;
    }
    let actual = NamespaceFlavor::from_namespace(namespace);
    if flavor != NamespaceFlavor::Unknown && actual != NamespaceFlavor::Unknown && actual != flavor
    {
        report.push_warning(
            "NAMESPACE_FLAVOR_MISMATCH",
            Some(part.to_owned()),
            format!(
                "part uses {} SpreadsheetML namespace but workbook is {}",
                actual.as_str(),
                package.namespace_flavor().as_str()
            ),
        );
    }
}

fn schema_order(kind: SchemaKind) -> &'static [&'static str] {
    match kind {
        SchemaKind::Workbook => &[
            "fileVersion",
            "fileSharing",
            "workbookPr",
            "workbookProtection",
            "bookViews",
            "sheets",
            "functionGroups",
            "externalReferences",
            "definedNames",
            "calcPr",
            "oleSize",
            "customWorkbookViews",
            "pivotCaches",
            "smartTagPr",
            "smartTagTypes",
            "webPublishing",
            "fileRecoveryPr",
            "webPublishObjects",
            "extLst",
        ],
        SchemaKind::Worksheet => &[
            "sheetPr",
            "dimension",
            "sheetViews",
            "sheetFormatPr",
            "cols",
            "sheetData",
            "sheetCalcPr",
            "sheetProtection",
            "protectedRanges",
            "scenarios",
            "autoFilter",
            "sortState",
            "dataConsolidate",
            "customSheetViews",
            "mergeCells",
            "phoneticPr",
            "conditionalFormatting",
            "dataValidations",
            "hyperlinks",
            "printOptions",
            "pageMargins",
            "pageSetup",
            "headerFooter",
            "rowBreaks",
            "colBreaks",
            "customProperties",
            "cellWatches",
            "ignoredErrors",
            "smartTags",
            "drawing",
            "legacyDrawing",
            "legacyDrawingHF",
            "picture",
            "oleObjects",
            "controls",
            "webPublishItems",
            "tableParts",
            "extLst",
        ],
        SchemaKind::Table => &[
            "autoFilter",
            "sortState",
            "tableColumns",
            "tableStyleInfo",
            "extLst",
        ],
        SchemaKind::None => &[],
    }
}

fn is_repeatable_schema_child(kind: SchemaKind, local: &str) -> bool {
    matches!(kind, SchemaKind::Worksheet) && matches!(local, "conditionalFormatting")
}

fn check_schema_child(
    report: &mut ValidationReport,
    part: &str,
    kind: SchemaKind,
    local: &str,
    last_rank: &mut Option<usize>,
    last_local: &mut Option<String>,
    seen_known: &mut BTreeSet<&'static str>,
) {
    let order = schema_order(kind);
    let Some(rank) = order.iter().position(|candidate| *candidate == local) else {
        // Unknown/extension children (for example mc:AlternateContent) are left
        // to their own namespace/extension validation.
        return;
    };
    let known = order[rank];
    if !is_repeatable_schema_child(kind, local) && !seen_known.insert(known) {
        report.push_error(
            "SCHEMA_DUPLICATE_ELEMENT",
            Some(part.to_owned()),
            format!("element <{local}> appears more than once"),
        );
    }
    if let Some(previous_rank) = *last_rank
        && rank < previous_rank
    {
        report.push_error(
            "SCHEMA_ORDER",
            Some(part.to_owned()),
            format!(
                "element <{local}> appears after <{}> but SpreadsheetML schema order requires it earlier",
                last_local.as_deref().unwrap_or("?")
            ),
        );
    }
    if last_rank.is_none_or(|previous| rank >= previous) {
        *last_rank = Some(rank);
        *last_local = Some(local.to_owned());
    }
}

// ---------------------------------------------------------------------------
// Normalized semantic summaries and diff.
// ---------------------------------------------------------------------------

/// Normalized formula description inside a cell summary.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaSnapshot {
    /// Raw formula text as stored in OOXML (without a leading `<f>` wrapper).
    pub raw_text: String,
    /// Formula form (normal/shared/array/data-table/dynamic-array).
    pub kind: FormulaKind,
    /// Optional cached result value.
    pub cached_value: Option<CellValue>,
}

/// Normalized cell summary. Logical identity is `(sheet name, address)`; sheet
/// IDs derived from mutable workbook XML are intentionally excluded so
/// re-import after `calcPr` patching still compares equal.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSnapshot {
    /// Cell address.
    pub addr: CellAddr,
    /// Scalar value for value cells (`None` for formula cells).
    pub value: Option<CellValue>,
    /// Formula description for formula cells (`None` for value cells).
    pub formula: Option<FormulaSnapshot>,
    /// Style index (`s` attribute), if present.
    pub style_index: Option<u32>,
    /// Cell metadata index (`cm` attribute), if present.
    pub metadata_cm: Option<u32>,
    /// Value metadata index (`vm` attribute), if present.
    pub metadata_vm: Option<u32>,
}

/// Normalized sheet summary in workbook tab order.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetSnapshot {
    /// Sheet name (case-preserving).
    pub name: String,
    /// Sheet kind.
    pub kind: SheetKind,
    /// Visibility state.
    pub visibility: SheetVisibility,
    /// Cells in deterministic row-major address order.
    pub cells: Vec<CellSnapshot>,
}

impl SheetSnapshot {
    /// Returns the stored cell count.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Looks up a cell by address.
    #[must_use]
    pub fn cell(&self, addr: CellAddr) -> Option<&CellSnapshot> {
        self.cells.iter().find(|cell| cell.addr == addr)
    }
}

/// Normalized defined-name summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedNameSnapshot {
    /// Defined name text.
    pub name: String,
    /// Sheet scope name, or `None` for workbook-scoped names.
    pub scope_sheet: Option<String>,
    /// Hidden flag.
    pub hidden: bool,
    /// Built-in `_xlnm.*` flag.
    pub builtin: bool,
    /// Raw `refers_to` text.
    pub refers_to: String,
    /// Optional comment.
    pub comment: Option<String>,
}

/// Normalized table column summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumnSnapshot {
    /// Column id.
    pub id: u32,
    /// Column name.
    pub name: String,
    /// Totals-row aggregation function name, if any.
    pub totals_row_function: Option<String>,
    /// Totals-row label, if any.
    pub totals_row_label: Option<String>,
    /// Calculated-column formula raw text, if any.
    pub calculated_column_formula: Option<String>,
}

/// Normalized table (`ListObject`) summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSnapshot {
    /// Table id.
    pub id: u32,
    /// Table name.
    pub name: String,
    /// Owning sheet name.
    pub sheet: String,
    /// Table reference range in A1 notation.
    pub reference: String,
    /// Header-row count.
    pub header_row_count: u32,
    /// Totals-row count.
    pub totals_row_count: u32,
    /// Columns in order.
    pub columns: Vec<TableColumnSnapshot>,
}

/// Normalized external-link summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalLinkSnapshot {
    /// 1-based external link index.
    pub index: u32,
    /// External workbook target text.
    pub target: String,
    /// Relationship id, if present.
    pub relationship_id: Option<String>,
    /// Explicit target mode, if present.
    pub target_mode: Option<ExternalTargetMode>,
    /// Cached sheet names.
    pub sheet_names: Vec<String>,
}

/// Normalized calculation settings summary.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcSettingsSnapshot {
    /// Calculation mode.
    pub mode: CalcMode,
    /// Iterative calculation enabled.
    pub iterate: bool,
    /// Iteration count.
    pub iterate_count: u32,
    /// Iteration maximum change.
    pub iterate_delta: f64,
    /// Full recalculation on load flag.
    pub full_calc_on_load: bool,
    /// Workbook date system.
    pub date_system: DateSystem,
}

/// Normalized semantic workbook summary used for snapshot and diff checks.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookSummary {
    /// Calculation settings and date system.
    pub calc_settings: CalcSettingsSnapshot,
    /// Sheets in workbook tab order.
    pub sheets: Vec<SheetSnapshot>,
    /// Defined names sorted by scope then case-insensitive name.
    pub defined_names: Vec<DefinedNameSnapshot>,
    /// Tables sorted by case-insensitive name then id.
    pub tables: Vec<TableSnapshot>,
    /// External links sorted by index.
    pub external_links: Vec<ExternalLinkSnapshot>,
}

impl WorkbookSummary {
    /// Returns the total stored cell count across all sheets.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.sheets.iter().map(SheetSnapshot::cell_count).sum()
    }

    /// Returns the number of formula cells across all sheets.
    #[must_use]
    pub fn formula_count(&self) -> usize {
        self.sheets
            .iter()
            .flat_map(|sheet| sheet.cells.iter())
            .filter(|cell| cell.formula.is_some())
            .count()
    }

    /// Looks up a sheet by name (exact, case-sensitive normalized snapshot
    /// identity).
    #[must_use]
    pub fn sheet(&self, name: &str) -> Option<&SheetSnapshot> {
        self.sheets.iter().find(|sheet| sheet.name == name)
    }
}

/// Produces a normalized semantic summary from an imported [`Workbook`].
#[must_use]
pub fn summarize_workbook(workbook: &Workbook) -> WorkbookSummary {
    let sheet_names: BTreeMap<_, _> = workbook
        .sheets()
        .iter()
        .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned()))
        .collect();

    let sheets = workbook
        .sheets()
        .iter()
        .map(|sheet| {
            let cells = sheet
                .data()
                .iter()
                .map(|(addr, cell)| CellSnapshot {
                    addr,
                    value: cell.value().cloned(),
                    formula: cell.formula().map(|formula| FormulaSnapshot {
                        raw_text: formula.raw_text().to_owned(),
                        kind: formula.kind(),
                        cached_value: formula.cached_value().cloned(),
                    }),
                    style_index: cell.style_index(),
                    metadata_cm: cell.metadata_cm(),
                    metadata_vm: cell.metadata_vm(),
                })
                .collect();
            SheetSnapshot {
                name: sheet.name().as_str().to_owned(),
                kind: sheet.kind(),
                visibility: sheet.visibility(),
                cells,
            }
        })
        .collect();

    let mut defined_names: Vec<DefinedNameSnapshot> = workbook
        .defined_names()
        .iter()
        .map(|defined| DefinedNameSnapshot {
            name: defined.name().to_owned(),
            scope_sheet: match defined.scope() {
                DefinedNameScope::Workbook => None,
                DefinedNameScope::Sheet(id) => Some(
                    sheet_names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string()),
                ),
            },
            hidden: defined.is_hidden(),
            builtin: defined.is_builtin(),
            refers_to: defined.refers_to().to_owned(),
            comment: defined.comment().map(str::to_owned),
        })
        .collect();
    defined_names.sort_by(|left, right| {
        left.scope_sheet
            .cmp(&right.scope_sheet)
            .then_with(|| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
            })
            .then_with(|| left.name.cmp(&right.name))
    });

    let mut tables: Vec<TableSnapshot> = workbook
        .tables()
        .iter()
        .map(|table| TableSnapshot {
            id: table.id(),
            name: table.name().to_owned(),
            sheet: sheet_names
                .get(table.sheet())
                .cloned()
                .unwrap_or_else(|| table.sheet().to_string()),
            reference: table.reference().to_string(),
            header_row_count: table.header_row_count(),
            totals_row_count: table.totals_row_count(),
            columns: table
                .columns()
                .iter()
                .map(|column| TableColumnSnapshot {
                    id: column.id(),
                    name: column.name().to_owned(),
                    totals_row_function: column.totals_row_function().map(str::to_owned),
                    totals_row_label: column.totals_row_label().map(str::to_owned),
                    calculated_column_formula: column
                        .calculated_column_formula()
                        .map(|formula| formula.raw_text().to_owned()),
                })
                .collect(),
        })
        .collect();
    tables.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });

    let mut external_links: Vec<ExternalLinkSnapshot> = workbook
        .external_links()
        .iter()
        .map(|link| ExternalLinkSnapshot {
            index: link.index(),
            target: link.book().target().to_owned(),
            relationship_id: link.book().relationship_id().map(str::to_owned),
            target_mode: link.book().target_mode(),
            sheet_names: link.book().sheet_names().to_vec(),
        })
        .collect();
    external_links.sort_by_key(|link| link.index);

    let settings = workbook.calc_settings();
    WorkbookSummary {
        calc_settings: CalcSettingsSnapshot {
            mode: settings.mode(),
            iterate: settings.iterate(),
            iterate_count: settings.iterate_count(),
            iterate_delta: settings.iterate_delta(),
            full_calc_on_load: settings.full_calc_on_load(),
            date_system: settings.date_system(),
        },
        sheets,
        defined_names,
        tables,
        external_links,
    }
}

/// Imports a package and returns its normalized semantic summary.
///
/// # Errors
///
/// Returns the same typed import errors as [`crate::import_workbook`].
pub fn summarize_package(package: &OoxmlPackage, limits: &Limits) -> OoxmlResult<WorkbookSummary> {
    let workbook = import_workbook(package, limits)?;
    Ok(summarize_workbook(&workbook))
}

/// Returns the normalized semantic summary of a [`WorkbookDocument`].
#[must_use]
pub fn summarize_document(document: &WorkbookDocument) -> WorkbookSummary {
    summarize_workbook(document.workbook())
}

/// Section of a [`SummaryChange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SummarySection {
    /// Calculation settings.
    CalcSettings,
    /// Sheet metadata (kind/visibility/order membership).
    Sheet,
    /// Sheet cell (value/formula/style/metadata).
    Cell,
    /// Defined name.
    DefinedName,
    /// Table.
    Table,
    /// External link.
    ExternalLink,
}

impl SummarySection {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CalcSettings => "calc_settings",
            Self::Sheet => "sheet",
            Self::Cell => "cell",
            Self::DefinedName => "defined_name",
            Self::Table => "table",
            Self::ExternalLink => "external_link",
        }
    }
}

/// Kind of semantic summary change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SummaryChangeKind {
    /// Entity exists only in the after summary.
    Added,
    /// Entity exists only in the before summary.
    Removed,
    /// Entity exists in both summaries with different content.
    Changed,
}

impl SummaryChangeKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }
}

/// One deterministic difference between two normalized workbook summaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryChange {
    /// Section containing the change.
    pub section: SummarySection,
    /// Stable logical key (for example `Sheet1!A1`, `Sheet1`, `Table1`,
    /// `defined:Sheet1:LocalName`, `external_link:1`, `calc_settings`).
    pub key: String,
    /// Change kind.
    pub kind: SummaryChangeKind,
    /// Optional human-readable detail.
    pub detail: Option<String>,
}

/// Deterministic semantic diff between two [`WorkbookSummary`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkbookSummaryDiff {
    /// Changes in deterministic section/key order.
    pub changes: Vec<SummaryChange>,
}

impl WorkbookSummaryDiff {
    /// Returns whether the two summaries are semantically identical.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Returns the number of changes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// Returns changes in the cell section.
    pub fn changes_in(&self, section: SummarySection) -> impl Iterator<Item = &SummaryChange> {
        self.changes
            .iter()
            .filter(move |change| change.section == section)
    }
}

/// Computes a deterministic normalized semantic diff between two summaries.
#[must_use]
pub fn diff_summaries(before: &WorkbookSummary, after: &WorkbookSummary) -> WorkbookSummaryDiff {
    let mut changes = Vec::new();
    if before.calc_settings != after.calc_settings {
        changes.push(SummaryChange {
            section: SummarySection::CalcSettings,
            key: "calc_settings".to_owned(),
            kind: SummaryChangeKind::Changed,
            detail: Some(format!(
                "before={:?} after={:?}",
                before.calc_settings, after.calc_settings
            )),
        });
    }

    let before_sheets: BTreeMap<&str, &SheetSnapshot> = before
        .sheets
        .iter()
        .map(|sheet| (sheet.name.as_str(), sheet))
        .collect();
    let after_sheets: BTreeMap<&str, &SheetSnapshot> = after
        .sheets
        .iter()
        .map(|sheet| (sheet.name.as_str(), sheet))
        .collect();
    let mut sheet_names: BTreeSet<&str> = BTreeSet::new();
    sheet_names.extend(before_sheets.keys().copied());
    sheet_names.extend(after_sheets.keys().copied());
    for name in sheet_names {
        match (before_sheets.get(name), after_sheets.get(name)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::Sheet,
                key: name.to_owned(),
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::Sheet,
                key: name.to_owned(),
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_sheet), Some(after_sheet)) => {
                if before_sheet.kind != after_sheet.kind
                    || before_sheet.visibility != after_sheet.visibility
                {
                    changes.push(SummaryChange {
                        section: SummarySection::Sheet,
                        key: name.to_owned(),
                        kind: SummaryChangeKind::Changed,
                        detail: Some(format!(
                            "kind/visibility before=({}, {}) after=({}, {})",
                            before_sheet.kind,
                            before_sheet.visibility,
                            after_sheet.kind,
                            after_sheet.visibility
                        )),
                    });
                }
                let before_cells: BTreeMap<CellAddr, &CellSnapshot> = before_sheet
                    .cells
                    .iter()
                    .map(|cell| (cell.addr, cell))
                    .collect();
                let after_cells: BTreeMap<CellAddr, &CellSnapshot> = after_sheet
                    .cells
                    .iter()
                    .map(|cell| (cell.addr, cell))
                    .collect();
                let mut addresses: BTreeSet<CellAddr> = BTreeSet::new();
                addresses.extend(before_cells.keys().copied());
                addresses.extend(after_cells.keys().copied());
                for addr in addresses {
                    let key = format!("{name}!{addr}");
                    match (before_cells.get(&addr), after_cells.get(&addr)) {
                        (None, Some(_)) => changes.push(SummaryChange {
                            section: SummarySection::Cell,
                            key,
                            kind: SummaryChangeKind::Added,
                            detail: None,
                        }),
                        (Some(_), None) => changes.push(SummaryChange {
                            section: SummarySection::Cell,
                            key,
                            kind: SummaryChangeKind::Removed,
                            detail: None,
                        }),
                        (Some(before_cell), Some(after_cell)) if before_cell != after_cell => {
                            changes.push(SummaryChange {
                                section: SummarySection::Cell,
                                key,
                                kind: SummaryChangeKind::Changed,
                                detail: Some(format!(
                                    "before={before_cell:?} after={after_cell:?}"
                                )),
                            });
                        }
                        _ => {}
                    }
                }
            }
            (None, None) => {}
        }
    }

    let name_key = |name: &DefinedNameSnapshot| {
        (
            name.scope_sheet
                .clone()
                .unwrap_or_else(|| "workbook".to_owned()),
            name.name.to_ascii_lowercase(),
        )
    };
    let before_names: BTreeMap<(String, String), &DefinedNameSnapshot> = before
        .defined_names
        .iter()
        .map(|n| (name_key(n), n))
        .collect();
    let after_names: BTreeMap<(String, String), &DefinedNameSnapshot> = after
        .defined_names
        .iter()
        .map(|n| (name_key(n), n))
        .collect();
    let mut name_keys: BTreeSet<(String, String)> = BTreeSet::new();
    name_keys.extend(before_names.keys().cloned());
    name_keys.extend(after_names.keys().cloned());
    for key in name_keys {
        let display = format!("defined:{}:{}", key.0, key.1);
        match (before_names.get(&key), after_names.get(&key)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::DefinedName,
                key: display,
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::DefinedName,
                key: display,
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_name), Some(after_name)) if before_name != after_name => {
                changes.push(SummaryChange {
                    section: SummarySection::DefinedName,
                    key: display,
                    kind: SummaryChangeKind::Changed,
                    detail: Some(format!("before={before_name:?} after={after_name:?}")),
                });
            }
            _ => {}
        }
    }

    let before_tables: BTreeMap<String, &TableSnapshot> = before
        .tables
        .iter()
        .map(|table| (table.name.to_ascii_lowercase(), table))
        .collect();
    let after_tables: BTreeMap<String, &TableSnapshot> = after
        .tables
        .iter()
        .map(|table| (table.name.to_ascii_lowercase(), table))
        .collect();
    let mut table_names: BTreeSet<String> = BTreeSet::new();
    table_names.extend(before_tables.keys().cloned());
    table_names.extend(after_tables.keys().cloned());
    for name in table_names {
        let display = format!("table:{name}");
        match (before_tables.get(&name), after_tables.get(&name)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::Table,
                key: display,
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::Table,
                key: display,
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_table), Some(after_table)) if before_table != after_table => {
                changes.push(SummaryChange {
                    section: SummarySection::Table,
                    key: display,
                    kind: SummaryChangeKind::Changed,
                    detail: Some(format!("before={before_table:?} after={after_table:?}")),
                });
            }
            _ => {}
        }
    }

    let before_links: BTreeMap<u32, &ExternalLinkSnapshot> = before
        .external_links
        .iter()
        .map(|link| (link.index, link))
        .collect();
    let after_links: BTreeMap<u32, &ExternalLinkSnapshot> = after
        .external_links
        .iter()
        .map(|link| (link.index, link))
        .collect();
    let mut link_indices: BTreeSet<u32> = BTreeSet::new();
    link_indices.extend(before_links.keys().copied());
    link_indices.extend(after_links.keys().copied());
    for index in link_indices {
        let display = format!("external_link:{index}");
        match (before_links.get(&index), after_links.get(&index)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::ExternalLink,
                key: display,
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::ExternalLink,
                key: display,
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_link), Some(after_link)) if before_link != after_link => {
                changes.push(SummaryChange {
                    section: SummarySection::ExternalLink,
                    key: display,
                    kind: SummaryChangeKind::Changed,
                    detail: Some(format!("before={before_link:?} after={after_link:?}")),
                });
            }
            _ => {}
        }
    }

    WorkbookSummaryDiff { changes }
}

// ---------------------------------------------------------------------------
// Part payload hash comparison.
// ---------------------------------------------------------------------------

/// SHA-256 digest and byte length of one package part payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartHash {
    /// Canonical part name.
    pub name: String,
    /// Payload byte length.
    pub size: u64,
    /// Lowercase SHA-256 hex digest of the raw payload bytes.
    pub sha256: String,
}

/// One added, removed, or changed part between two package snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartChange {
    /// Canonical part name.
    pub part: String,
    /// Hash before the change, if the part existed.
    pub before_sha256: Option<String>,
    /// Hash after the change, if the part still exists.
    pub after_sha256: Option<String>,
    /// Byte length before the change, if known.
    pub before_size: Option<u64>,
    /// Byte length after the change, if known.
    pub after_size: Option<u64>,
}

/// Deterministic payload-hash diff between two core [`Package`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartHashDiff {
    /// Parts present only in the after package.
    pub added: Vec<PartChange>,
    /// Parts present only in the before package.
    pub removed: Vec<PartChange>,
    /// Parts present in both with different payload bytes.
    pub changed: Vec<PartChange>,
    /// Parts present in both with identical payload bytes, sorted by name.
    pub unchanged: Vec<String>,
}

impl PartHashDiff {
    /// Returns whether the two packages have identical part sets and payloads.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// Returns all added, removed, and changed part names in sorted order.
    #[must_use]
    pub fn changed_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .added
            .iter()
            .chain(self.removed.iter())
            .chain(self.changed.iter())
            .map(|change| change.part.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Returns all changes whose part name is not in `allowed`.
    #[must_use]
    pub fn unexpected_changes(&self, allowed: &[&str]) -> Vec<PartChange> {
        self.added
            .iter()
            .chain(self.removed.iter())
            .chain(self.changed.iter())
            .filter(|change| !allowed.contains(&change.part.as_str()))
            .cloned()
            .collect()
    }
}

/// Computes SHA-256 digests for every part payload in package order.
#[must_use]
pub fn package_part_hashes(package: &Package) -> Vec<PartHash> {
    package
        .parts()
        .iter()
        .map(|part| PartHash {
            name: part.name().to_string(),
            size: part.payload().len() as u64,
            sha256: sha256_hex(part.payload()),
        })
        .collect()
}

/// Compares raw part payload bytes between two packages using SHA-256 hashes.
///
/// Results are sorted by part name for deterministic reports.
#[must_use]
pub fn diff_package_parts(before: &Package, after: &Package) -> PartHashDiff {
    let before_map: BTreeMap<String, (u64, String)> = before
        .parts()
        .iter()
        .map(|part| {
            (
                part.name().to_string(),
                (part.payload().len() as u64, sha256_hex(part.payload())),
            )
        })
        .collect();
    let after_map: BTreeMap<String, (u64, String)> = after
        .parts()
        .iter()
        .map(|part| {
            (
                part.name().to_string(),
                (part.payload().len() as u64, sha256_hex(part.payload())),
            )
        })
        .collect();

    let mut diff = PartHashDiff::default();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    names.extend(before_map.keys().map(String::as_str));
    names.extend(after_map.keys().map(String::as_str));
    for name in names {
        match (before_map.get(name), after_map.get(name)) {
            (None, Some((after_size, after_sha))) => diff.added.push(PartChange {
                part: name.to_owned(),
                before_sha256: None,
                after_sha256: Some(after_sha.clone()),
                before_size: None,
                after_size: Some(*after_size),
            }),
            (Some((before_size, before_sha)), None) => diff.removed.push(PartChange {
                part: name.to_owned(),
                before_sha256: Some(before_sha.clone()),
                after_sha256: None,
                before_size: Some(*before_size),
                after_size: None,
            }),
            (Some((before_size, before_sha)), Some((after_size, after_sha))) => {
                if before_sha == after_sha {
                    diff.unchanged.push(name.to_owned());
                } else {
                    diff.changed.push(PartChange {
                        part: name.to_owned(),
                        before_sha256: Some(before_sha.clone()),
                        after_sha256: Some(after_sha.clone()),
                        before_size: Some(*before_size),
                        after_size: Some(*after_size),
                    });
                }
            }
            (None, None) => {}
        }
    }
    diff
}

/// Verifies that only `allowed_changed_parts` changed between two packages.
///
/// Returns `Ok(diff)` when every added/removed/changed part is allowlisted;
/// otherwise returns `Err(diff)` describing all changes for the caller.
///
/// # Errors
///
/// Returns the [`PartHashDiff`] as the error value when an unexpected part
/// payload change is detected.
pub fn verify_untouched_parts(
    before: &Package,
    after: &Package,
    allowed_changed_parts: &[&str],
) -> Result<PartHashDiff, PartHashDiff> {
    let diff = diff_package_parts(before, after);
    if diff.unexpected_changes(allowed_changed_parts).is_empty() {
        Ok(diff)
    } else {
        Err(diff)
    }
}

// ---------------------------------------------------------------------------
// Token-level XML diff with intended-change whitelist.
// ---------------------------------------------------------------------------

/// Kind of an XML lexical token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XmlTokenKind {
    /// UTF-8 byte-order mark token (only when present).
    Bom,
    /// XML declaration (`<?xml ...?>`).
    Declaration,
    /// Processing instruction (`<?target ...?>`).
    ProcessingInstruction,
    /// Comment (`<!-- ... -->`).
    Comment,
    /// CDATA section (`<![CDATA[ ... ]]>`).
    CData,
    /// Document type declaration (`<!DOCTYPE ...>`).
    Doctype,
    /// Start tag (`<name ...>`).
    StartTag,
    /// End tag (`</name>`).
    EndTag,
    /// Empty-element tag (`<name .../>`).
    EmptyTag,
    /// Character data between markup tokens.
    Text,
    /// Other markup declaration (`<!...>`).
    OtherMarkup,
}

impl XmlTokenKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bom => "bom",
            Self::Declaration => "declaration",
            Self::ProcessingInstruction => "processing_instruction",
            Self::Comment => "comment",
            Self::CData => "cdata",
            Self::Doctype => "doctype",
            Self::StartTag => "start_tag",
            Self::EndTag => "end_tag",
            Self::EmptyTag => "empty_tag",
            Self::Text => "text",
            Self::OtherMarkup => "other_markup",
        }
    }
}

/// One raw XML token with its exact byte span in the original input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlToken {
    /// Token kind.
    pub kind: XmlTokenKind,
    /// Exact token text (UTF-8).
    pub text: String,
    /// Start byte offset in the original input (inclusive).
    pub start: usize,
    /// End byte offset in the original input (exclusive).
    pub end: usize,
}

impl XmlToken {
    /// Returns the byte span of the token.
    #[must_use]
    pub fn span(&self) -> Range<usize> {
        self.start..self.end
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() || haystack.len() - from < needle.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset)
}

fn xml_error_at(offset: usize, detail: impl Into<String>) -> OoxmlError {
    OoxmlError::Xml {
        part: "<xml-token-diff>".to_owned(),
        offset: offset as u64,
        detail: detail.into(),
    }
}

fn scan_tag_end(bytes: &[u8], start: usize, allow_brackets: bool) -> OoxmlResult<usize> {
    let mut index = start;
    let mut quote: Option<u8> = None;
    let mut bracket_depth: usize = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(quote_byte) = quote {
            if byte == quote_byte {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'[' if allow_brackets => bracket_depth = bracket_depth.saturating_add(1),
                b']' if allow_brackets => bracket_depth = bracket_depth.saturating_sub(1),
                b'>' if bracket_depth == 0 => return Ok(index + 1),
                _ => {}
            }
        }
        index += 1;
    }
    Err(xml_error_at(start, "unterminated XML markup token"))
}

/// Tokenizes UTF-8 XML into exact-span lexical tokens.
///
/// This is a lexical splitter for lossless diffing, not an XML validator; use
/// [`validate_package`] / [`validate_bytes`] for well-formedness. UTF-16 input
/// is rejected fail-closed with [`OoxmlError::UnsupportedXmlEncoding`].
///
/// # Errors
///
/// Returns a typed XML error for invalid UTF-8, UTF-16 input, or unterminated
/// markup tokens.
pub fn tokenize_xml(xml: &[u8]) -> OoxmlResult<Vec<XmlToken>> {
    if xml.starts_with(&[0xFF, 0xFE])
        || xml.starts_with(&[0xFE, 0xFF])
        || xml.starts_with(&[0x3C, 0x00])
        || xml.starts_with(&[0x00, 0x3C])
    {
        return Err(OoxmlError::UnsupportedXmlEncoding {
            part: "<xml-token-diff>".to_owned(),
            detail: "XML token diff supports UTF-8 input only; UTF-16 is rejected fail-closed"
                .to_owned(),
        });
    }
    let text = std::str::from_utf8(xml).map_err(|error| OoxmlError::Xml {
        part: "<xml-token-diff>".to_owned(),
        offset: error.valid_up_to() as u64,
        detail: format!("invalid UTF-8: {error}"),
    })?;

    let mut tokens = Vec::new();
    let mut offset = 0usize;
    if xml.starts_with(&[0xEF, 0xBB, 0xBF]) {
        tokens.push(XmlToken {
            kind: XmlTokenKind::Bom,
            text: text[..3].to_owned(),
            start: 0,
            end: 3,
        });
        offset = 3;
    }

    while offset < xml.len() {
        if xml[offset] == b'<' {
            let (kind, end) = if xml[offset..].starts_with(b"<!--") {
                let close = find_subslice(xml, b"-->", offset + 4)
                    .ok_or_else(|| xml_error_at(offset, "unterminated XML comment"))?;
                (XmlTokenKind::Comment, close + 3)
            } else if xml[offset..].starts_with(b"<![CDATA[") {
                let close = find_subslice(xml, b"]]>", offset + 9)
                    .ok_or_else(|| xml_error_at(offset, "unterminated CDATA section"))?;
                (XmlTokenKind::CData, close + 3)
            } else if xml[offset..].starts_with(b"<?") {
                let close = find_subslice(xml, b"?>", offset + 2)
                    .ok_or_else(|| xml_error_at(offset, "unterminated processing instruction"))?;
                let end = close + 2;
                let inner = &xml[offset + 2..close];
                let is_declaration = inner.starts_with(b"xml")
                    && inner.get(3).is_none_or(|byte| byte.is_ascii_whitespace());
                let kind = if is_declaration {
                    XmlTokenKind::Declaration
                } else {
                    XmlTokenKind::ProcessingInstruction
                };
                (kind, end)
            } else if xml[offset..].starts_with(b"<!") {
                let end = scan_tag_end(xml, offset + 2, true)?;
                let is_doctype = xml[offset..].starts_with(b"<!DOCTYPE");
                let kind = if is_doctype {
                    XmlTokenKind::Doctype
                } else {
                    XmlTokenKind::OtherMarkup
                };
                (kind, end)
            } else {
                let end = scan_tag_end(xml, offset + 1, false)?;
                let inner = &xml[offset + 1..end - 1];
                let trimmed_end = inner
                    .iter()
                    .rposition(|byte| !byte.is_ascii_whitespace())
                    .map(|index| index + 1)
                    .unwrap_or(0);
                let trimmed = &inner[..trimmed_end];
                let kind = if trimmed.starts_with(b"/") {
                    XmlTokenKind::EndTag
                } else if trimmed.ends_with(b"/") {
                    XmlTokenKind::EmptyTag
                } else {
                    XmlTokenKind::StartTag
                };
                (kind, end)
            };
            tokens.push(XmlToken {
                kind,
                text: text[offset..end].to_owned(),
                start: offset,
                end,
            });
            offset = end;
        } else {
            let next = find_subslice(xml, b"<", offset).unwrap_or(xml.len());
            tokens.push(XmlToken {
                kind: XmlTokenKind::Text,
                text: text[offset..next].to_owned(),
                start: offset,
                end: next,
            });
            offset = next;
        }
    }
    Ok(tokens)
}

/// Resource bounds for [`diff_xml_tokens_with_options`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlDiffLimits {
    /// Maximum token count allowed on either side.
    pub max_tokens: usize,
    /// Maximum LCS dynamic-programming table cell count (`(n+1)*(m+1)`).
    pub max_lcs_cells: u64,
}

impl Default for XmlDiffLimits {
    fn default() -> Self {
        Self {
            max_tokens: 100_000,
            max_lcs_cells: 4_000_000,
        }
    }
}

/// Classification of an XML token diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlTokenHunkKind {
    /// Tokens were only removed from the before side.
    Removed,
    /// Tokens were only added on the after side.
    Added,
    /// Tokens were replaced.
    Replaced,
}

/// One contiguous changed region in a token-level XML diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlTokenHunk {
    /// Token-index range in the before token stream.
    pub before_tokens: Range<usize>,
    /// Token-index range in the after token stream.
    pub after_tokens: Range<usize>,
    /// Byte span in the before input (zero-width for pure insertion).
    pub before_span: Range<usize>,
    /// Byte span in the after input (zero-width for pure removal).
    pub after_span: Range<usize>,
    /// Removed before-side tokens.
    pub removed: Vec<XmlToken>,
    /// Added after-side tokens.
    pub added: Vec<XmlToken>,
}

impl XmlTokenHunk {
    /// Returns the hunk classification.
    #[must_use]
    pub fn kind(&self) -> XmlTokenHunkKind {
        if self.removed.is_empty() {
            XmlTokenHunkKind::Added
        } else if self.added.is_empty() {
            XmlTokenHunkKind::Removed
        } else {
            XmlTokenHunkKind::Replaced
        }
    }
}

/// Token-level diff result with byte-span hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlTokenDiff {
    /// Number of tokens on the before side.
    pub before_token_count: usize,
    /// Number of tokens on the after side.
    pub after_token_count: usize,
    /// Changed hunks in deterministic order.
    pub hunks: Vec<XmlTokenHunk>,
}

impl XmlTokenDiff {
    /// Returns whether both token streams are identical.
    #[must_use]
    pub fn is_identical(&self) -> bool {
        self.hunks.is_empty()
    }

    /// Returns the changed before-side byte spans.
    #[must_use]
    pub fn before_spans(&self) -> Vec<Range<usize>> {
        self.hunks
            .iter()
            .map(|hunk| hunk.before_span.clone())
            .collect()
    }

    /// Returns the changed after-side byte spans.
    #[must_use]
    pub fn after_spans(&self) -> Vec<Range<usize>> {
        self.hunks
            .iter()
            .map(|hunk| hunk.after_span.clone())
            .collect()
    }
}

fn span_for_tokens(tokens: &[XmlToken], range: &Range<usize>) -> Range<usize> {
    if range.start < range.end
        && let (Some(first), Some(last)) = (tokens.get(range.start), tokens.get(range.end - 1))
    {
        return first.start..last.end;
    }
    let position = if range.start == 0 {
        0
    } else {
        tokens
            .get(range.start - 1)
            .map(|token| token.end)
            .unwrap_or(0)
    };
    position..position
}

/// Computes a bounded token-level XML diff using default [`XmlDiffLimits`].
///
/// # Errors
///
/// Returns [`OoxmlError::DiffLimitExceeded`] when input sizes, token counts, or
/// LCS table size exceed the configured limits, or a typed XML error for
/// untokenizable input.
pub fn diff_xml_tokens(before: &[u8], after: &[u8], limits: &Limits) -> OoxmlResult<XmlTokenDiff> {
    if let Err(error) = limits.validate() {
        return Err(OoxmlError::InvalidLimits {
            field: match error {
                teburu_core::LimitError::Zero { field } => field,
            },
        });
    }
    if before.len() as u64 > limits.max_entry_bytes || after.len() as u64 > limits.max_entry_bytes {
        return Err(OoxmlError::DiffLimitExceeded {
            detail: format!(
                "XML diff input size exceeds max_entry_bytes ({})",
                limits.max_entry_bytes
            ),
        });
    }
    diff_xml_tokens_with_options(before, after, &XmlDiffLimits::default())
}

/// Computes a bounded token-level XML diff with explicit work limits.
///
/// # Errors
///
/// Returns [`OoxmlError::DiffLimitExceeded`] when bounds are exceeded, or a
/// typed XML error for untokenizable input.
pub fn diff_xml_tokens_with_options(
    before: &[u8],
    after: &[u8],
    options: &XmlDiffLimits,
) -> OoxmlResult<XmlTokenDiff> {
    let before_tokens = tokenize_xml(before)?;
    let after_tokens = tokenize_xml(after)?;
    let n = before_tokens.len();
    let m = after_tokens.len();
    if n > options.max_tokens || m > options.max_tokens {
        return Err(OoxmlError::DiffLimitExceeded {
            detail: format!(
                "token count ({n} before, {m} after) exceeds limit {}",
                options.max_tokens
            ),
        });
    }
    let cells =
        (n as u64 + 1)
            .checked_mul(m as u64 + 1)
            .ok_or_else(|| OoxmlError::DiffLimitExceeded {
                detail: "LCS table size overflow".to_owned(),
            })?;
    if cells > options.max_lcs_cells {
        return Err(OoxmlError::DiffLimitExceeded {
            detail: format!(
                "LCS table cell count {cells} exceeds limit {}",
                options.max_lcs_cells
            ),
        });
    }

    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let value = if before_tokens[i].kind == after_tokens[j].kind
                && before_tokens[i].text == after_tokens[j].text
            {
                table[(i + 1) * width + (j + 1)] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + (j + 1)])
            };
            table[i * width + j] = value;
        }
    }

    #[derive(Clone, Copy)]
    enum Op {
        Equal,
        Delete(usize),
        Insert(usize),
    }

    let mut ops = Vec::with_capacity(n + m);
    let mut i = 0usize;
    let mut j = 0usize;
    while i < n && j < m {
        if before_tokens[i].kind == after_tokens[j].kind
            && before_tokens[i].text == after_tokens[j].text
        {
            ops.push(Op::Equal);
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + (j + 1)] {
            ops.push(Op::Delete(i));
            i += 1;
        } else {
            ops.push(Op::Insert(j));
            j += 1;
        }
    }
    while i < n {
        ops.push(Op::Delete(i));
        i += 1;
    }
    while j < m {
        ops.push(Op::Insert(j));
        j += 1;
    }

    let mut hunks = Vec::new();
    let mut bi = 0usize;
    let mut ai = 0usize;
    let mut before_start: Option<usize> = None;
    let mut after_start: Option<usize> = None;
    let mut removed_indices: Vec<usize> = Vec::new();
    let mut added_indices: Vec<usize> = Vec::new();

    let flush = |hunks: &mut Vec<XmlTokenHunk>,
                 bi: usize,
                 ai: usize,
                 before_start: &mut Option<usize>,
                 after_start: &mut Option<usize>,
                 removed_indices: &mut Vec<usize>,
                 added_indices: &mut Vec<usize>| {
        if removed_indices.is_empty() && added_indices.is_empty() {
            return;
        }
        let b_start = before_start.unwrap_or(bi);
        let b_end = b_start + removed_indices.len();
        let a_start = after_start.unwrap_or(ai);
        let a_end = a_start + added_indices.len();
        let before_range = b_start..b_end;
        let after_range = a_start..a_end;
        let before_span = span_for_tokens(&before_tokens, &before_range);
        let after_span = span_for_tokens(&after_tokens, &after_range);
        hunks.push(XmlTokenHunk {
            before_tokens: before_range,
            after_tokens: after_range,
            before_span,
            after_span,
            removed: removed_indices
                .iter()
                .map(|index| before_tokens[*index].clone())
                .collect(),
            added: added_indices
                .iter()
                .map(|index| after_tokens[*index].clone())
                .collect(),
        });
        *before_start = None;
        *after_start = None;
        removed_indices.clear();
        added_indices.clear();
    };

    for op in ops {
        match op {
            Op::Equal => {
                flush(
                    &mut hunks,
                    bi,
                    ai,
                    &mut before_start,
                    &mut after_start,
                    &mut removed_indices,
                    &mut added_indices,
                );
                bi += 1;
                ai += 1;
            }
            Op::Delete(index) => {
                if before_start.is_none() && after_start.is_none() {
                    before_start = Some(bi);
                    after_start = Some(ai);
                }
                removed_indices.push(index);
                bi += 1;
            }
            Op::Insert(index) => {
                if before_start.is_none() && after_start.is_none() {
                    before_start = Some(bi);
                    after_start = Some(ai);
                }
                added_indices.push(index);
                ai += 1;
            }
        }
    }
    flush(
        &mut hunks,
        bi,
        ai,
        &mut before_start,
        &mut after_start,
        &mut removed_indices,
        &mut added_indices,
    );

    Ok(XmlTokenDiff {
        before_token_count: n,
        after_token_count: m,
        hunks,
    })
}

/// One intended-change whitelist entry expressed as before/after byte spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedXmlChange {
    /// Allowed changed byte span in the before input.
    pub before_span: Range<usize>,
    /// Allowed changed byte span in the after input.
    pub after_span: Range<usize>,
}

impl AllowedXmlChange {
    /// Creates a whitelist entry from exact before/after byte spans.
    #[must_use]
    pub fn new(before_span: Range<usize>, after_span: Range<usize>) -> Self {
        Self {
            before_span,
            after_span,
        }
    }

    fn permits(&self, hunk: &XmlTokenHunk) -> bool {
        self.before_span.start <= hunk.before_span.start
            && self.before_span.end >= hunk.before_span.end
            && self.after_span.start <= hunk.after_span.start
            && self.after_span.end >= hunk.after_span.end
    }
}

/// Intended-change whitelist for token-level XML diffs.
///
/// A hunk is allowed when at least one entry's before/after byte spans fully
/// contain the hunk's before/after spans.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct XmlChangeWhitelist {
    allowed: Vec<AllowedXmlChange>,
}

impl XmlChangeWhitelist {
    /// Creates an empty whitelist (no changes permitted unless the diff is
    /// empty).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            allowed: Vec::new(),
        }
    }

    /// Creates a whitelist with one allowed before/after span pair.
    #[must_use]
    pub fn with_change(before_span: Range<usize>, after_span: Range<usize>) -> Self {
        Self::new().allow(before_span, after_span)
    }

    /// Adds an allowed before/after span pair and returns `self`.
    #[must_use]
    pub fn allow(mut self, before_span: Range<usize>, after_span: Range<usize>) -> Self {
        self.allowed
            .push(AllowedXmlChange::new(before_span, after_span));
        self
    }

    /// Returns all allowed span entries.
    #[must_use]
    pub fn entries(&self) -> &[AllowedXmlChange] {
        &self.allowed
    }

    /// Returns whether `hunk` is contained in at least one whitelist entry.
    #[must_use]
    pub fn permits(&self, hunk: &XmlTokenHunk) -> bool {
        self.allowed.iter().any(|allowed| allowed.permits(hunk))
    }
}

/// Result of verifying an XML token diff against an intended-change whitelist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhitelistedXmlDiff {
    /// Complete token diff.
    pub diff: XmlTokenDiff,
    /// Indices into `diff.hunks` that were allowed by the whitelist.
    pub allowed_hunks: Vec<usize>,
    /// Hunks that fell outside every whitelist entry.
    pub unexpected_hunks: Vec<XmlTokenHunk>,
}

impl WhitelistedXmlDiff {
    /// Returns whether every changed hunk was covered by the whitelist.
    #[must_use]
    pub fn is_allowed(&self) -> bool {
        self.unexpected_hunks.is_empty()
    }
}

/// Computes a token-level XML diff and checks each hunk against `whitelist`.
///
/// # Errors
///
/// Returns the same typed errors as [`diff_xml_tokens`].
pub fn verify_xml_diff(
    before: &[u8],
    after: &[u8],
    whitelist: &XmlChangeWhitelist,
    limits: &Limits,
) -> OoxmlResult<WhitelistedXmlDiff> {
    let diff = diff_xml_tokens(before, after, limits)?;
    let mut allowed_hunks = Vec::new();
    let mut unexpected_hunks = Vec::new();
    for (index, hunk) in diff.hunks.iter().enumerate() {
        if whitelist.permits(hunk) {
            allowed_hunks.push(index);
        } else {
            unexpected_hunks.push(hunk.clone());
        }
    }
    Ok(WhitelistedXmlDiff {
        diff,
        allowed_hunks,
        unexpected_hunks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_package_bytes() -> Vec<u8> {
        let mut entries = Vec::new();
        let ct = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
        let root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
        let wb = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let sheet = r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>42</v></c></row></sheetData></worksheet>"#;
        for (name, payload) in [
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/workbook.xml", wb),
            ("xl/worksheets/sheet1.xml", sheet),
        ] {
            entries.push((name.to_owned(), payload.as_bytes().to_vec()));
        }
        crate::fixtures::ZipPackageBuilder::new()
            .add_entries(entries)
            .build()
            .expect("minimal fixture zip")
    }

    #[test]
    fn validate_minimal_package_passes_without_errors_or_warnings() {
        let bytes = minimal_package_bytes();
        let report = validate_bytes(&bytes, &Limits::default());
        assert!(report.is_valid(), "{:?}", report.errors());
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.warning_count(), 0);
        assert!(!report.has_code("SCHEMA_ORDER"));
        assert!(report.errors().is_empty());
    }

    #[test]
    fn validate_reports_malformed_archive_with_typed_code() {
        let report = validate_bytes(b"not a zip", &Limits::default());
        assert!(!report.is_valid());
        assert_eq!(report.error_codes(), vec!["OPC_NOT_ZIP"]);
        assert_eq!(error_issue_code(&OoxmlError::NotZip), "OPC_NOT_ZIP");
        assert_eq!(
            error_issue_code(&OoxmlError::DtdForbidden {
                part: "x".to_owned()
            }),
            "DTD_FORBIDDEN"
        );
    }

    #[test]
    fn validate_reports_invalid_limits() {
        let limits = Limits::default().with_max_xml_depth(0);
        let report = validate_bytes(b"", &limits);
        assert!(!report.is_valid());
        assert!(report.has_code("INVALID_LIMITS"));
    }

    #[test]
    fn validate_detects_schema_order_and_namespace_errors() {
        let bytes = minimal_package_bytes();
        let package = crate::read_package(&bytes, &Limits::default()).expect("package");
        let mut mutated = package.clone();
        mutated
            .replace_part_payload(
                "xl/workbook.xml",
                r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><calcPr/><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
        let report = validate_package(&mutated, &Limits::default());
        assert!(!report.is_valid());
        assert!(report.has_code("SCHEMA_ORDER"), "{report:?}");

        let mut wrong_ns = package;
        wrong_ns
            .replace_part_payload(
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0"?><worksheet xmlns="urn:not-spreadsheetml"><sheetData/></worksheet>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
        let report = validate_package(&wrong_ns, &Limits::default());
        assert!(report.has_code("NAMESPACE_INVALID"), "{report:?}");
    }

    #[test]
    fn validate_detects_missing_content_type_and_relationship_targets() {
        let bytes = minimal_package_bytes();
        let mut package = crate::read_package(&bytes, &Limits::default()).expect("package");
        package
            .replace_part_payload(
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
        package
            .insert_part(teburu_core::PackagePart::new(
                teburu_core::PartName::new("xl/unknown.bin").expect("name"),
                b"opaque".to_vec(),
            ))
            .expect("insert");
        let report = validate_package(&package, &Limits::default());
        assert!(report.has_code("CONTENT_TYPE_MISSING"), "{report:?}");

        let mut bad_rels = crate::read_package(&bytes, &Limits::default()).expect("package");
        bad_rels
            .replace_part_payload(
                "xl/_rels/workbook.xml.rels",
                r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/missing.xml"/></Relationships>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
        let report = validate_package(&bad_rels, &Limits::default());
        assert!(report.has_code("RELATIONSHIP_TARGET_MISSING"), "{report:?}");
    }

    #[test]
    fn validate_detects_dtd_xml_depth_and_duplicate_schema_elements() {
        let bytes = minimal_package_bytes();
        let mut dtd = crate::read_package(&bytes, &Limits::default()).expect("package");
        dtd.replace_part_payload(
            "xl/worksheets/sheet1.xml",
            b"<!DOCTYPE worksheet [<!ENTITY x 'y'>]><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>".to_vec(),
        )
        .expect("replace");
        let report = validate_package(&dtd, &Limits::default());
        assert!(report.has_code("DTD_FORBIDDEN"), "{report:?}");

        let mut dup_sheet = crate::read_package(&bytes, &Limits::default()).expect("package");
        dup_sheet
            .replace_part_payload(
                "xl/worksheets/sheet1.xml",
                r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/><sheetData/></worksheet>"#
                    .as_bytes()
                    .to_vec(),
            )
            .expect("replace");
        let report = validate_package(&dup_sheet, &Limits::default());
        assert!(report.has_code("SCHEMA_DUPLICATE_ELEMENT"), "{report:?}");
    }

    #[test]
    fn summary_snapshot_diff_detects_cell_and_calc_changes() {
        let bytes = minimal_package_bytes();
        let package = crate::read_package(&bytes, &Limits::default()).expect("package");
        let summary = summarize_package(&package, &Limits::default()).expect("summary");
        assert_eq!(summary.sheets.len(), 1);
        assert_eq!(summary.sheets[0].name, "Sheet1");
        assert_eq!(summary.cell_count(), 1);
        assert_eq!(summary.formula_count(), 0);
        assert_eq!(
            summary.sheets[0].cells[0].value,
            Some(CellValue::Number(42.0))
        );
        assert!(summary.sheet("Sheet1").is_some());
        assert!(summary.sheet("missing").is_none());
        let diff = diff_summaries(&summary, &summary);
        assert!(diff.is_empty());
        assert_eq!(diff.len(), 0);

        let mut document = package.into_document(&Limits::default()).expect("document");
        let sheet_id = document.workbook().sheets()[0].id().clone();
        let addr = CellAddr::parse_a1("A1").expect("addr");
        document
            .apply_edit(teburu_core::DocumentEdit::set_value(
                sheet_id,
                addr,
                CellValue::text("changed"),
            ))
            .expect("edit");
        let after = summarize_document(&document);
        let diff = diff_summaries(&summary, &after);
        assert_eq!(diff.len(), 1);
        let change = &diff.changes[0];
        assert_eq!(change.section, SummarySection::Cell);
        assert_eq!(change.key, "Sheet1!A1");
        assert_eq!(change.kind, SummaryChangeKind::Changed);
        assert_eq!(diff.changes_in(SummarySection::Cell).count(), 1);
    }

    #[test]
    fn part_hash_comparison_detects_added_removed_and_changed_parts() {
        let bytes = minimal_package_bytes();
        let package = crate::read_package(&bytes, &Limits::default()).expect("package");
        let hashes = package_part_hashes(package.package());
        assert_eq!(hashes.len(), package.package().len());
        assert!(hashes.iter().all(|hash| hash.sha256.len() == 64));

        let mut changed = package.clone();
        changed
            .replace_part_payload("xl/worksheets/sheet1.xml", b"<worksheet/>".to_vec())
            .expect("replace");
        changed
            .insert_part(teburu_core::PackagePart::new(
                teburu_core::PartName::new("xl/extra.xml").expect("name"),
                b"<extra/>".to_vec(),
            ))
            .expect("insert");
        changed.remove_part("xl/workbook.xml").expect("remove");
        let diff = diff_package_parts(package.package(), changed.package());
        assert!(!diff.is_empty());
        assert_eq!(
            diff.changed_names(),
            vec![
                "xl/extra.xml".to_owned(),
                "xl/workbook.xml".to_owned(),
                "xl/worksheets/sheet1.xml".to_owned()
            ]
        );
        assert!(diff.unexpected_changes(&["xl/worksheets/sheet1.xml"]).len() == 2);
        let mismatch = verify_untouched_parts(
            package.package(),
            changed.package(),
            &["xl/worksheets/sheet1.xml"],
        )
        .expect_err("unexpected changes");
        assert_eq!(mismatch.changed_names().len(), 3);
        assert!(
            verify_untouched_parts(
                package.package(),
                changed.package(),
                &[
                    "xl/worksheets/sheet1.xml",
                    "xl/extra.xml",
                    "xl/workbook.xml"
                ]
            )
            .is_ok()
        );
    }

    #[test]
    fn xml_tokenizer_splits_markup_comments_cdata_pi_and_text() {
        let xml = b"<?xml version=\"1.0\"?><!--c--><?pi x?><root a=\"b>c\">t<![CDATA[x<y]]><child/></root>";
        let tokens = tokenize_xml(xml).expect("tokens");
        let kinds: Vec<XmlTokenKind> = tokens.iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            vec![
                XmlTokenKind::Declaration,
                XmlTokenKind::Comment,
                XmlTokenKind::ProcessingInstruction,
                XmlTokenKind::StartTag,
                XmlTokenKind::Text,
                XmlTokenKind::CData,
                XmlTokenKind::EmptyTag,
                XmlTokenKind::EndTag,
            ]
        );
        assert_eq!(tokens[3].text, "<root a=\"b>c\">");
        assert_eq!(tokens[5].text, "<![CDATA[x<y]]>");
        let reconstructed: String = tokens.iter().map(|token| token.text.as_str()).collect();
        assert_eq!(reconstructed.as_bytes(), xml);
        let bom = tokenize_xml(b"\xEF\xBB\xBF<r/>").expect("bom tokens");
        assert_eq!(bom[0].kind, XmlTokenKind::Bom);
        assert_eq!(bom[0].span(), 0..3);
    }

    #[test]
    fn xml_tokenizer_rejects_utf16_malformed_and_unterminated() {
        let utf16 = [0xFF, 0xFE, b'<', 0, b'/', 0, b'>', 0];
        assert!(matches!(
            tokenize_xml(&utf16),
            Err(OoxmlError::UnsupportedXmlEncoding { .. })
        ));
        assert!(matches!(
            tokenize_xml(b"<root"),
            Err(OoxmlError::Xml { .. })
        ));
        assert!(matches!(
            tokenize_xml(b"<!-- x"),
            Err(OoxmlError::Xml { .. })
        ));
        assert!(matches!(
            tokenize_xml(&[0xFF, 0xFE]),
            Err(OoxmlError::UnsupportedXmlEncoding { .. })
        ));
    }

    #[test]
    fn xml_token_diff_and_whitelist_verify_span_preserving_edits() {
        let before = b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>";
        let after = b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>2</v></c></row></sheetData></worksheet>";
        let limits = Limits::default();
        let diff = diff_xml_tokens(before, after, &limits).expect("diff");
        assert!(!diff.is_identical());
        assert_eq!(diff.hunks.len(), 1);
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.kind(), XmlTokenHunkKind::Replaced);
        assert_eq!(hunk.before_span, 46..47);
        assert_eq!(hunk.after_span, 46..47);
        assert_eq!(hunk.removed.len(), 1);
        assert_eq!(hunk.added.len(), 1);

        let empty_whitelist = XmlChangeWhitelist::new();
        let rejected = verify_xml_diff(before, after, &empty_whitelist, &limits).expect("verify");
        assert!(!rejected.is_allowed());
        assert_eq!(rejected.unexpected_hunks.len(), 1);

        let whitelist = XmlChangeWhitelist::with_change(46..47, 46..47);
        let accepted = verify_xml_diff(before, after, &whitelist, &limits).expect("verify");
        assert!(accepted.is_allowed());
        assert_eq!(accepted.allowed_hunks, vec![0]);

        let identical = diff_xml_tokens(before, before, &limits).expect("diff");
        assert!(identical.is_identical());
        assert!(identical.before_spans().is_empty());
        assert!(
            verify_xml_diff(before, before, &empty_whitelist, &limits)
                .expect("verify")
                .is_allowed()
        );
    }

    #[test]
    fn xml_token_diff_handles_insertions_deletions_and_limits() {
        let limits = Limits::default();
        let before = b"<a><b/></a>";
        let after = b"<a><b/><c/></a>";
        let diff = diff_xml_tokens(before, after, &limits).expect("diff");
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.hunks[0].kind(), XmlTokenHunkKind::Added);
        assert_eq!(diff.hunks[0].before_span, 7..7);
        assert_eq!(diff.hunks[0].after_span, 7..11);
        assert_eq!(diff.after_spans(), vec![7..11]);

        let small_tokens = XmlDiffLimits {
            max_tokens: 2,
            ..XmlDiffLimits::default()
        };
        assert!(matches!(
            diff_xml_tokens_with_options(before, after, &small_tokens),
            Err(OoxmlError::DiffLimitExceeded { .. })
        ));
        let small_lcs = XmlDiffLimits {
            max_tokens: 100,
            max_lcs_cells: 4,
        };
        assert!(matches!(
            diff_xml_tokens_with_options(before, after, &small_lcs),
            Err(OoxmlError::DiffLimitExceeded { .. })
        ));
        let oversize = Limits::default().with_max_entry_bytes(4);
        assert!(matches!(
            diff_xml_tokens(before, after, &oversize),
            Err(OoxmlError::DiffLimitExceeded { .. })
        ));
    }
}
