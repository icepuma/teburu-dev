//! The validated OOXML package wrapper: raw core package + OPC metadata +
//! workbook info/capabilities.

use teburu_core::{
    Limits, Package, PackagePart, PartName, VbaProjectMetadata, VbaProjectProtection,
    WorkbookDocument,
};

use crate::detect::{NamespaceFlavor, OoxmlFormat, OoxmlWorkbookKind};
use crate::error::{OoxmlError, OoxmlResult};
use crate::info::{OoxmlCapabilities, OoxmlInfo};
use crate::opc::{OoxmlMetadata, Relationships};
use crate::writer::emit_package;

/// Read-only view of the raw `vbaProject.bin` part.
///
/// The OOXML layer never rewrites VBA project bytes; emission raw-copies or
/// writes the stored bytes unchanged. Protection parsing belongs to
/// `teburu-vba`, which consumes these immutable bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaProjectView<'a> {
    name: &'a PartName,
    bytes: &'a [u8],
    sha256: String,
    metadata: VbaProjectMetadata,
}

impl<'a> VbaProjectView<'a> {
    /// Returns the canonical part name.
    #[must_use]
    pub const fn name(&self) -> &PartName {
        self.name
    }

    /// Returns the immutable raw `vbaProject.bin` bytes.
    #[must_use]
    pub const fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// Returns the byte length of the VBA project.
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Returns the byte length of the VBA project as `u64`.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// Returns whether the VBA project payload is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Returns the lowercase SHA-256 hex digest of the VBA project bytes.
    #[must_use]
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Returns the effective content type of the VBA project part, if any.
    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.metadata.content_type.as_deref()
    }

    /// Returns the full read-only VBA project metadata (size/hash/content
    /// type/CFB flag/signature parts/protection marker).
    #[must_use]
    pub const fn metadata(&self) -> &VbaProjectMetadata {
        &self.metadata
    }

    /// Returns the OOXML-level protection marker state.
    #[must_use]
    pub const fn protection(&self) -> VbaProjectProtection {
        self.metadata.protection
    }

    /// Returns whether an OOXML-level protection marker was detected.
    #[must_use]
    pub const fn is_protected_marker(&self) -> bool {
        self.metadata.is_protected_marker()
    }
}

/// Returns the original archive bytes exactly when `package` is pristine (no
/// mutations and original archive present); otherwise returns `None`.
///
/// Free-function form of [`OoxmlPackage::emit_original`].
#[must_use]
pub fn emit_original(package: &OoxmlPackage) -> Option<&[u8]> {
    package.emit_original()
}

/// Validated OOXML/OPC package preserving every part payload, entry order, ZIP
/// metadata, and the original archive bytes for F0 pass-through.
///
/// The wrapped [`Package`] owns raw parts and dirty tracking. OPC metadata and
/// capability flags are snapshots from import time; if you mutate the package
/// directly through [`Self::package_mut`], those views become stale until
/// re-imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OoxmlPackage {
    package: Package,
    metadata: OoxmlMetadata,
    info: OoxmlInfo,
    archive_comment: Option<Vec<u8>>,
    limits: Limits,
}

impl OoxmlPackage {
    /// Creates a package wrapper from validated components.
    #[must_use]
    pub(crate) fn from_validated_parts(
        package: Package,
        metadata: OoxmlMetadata,
        info: OoxmlInfo,
        archive_comment: Option<Vec<u8>>,
        limits: Limits,
    ) -> Self {
        Self {
            package,
            metadata,
            info,
            archive_comment,
            limits,
        }
    }

    /// Returns the underlying core [`Package`].
    #[must_use]
    pub const fn package(&self) -> &Package {
        &self.package
    }

    /// Returns mutable access to the underlying core [`Package`] for dirty
    /// modifications (replace/insert/remove parts).
    ///
    /// Mutations mark the package dirty, disabling F0 pass-through. OPC
    /// metadata, relationships, and capability flags are not re-parsed after
    /// direct mutation.
    pub fn package_mut(&mut self) -> &mut Package {
        &mut self.package
    }

    /// Consumes the wrapper and returns the underlying core [`Package`].
    #[must_use]
    pub fn into_package(self) -> Package {
        self.package
    }

    /// Returns the parsed OPC metadata view (content types, relationships,
    /// parts).
    #[must_use]
    pub const fn metadata(&self) -> &OoxmlMetadata {
        &self.metadata
    }

    /// Alias for [`Self::metadata`].
    #[must_use]
    pub const fn opc(&self) -> &OoxmlMetadata {
        &self.metadata
    }

