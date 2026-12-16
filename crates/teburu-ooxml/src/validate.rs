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

pub use hashes::{
    PartChange, PartHash, PartHashDiff, diff_package_parts, package_part_hashes,
    verify_untouched_parts,
};
pub use summary::{
    CalcSettingsSnapshot, CellSnapshot, DefinedNameSnapshot, ExternalLinkSnapshot, FormulaSnapshot,
    SheetSnapshot, SummaryChange, SummaryChangeKind, SummarySection, TableColumnSnapshot,
    TableSnapshot, WorkbookSummary, WorkbookSummaryDiff, diff_summaries, summarize_document,
    summarize_package, summarize_workbook,
};
pub use xml::{
    AllowedXmlChange, WhitelistedXmlDiff, XmlChangeWhitelist, XmlDiffLimits, XmlToken,
    XmlTokenDiff, XmlTokenHunk, XmlTokenHunkKind, XmlTokenKind, diff_xml_tokens,
    diff_xml_tokens_with_options, tokenize_xml, verify_xml_diff,
};

mod hashes;
mod package;
mod summary;
mod xml;

use package::{classify_expectation, inspect_part_xml, is_xml_payload, some_rels_candidate};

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

#[cfg(test)]
mod tests;