    /// Imports the semantic workbook and wraps it together with this package in
    /// a [`WorkbookDocument`], consuming the package without cloning it.
    ///
    /// The package bytes are not mutated; a pristine package yields an
    /// F0-eligible document.
    ///
    /// # Errors
    ///
    /// Returns a typed [`OoxmlError`] from semantic import or document
    /// validation.
    pub fn into_document(self, limits: &Limits) -> OoxmlResult<WorkbookDocument> {
        crate::import::import_document_owned(self, limits)
    }

    /// Returns validated workbook info and capability flags.
    #[must_use]
    pub const fn info(&self) -> &OoxmlInfo {
        &self.info
    }

    /// Returns the capability and opaque-part report.
    #[must_use]
    pub const fn capabilities(&self) -> &OoxmlCapabilities {
        self.info.capabilities()
    }

    /// Returns the workbook flavor.
    #[must_use]
    pub const fn kind(&self) -> OoxmlWorkbookKind {
        self.info.kind()
    }

    /// Returns the SpreadsheetML namespace flavor.
    #[must_use]
    pub const fn namespace_flavor(&self) -> NamespaceFlavor {
        self.info.namespace_flavor()
    }

    /// Returns the compact format descriptor.
    #[must_use]
    pub const fn format(&self) -> OoxmlFormat {
        self.info.format()
    }

    /// Returns the canonical workbook main part name.
    #[must_use]
    pub const fn workbook_part(&self) -> &PartName {
        self.info.workbook_part()
    }

    /// Returns the original archive bytes supplied at import time, if any.
    #[must_use]
    pub fn original_archive(&self) -> Option<&[u8]> {
        self.package.original_archive()
    }

    /// Returns whether original archive bytes are stored.
    #[must_use]
    pub fn has_original_archive(&self) -> bool {
        self.package.has_original_archive()
    }

    /// Returns the raw ZIP archive comment bytes from the original archive, if
    /// non-empty.
    #[must_use]
    pub fn archive_comment(&self) -> Option<&[u8]> {
        self.archive_comment.as_deref()
    }

    /// Returns the limits used for import and default emission.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Returns whether the package is untouched and eligible for F0
    /// pass-through.
    #[must_use]
    pub fn is_pristine(&self) -> bool {
        self.package.is_pristine()
    }

    /// Returns the original archive bytes exactly when the package is pristine
    /// (no mutations and original archive present); otherwise `None`.
    ///
    /// This is the F0 pass-through accessor: a pristine package emits the
    /// original archive byte-for-byte, never a re-zipped equivalent.
    #[must_use]
    pub fn emit_original(&self) -> Option<&[u8]> {
        if self.package.is_pristine() {
            self.package.original_archive()
        } else {
            None
        }
    }

    /// Emits the package.
    ///
    /// - Pristine package with original archive bytes: returns those bytes
    ///   exactly (F0).
    /// - Dirty or archive-less package: writes a valid OPC ZIP preserving part
    ///   order, raw payloads, and entry metadata as far as the ZIP writer
    ///   allows (F1 package-level emission). Untouched parts with a valid
    ///   original archive are raw-copied.
    ///
    /// Uses the limits stored at import time; use [`Self::emit_with_limits`]
    /// to override them.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError`] for invalid package state, exceeded limits, or
    /// ZIP metadata that cannot be represented.
    pub fn emit(&self) -> OoxmlResult<Vec<u8>> {
        emit_package(&self.package, &self.limits)
    }

    /// Emits the package using the supplied limits.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError`] for invalid package state, exceeded limits, or
    /// ZIP metadata that cannot be represented.
    pub fn emit_with_limits(&self, limits: &Limits) -> OoxmlResult<Vec<u8>> {
        emit_package(&self.package, limits)
    }

    /// Returns read-only raw `vbaProject.bin` bytes, if present.
    #[must_use]
    pub fn vba_project_bytes(&self) -> Option<&[u8]> {
        self.package.vba_project_bytes()
    }

    /// Returns a read-only view of the raw `vbaProject.bin` part including its
    /// part name and SHA-256 digest, if present.
    #[must_use]
    pub fn vba_project(&self) -> Option<VbaProjectView<'_>> {
        let part = self.package.vba_project_part()?;
        let bytes = part.payload();
        let mut metadata = self.package.vba_project_metadata()?;
        // Enrich with relationship-derived signature parts where present.
        for relationship_part in self.package.parts() {
            let Some(source) = crate::opc::source_for_relationships_part(relationship_part.name())
            else {
                continue;
            };
            if let Ok(relationships) = crate::opc::parse_relationships(
                relationship_part.name(),
                source,
                relationship_part.payload(),
                &teburu_core::Limits::default(),
            ) {
                for relationship in relationships.items() {
                    if relationship.rel_type().ends_with("/vbaProjectSignature")
                        && let crate::opc::RelationshipTarget::Internal(target) =
                            relationship.target()
                        && self.package.contains(target)
                        && !metadata.signature_parts.contains(target)
                    {
                        metadata.signature_parts.push(target.clone());
                    }
                }
            }
        }
        metadata.signature_parts.sort();
        if !metadata.signature_parts.is_empty() {
            metadata.protection = VbaProjectProtection::ProtectedMarker;
        }
        let sha256 = metadata.sha256.clone();
        Some(VbaProjectView {
            name: part.name(),
            bytes,
            sha256,
            metadata,
        })
    }

    /// Returns the effective content type for a part.
    #[must_use]
    pub fn content_type_for(&self, part: &PartName) -> Option<&str> {
        self.metadata.content_type_for_part(part)
    }

    /// Returns relationships owned by a part, if a relationships stream exists.
    #[must_use]
    pub fn relationships_for_part(&self, part: &PartName) -> Option<&Relationships> {
        self.metadata.relationships_for_part(part)
    }

    /// Replaces an existing part's payload while preserving its metadata,
    /// content type, and role.
    ///
    /// Returns `true` when the payload changed and the package became dirty;
    /// returns `false` (and leaves the package pristine) when the payload bytes
    /// are identical.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidPartName`] for an invalid part name or
    /// [`OoxmlError::PartNotFound`] if the part does not exist.
    pub fn replace_part_payload(
        &mut self,
        name: &str,
        payload: impl Into<Vec<u8>>,
    ) -> OoxmlResult<bool> {
        let parsed = PartName::new(name).map_err(|error| OoxmlError::InvalidPartName {
            name: name.to_owned(),
            detail: error.to_string(),
        })?;
        if is_vba_project_part_name(&parsed) {
            return Err(OoxmlError::VbaProjectReadOnly {
                detail: format!("refusing to replace VBA project part {parsed}"),
            });
        }
        let Some(existing) = self.package.part(&parsed).cloned() else {
            return Err(OoxmlError::PartNotFound {
                name: parsed.to_string(),
            });
        };
        let mut replacement =
            PackagePart::new(parsed, payload).with_metadata(existing.metadata().clone());
        if let Some(content_type) = existing.content_type() {
            replacement = replacement.with_content_type(content_type.to_owned());
        }
        if let Some(role) = existing.role() {
            replacement = replacement.with_role(role.clone());
        }
        let previous = self.package.replace_part(replacement)?;
        Ok(previous.is_some())
    }

    /// Inserts a new raw part, marking the package dirty.
    ///
    /// # Errors
    ///
    /// Returns duplicate/case-conflict errors from the core package model.
    pub fn insert_part(&mut self, part: PackagePart) -> OoxmlResult<()> {
        if matches!(part.role(), Some(teburu_core::PartRole::VbaProject))
            || is_vba_project_part_name(part.name())
        {
            return Err(OoxmlError::VbaProjectReadOnly {
                detail: format!("refusing to insert VBA project part {}", part.name()),
            });
        }
        self.package.insert_part(part)?;
        Ok(())
    }

    /// Removes a part by name, marking the package dirty.
    ///
    /// # Errors
    ///
    /// Returns [`OoxmlError::InvalidPartName`] for an invalid part name.
    pub fn remove_part(&mut self, name: &str) -> OoxmlResult<Option<PackagePart>> {
        let parsed = PartName::new(name).map_err(|error| OoxmlError::InvalidPartName {
            name: name.to_owned(),
            detail: error.to_string(),
        })?;
        if is_vba_project_part_name(&parsed) {
            return Err(OoxmlError::VbaProjectReadOnly {
                detail: format!("refusing to remove VBA project part {parsed}"),
            });
        }
        Ok(self.package.remove_part(&parsed))
    }
}

fn is_vba_project_part_name(name: &PartName) -> bool {
    name.as_str()
        .eq_ignore_ascii_case(teburu_core::VBA_PROJECT_PART_NAME)
        || name
            .as_str()
            .to_ascii_lowercase()
            .ends_with("/vbaproject.bin")
}
