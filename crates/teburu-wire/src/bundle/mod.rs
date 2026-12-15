//! Lossless `WorkbookBundle` export/import for Teburu.
//!
//! A bundle is a versioned, self-contained, storage-agnostic representation of
//! a workbook's full state: a canonical semantic workbook/document snapshot,
//! ordered OPC package entries, a deterministic property graph (`nodes`/
//! `edges`), and content-addressed raw blobs (package part payloads plus the
//! original archive for F0 pass-through).
//!
//! The normative schema is documented in `docs/schema/bundle-v1.md`.
//!
//! # Encodings
//!
//! Three encodings decode to the identical logical bundle:
//!
//! 1. **Canonical single-file JSON** ([`WorkbookBundle::to_canonical_json_string`],
//!    [`WorkbookBundle::to_json_bytes`], [`WorkbookBundle::from_json_str`],
//!    [`WorkbookBundle::from_json_bytes`]) with blobs embedded as strict Base64.
//! 2. **NDJSON tables + blob files** as an in-memory directory map
//!    ([`WorkbookBundle::to_directory_map`], [`WorkbookBundle::from_directory_map`])
//!    with `manifest.json`, `nodes.ndjson`, `edges.ndjson`,
//!    `package_entries.ndjson`, and `blobs/<sha256>` entries.
//! 3. **Deterministic ZIP container** wrapping the same layout
//!    ([`WorkbookBundle::to_zip_bytes`], [`WorkbookBundle::from_zip_bytes`]).
//!
//! Streaming NDJSON table writers/readers are provided by
//! [`BundleNdjsonWriter`] and [`BundleNdjsonReader`].
//!
//! # Export and restore
//!
//! * [`WorkbookBundle::from_document`] captures a complete
//!   [`teburu_core::WorkbookDocument`] (package, semantic workbook, revision,
//!   committed edits, overlays, capabilities, fidelity, diagnostics, limits)
//!   together with its [`teburu_graph::WorkbookGraph`].
//! * [`WorkbookBundle::from_parts`] / [`WorkbookBundle::from_parts_with_revision`]
//!   build a bundle from bare `Package`, `Workbook`, and graph values (revision
//!   is read from the graph's `Workbook` node unless supplied explicitly).
//! * [`WorkbookBundle::from_graph`] / [`WorkbookBundle::from_graph_with_metadata`]
//!   / [`WorkbookBundle::to_graph_only`] build a **graph-only projection**
//!   containing nodes/edges and manifest metadata without package blobs or
//!   workbook state. Graph-only bundles are read-only: restore yields a
//!   [`RestoredBundle`] with `read_only = true` and no package/workbook/document.
//! * [`WorkbookBundle::restore`] returns a [`RestoredBundle`] with the
//!   reconstructed core [`teburu_core::Package`], [`teburu_core::Workbook`],
//!   [`teburu_core::WorkbookDocument`] (full bundles only), graph node/edge
//!   records validated with [`teburu_graph::validate_graph`], blobs, and
//!   manifest metadata. No OOXML dependency is involved: OOXML emission in a
//!   higher layer consumes the restored `Package`/original archive (F0) or the
//!   restored document (modified emission).
//!
//! # Fail-closed validation
//!
//! Decoders reject malformed JSON/NDJSON/Base64, truncated or unsafe ZIP
//! containers, path traversal or duplicate part/container entries, schema
//! versions newer than v1, unknown structural fields, duplicate IDs, missing,
//! unreferenced, or corrupt blobs, count/hash mismatches, graph invariant
//! violations, invalid workbook/document state, and exceeded
//! [`BundleLimits`]. Atomic decode semantics mean no partially constructed
//! bundle is returned on error.
//!
//! # No storage adapters
//!
//! Per ADR-0011 this crate exposes pure encode/decode and in-memory helper
//! APIs only. There are no database drivers, storage adapter traits, ORMs, or
//! persistence clients.
//!
//! # Example
//!
//! ```
//! use teburu_core::{
//!     Limits, Package, Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookDocument,
//!     WorkbookId,
//! };
//! use teburu_graph::WorkbookGraph;
//! use teburu_wire::bundle::WorkbookBundle;
//!
//! let workbook_id = WorkbookId::derive(&[b"bundle-doc-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let mut workbook = Workbook::new(workbook_id);
//! workbook
//!     .add_sheet(Sheet::new(
//!         sheet_id,
//!         SheetName::new("Sheet1").expect("sheet name"),
//!         SheetKind::Worksheet,
//!     ))
//!     .expect("sheet");
//! let package = Package::from_parts(Vec::new(), None).expect("package");
//! let document =
//!     WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
//! let graph = WorkbookGraph::from_document(&document).graph;
//! let bundle = WorkbookBundle::from_document(&document, &graph).expect("bundle");
//! let json = bundle.to_canonical_json_string().expect("canonical json");
//! let restored = WorkbookBundle::from_json_str(&json)
//!     .expect("decode")
//!     .restore()
//!     .expect("restore");
//! assert_eq!(restored.package().expect("package"), document.package());
//! assert_eq!(restored.document().expect("document"), &document);
//! # Ok::<(), teburu_wire::BundleError>(())
//! ```

pub mod codec;
pub(crate) mod convert;
pub mod dto;
pub mod error;
pub mod limits;
pub mod migrate;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{Read, Write};
use std::str::FromStr;

use teburu_core::diagnostic::Diagnostic;
use teburu_core::document::{DocumentEdit, FidelityReport, WorkbookCapabilities, WorkbookDocument};
use teburu_core::ids::{Revision, SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{Package, PackageError, PartName};
use teburu_core::sha256::sha256_hex;
use teburu_core::sheet::CellContent;
use teburu_core::value::CellValue;
use teburu_core::workbook::Workbook;
use teburu_graph::model::{Edge, Node, NodeKind};
use teburu_graph::value::GraphValue;
use teburu_graph::{
    GraphComputationOverlay, WorkbookGraph, validate_graph as validate_graph_domain,
};

pub use codec::{
    BundleNdjsonReader, BundleNdjsonWriter, decode_ndjson_records, encode_ndjson_records,
};
pub use dto::{
    BlobDescriptorDto, BlobRecordDto, BundleCountsDto, BundleHashesDto, BundleJsonDto,
    BundleKindDto, BundleManifestDto, CalcSettingsDto, CellChangeDto, CellComputationDto,
    CellContentDto, CellStateDto, CellValueDto, ComputationStateDto, DefinedNameDto, DiagnosticDto,
    DiagnosticLocationDto, DocumentStateDto, DynamicDependencyDto, EdgeRecordDto, ExternalLinkDto,
    FidelityReportDto, FormulaDto, FormulaKindDto, LimitsDto, NodeRecordDto, OverlayDto,
    PackageEntryDto, SheetCellDto, SheetDto, SpillAnchorDto, SpillChildDto, SpillStateDto,
    TableColumnDto, TableDto, WorkbookCapabilitiesDto, WorkbookDto, WorkbookMetadataDto,
    ZipEntryMetadataDto,
};
pub use error::BundleError;
pub use limits::BundleLimits;
pub use migrate::{
    MIGRATIONS, SCHEMA_ID, SCHEMA_VERSION, SchemaMigration, manifest_schema_version,
    migrate_manifest_to_current, schema_id,
};

use convert::{
    capabilities_from_dto, capabilities_to_dto, change_from_dto, change_to_dto,
    computation_from_dto, computation_to_dto, diagnostic_from_dto, diagnostic_to_dto,
    edge_from_dto, edge_to_dto, fidelity_from_dto, fidelity_to_dto, limits_from_dto, limits_to_dto,
    node_from_dto, node_to_dto, overlay_from_dto, overlay_to_dto, package_part_from_dto,
    part_role_from_wire, part_role_to_wire, workbook_from_dto, workbook_to_dto,
    zip_metadata_from_dto, zip_metadata_to_dto,
};

/// Snapshot context for full-bundle construction.
struct FullBundleContext {
    baseline_revision: u64,
    limits: LimitsDto,
    changes: Vec<CellChangeDto>,
    overlays: Vec<OverlayDto>,
}

/// Manifest/document metadata captured for full-bundle construction.
struct FullBundleExtras {
    context: FullBundleContext,
    computation: Option<ComputationStateDto>,
    persist_computed_values: Option<bool>,
    capabilities: WorkbookCapabilitiesDto,
    fidelity: FidelityReportDto,
    diagnostics: Vec<DiagnosticDto>,
}

type EncodedPackage = (Vec<PackageEntryDto>, Vec<BundleBlob>, Option<String>);

/// Portable single-file bundle format selection for convenience encode/decode
/// functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleFormat {
    /// Canonical self-contained single-file JSON with Base64-embedded blobs.
    Json,
    /// Deterministic ZIP container wrapping the NDJSON tables + blob layout.
    ZipContainer,
}

/// Encodes a bundle in the requested single-file format using default limits.
///
/// # Errors
///
/// Returns a [`BundleError`] on serialization or limit failure.
pub fn encode_bundle(
    bundle: &WorkbookBundle,
    format: BundleFormat,
) -> Result<Vec<u8>, BundleError> {
    match format {
        BundleFormat::Json => bundle.to_json_bytes(),
        BundleFormat::ZipContainer => bundle.to_zip_bytes(),
    }
}

/// Decodes a bundle in the requested single-file format using default limits.
///
/// The returned bundle is fully validated; use [`WorkbookBundle::restore`] to
/// obtain domain objects and metadata.
///
/// # Errors
///
/// Returns a [`BundleError`] on invalid input, integrity failure, limit
/// exhaustion, or domain validation failure.
pub fn decode_bundle(input: &[u8], format: BundleFormat) -> Result<WorkbookBundle, BundleError> {
    match format {
        BundleFormat::Json => WorkbookBundle::from_json_bytes(input),
        BundleFormat::ZipContainer => WorkbookBundle::from_zip_bytes(input),
    }
}

/// Options for graph-only projection manifests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphBundleMetadata {
    /// Optional source format tag (for example `xlsx`).
    pub source_format: Option<String>,
    /// Optional revision override; otherwise read from the graph's `Workbook`
    /// node `revision` property.
    pub revision: Option<Revision>,
}

/// One content-addressed blob in a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleBlob {
    /// SHA-256 digest as 64 lowercase hexadecimal characters.
    pub sha256: String,
    /// Media type hint.
    pub media_type: String,
    /// Byte length of `bytes`.
    pub size: u64,
    /// Raw blob bytes.
    pub bytes: Vec<u8>,
}

impl BundleBlob {
    /// Creates a blob, computing its SHA-256 digest and size.
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>, media_type: impl Into<String>) -> Self {
        let sha256 = sha256_hex(&bytes);
        let size = bytes.len() as u64;
        Self {
            sha256,
            media_type: media_type.into(),
            size,
            bytes,
        }
    }
}

/// Logical `WorkbookBundle`: manifest, package entries, graph tables, and
/// content-addressed blobs.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookBundle {
    pub(crate) manifest: BundleManifestDto,
    pub(crate) package_entries: Vec<PackageEntryDto>,
    pub(crate) nodes: Vec<NodeRecordDto>,
    pub(crate) edges: Vec<EdgeRecordDto>,
    pub(crate) blobs: Vec<BundleBlob>,
}

impl WorkbookBundle {
    /// Creates a full lossless bundle from a package, semantic workbook, and
    /// property graph.
    ///
    /// Revision is read from the graph's `Workbook` node `revision` property.
    /// The resulting document state records no committed edits or overlays and
    /// default document limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the graph, workbook, or package is invalid
    /// or exceeds default [`BundleLimits`].
    pub fn from_parts(
        package: &Package,
        workbook: &Workbook,
        graph: &WorkbookGraph,
    ) -> Result<Self, BundleError> {
        let limits = BundleLimits::default();
        let revision = graph_manifest_revision(graph)?;
        Self::from_parts_internal(
            package,
            workbook,
            graph,
            revision,
            FullBundleExtras {
                context: FullBundleContext {
                    baseline_revision: revision.get(),
                    limits: limits_to_dto(&limits.core),
                    changes: Vec::new(),
                    overlays: Vec::new(),
                },
                computation: None,
                persist_computed_values: None,
                capabilities: capabilities_to_dto(&WorkbookCapabilities::detect(workbook, package)),
                fidelity: FidelityReportDto::default(),
                diagnostics: Vec::new(),
            },
            &limits,
        )
    }

    /// Creates a full lossless bundle with an explicit revision.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the graph, workbook, or package is invalid
    /// or exceeds default [`BundleLimits`].
    pub fn from_parts_with_revision(
        package: &Package,
        workbook: &Workbook,
        graph: &WorkbookGraph,
        revision: Revision,
    ) -> Result<Self, BundleError> {
        let limits = BundleLimits::default();
        Self::from_parts_internal(
            package,
            workbook,
            graph,
            revision,
            FullBundleExtras {
                context: FullBundleContext {
                    baseline_revision: revision.get(),
                    limits: limits_to_dto(&limits.core),
                    changes: Vec::new(),
                    overlays: Vec::new(),
                },
                computation: None,
                persist_computed_values: None,
                capabilities: capabilities_to_dto(&WorkbookCapabilities::detect(workbook, package)),
                fidelity: FidelityReportDto::default(),
                diagnostics: Vec::new(),
            },
            &limits,
        )
    }

    /// Creates a full lossless bundle using explicit export limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid or exceeded, or if the
    /// inputs fail validation.
    pub fn from_parts_with_limits(
        package: &Package,
        workbook: &Workbook,
        graph: &WorkbookGraph,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        let revision = graph_manifest_revision(graph)?;
        Self::from_parts_internal(
            package,
            workbook,
            graph,
            revision,
            FullBundleExtras {
                context: FullBundleContext {
                    baseline_revision: revision.get(),
                    limits: limits_to_dto(&limits.core),
                    changes: Vec::new(),
                    overlays: Vec::new(),
                },
                computation: None,
                persist_computed_values: None,
                capabilities: capabilities_to_dto(&WorkbookCapabilities::detect(workbook, package)),
                fidelity: FidelityReportDto::default(),
                diagnostics: Vec::new(),
            },
            limits,
        )
    }

    /// Creates a full lossless bundle with an explicit revision and limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid or exceeded, or if the
    /// inputs fail validation.
    pub fn from_parts_with_revision_and_limits(
        package: &Package,
        workbook: &Workbook,
        graph: &WorkbookGraph,
        revision: Revision,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        Self::from_parts_internal(
            package,
            workbook,
            graph,
            revision,
            FullBundleExtras {
                context: FullBundleContext {
                    baseline_revision: revision.get(),
                    limits: limits_to_dto(&limits.core),
                    changes: Vec::new(),
                    overlays: Vec::new(),
                },
                computation: None,
                persist_computed_values: None,
                capabilities: capabilities_to_dto(&WorkbookCapabilities::detect(workbook, package)),
                fidelity: FidelityReportDto::default(),
                diagnostics: Vec::new(),
            },
            limits,
        )
    }

    /// Creates a full lossless bundle from a [`WorkbookDocument`] and its
    /// property graph, preserving revision, committed edits, overlays,
    /// capabilities, fidelity report, diagnostics, and document limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the inputs are invalid or exceed default
    /// [`BundleLimits`].
    pub fn from_document(
        document: &WorkbookDocument,
        graph: &WorkbookGraph,
    ) -> Result<Self, BundleError> {
        Self::from_document_with_limits(document, graph, &BundleLimits::default())
    }

    /// Creates a full lossless bundle from a [`WorkbookDocument`] with explicit
    /// export limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid or exceeded, or if the
    /// inputs fail validation.
    pub fn from_document_with_limits(
        document: &WorkbookDocument,
        graph: &WorkbookGraph,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        let revision = document.revision();
        let changes = document
            .changes()
            .iter()
            .map(|change| change_to_dto(change, "document.change"))
            .collect::<Result<Vec<_>, BundleError>>()?;
        let overlays = document
            .overlays()
            .map(overlay_to_dto)
            .collect::<Result<Vec<_>, BundleError>>()?;
        let baseline_revision = if changes.is_empty() {
            revision.get()
        } else {
            revision
                .get()
                .saturating_sub(u64::try_from(changes.len()).unwrap_or(u64::MAX))
        };
        let diagnostics = document
            .diagnostics()
            .iter()
            .map(diagnostic_to_dto)
            .collect::<Result<Vec<_>, BundleError>>()?;
        Self::from_parts_internal(
            document.package(),
            document.workbook(),
            graph,
            revision,
            FullBundleExtras {
                context: FullBundleContext {
                    baseline_revision,
                    limits: limits_to_dto(document.limits()),
                    changes,
                    overlays,
                },
                computation: None,
                persist_computed_values: None,
                capabilities: capabilities_to_dto(document.capabilities()),
                fidelity: fidelity_to_dto(document.fidelity()),
                diagnostics,
            },
            limits,
        )
    }

    /// Creates a full lossless bundle with persisted calculation/provenance
    /// state (`M7-02`). `persist_computed_values = false` omits computed values
    /// from both the persisted state and the enriched graph node properties
    /// while preserving provenance, dirty flags, revision/epoch, spill
    /// relationships, and dependency markers.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if inputs are invalid, the overlay is invalid,
    /// or limits are exceeded.
    pub fn from_document_with_computation(
        document: &WorkbookDocument,
        graph: &WorkbookGraph,
        computation: &GraphComputationOverlay,
        persist_computed_values: bool,
    ) -> Result<Self, BundleError> {
        Self::from_document_with_computation_and_limits(
            document,
            graph,
            computation,
            persist_computed_values,
            &BundleLimits::default(),
        )
    }

    /// Creates a full lossless bundle with persisted calculation/provenance
    /// state and explicit export limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if inputs are invalid, the overlay is invalid,
    /// or limits are exceeded.
    pub fn from_document_with_computation_and_limits(
        document: &WorkbookDocument,
        graph: &WorkbookGraph,
        computation: &GraphComputationOverlay,
        persist_computed_values: bool,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        let revision = document.revision();
        let changes = document
            .changes()
            .iter()
            .map(|change| change_to_dto(change, "document.change"))
            .collect::<Result<Vec<_>, BundleError>>()?;
        let overlays = document
            .overlays()
            .map(overlay_to_dto)
            .collect::<Result<Vec<_>, BundleError>>()?;
        let baseline_revision = if changes.is_empty() {
            revision.get()
        } else {
            revision
                .get()
                .saturating_sub(u64::try_from(changes.len()).unwrap_or(u64::MAX))
        };
        let diagnostics = document
            .diagnostics()
            .iter()
            .map(diagnostic_to_dto)
            .collect::<Result<Vec<_>, BundleError>>()?;
        let effective_overlay;
        let overlay_ref = if persist_computed_values {
            computation
        } else {
            effective_overlay = computation.without_computed_values();
            &effective_overlay
        };
        overlay_ref
            .validate()
            .map_err(|reason| BundleError::InvalidField {
                context: "document.computation",
                field: "computation",
                reason,
            })?;
        let computation_dto = Some(computation_to_dto(overlay_ref)?);
        Self::from_parts_internal(
            document.package(),
            document.workbook(),
            graph,
            revision,
            FullBundleExtras {
                context: FullBundleContext {
                    baseline_revision,
                    limits: limits_to_dto(document.limits()),
                    changes,
                    overlays,
                },
                computation: computation_dto,
                persist_computed_values: Some(persist_computed_values),
                capabilities: capabilities_to_dto(document.capabilities()),
                fidelity: fidelity_to_dto(document.fidelity()),
                diagnostics,
            },
            limits,
        )
    }

    fn from_parts_internal(
        package: &Package,
        workbook: &Workbook,
        graph: &WorkbookGraph,
        revision: Revision,
        extras: FullBundleExtras,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        limits.validate()?;
        validate_export_inputs(package, workbook, graph, &limits.core)?;

        let workbook_dto = workbook_to_dto(workbook)?;
        let document = DocumentStateDto {
            baseline_revision: extras.context.baseline_revision,
            limits: extras.context.limits,
            workbook: workbook_dto,
            changes: extras.context.changes,
            overlays: extras.context.overlays,
            computation: extras.computation,
        };
        let (package_entries, blobs, original_archive_blob) = encode_package(package)?;
        let (mut nodes, edges) = encode_graph(graph)?;
        if extras.persist_computed_values == Some(false) {
            for node in &mut nodes {
                node.properties.remove("calc_computed_value_kind");
                node.properties.remove("calc_computed_value");
            }
        }
        let blob_descriptors = encode_blob_descriptors(&blobs);
        let hashes = compute_hashes(
            Some(&document),
            &package_entries,
            &nodes,
            &edges,
            &blob_descriptors,
        )?;
        let manifest = BundleManifestDto {
            schema: SCHEMA_ID.to_owned(),
            schema_version: SCHEMA_VERSION,
            kind: BundleKindDto::Full,
            workbook_id: workbook.id().as_str().to_owned(),
            revision: revision.get(),
            source_format: None,
            source_sha256: original_archive_blob.clone(),
            original_archive_blob,
            counts: BundleCountsDto {
                package_entries: package_entries.len() as u64,
                nodes: nodes.len() as u64,
                edges: edges.len() as u64,
                blobs: blobs.len() as u64,
            },
            hashes,
            blob_descriptors,
            capabilities: extras.capabilities,
            fidelity: extras.fidelity,
            diagnostics: extras.diagnostics,
            document: Some(document),
            persist_computed_values: extras.persist_computed_values,
        };
        let bundle = Self {
            manifest,
            package_entries,
            nodes,
            edges,
            blobs,
        };
        bundle.check_bundle_limits(limits)?;
        bundle.validate_structure()?;
        Ok(bundle)
    }

    /// Creates a graph-only (read-only for workbook emission) projection bundle
    /// from a property graph.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the graph is invalid, lacks a valid
    /// `Workbook` root node with a parseable id/revision, or exceeds default
    /// limits.
    pub fn from_graph(graph: &WorkbookGraph) -> Result<Self, BundleError> {
        Self::from_graph_with_metadata(graph, &GraphBundleMetadata::default())
    }

    /// Creates a graph-only projection bundle with optional manifest metadata.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the graph or metadata is invalid or exceeds
    /// default limits.
    pub fn from_graph_with_metadata(
        graph: &WorkbookGraph,
        metadata: &GraphBundleMetadata,
    ) -> Result<Self, BundleError> {
        Self::from_graph_with_limits(graph, metadata, &BundleLimits::default())
    }

    /// Creates a graph-only projection bundle with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid or exceeded, or the graph
    /// is invalid.
    pub fn from_graph_with_limits(
        graph: &WorkbookGraph,
        metadata: &GraphBundleMetadata,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        limits.validate()?;
        validate_graph_errors(graph.validate())?;
        let (workbook_id, graph_revision) = graph_manifest_identity(graph)?;
        let revision = metadata.revision.unwrap_or(graph_revision);
        let (nodes, edges) = encode_graph(graph)?;
        let empty_entries: Vec<PackageEntryDto> = Vec::new();
        let empty_descriptors: Vec<BlobDescriptorDto> = Vec::new();
        let hashes = compute_hashes(None, &empty_entries, &nodes, &edges, &empty_descriptors)?;
        let manifest = BundleManifestDto {
            schema: SCHEMA_ID.to_owned(),
            schema_version: SCHEMA_VERSION,
            kind: BundleKindDto::GraphOnly,
            workbook_id: workbook_id.as_str().to_owned(),
            revision: revision.get(),
            source_format: metadata.source_format.clone(),
            source_sha256: None,
            original_archive_blob: None,
            counts: BundleCountsDto {
                package_entries: 0,
                nodes: nodes.len() as u64,
                edges: edges.len() as u64,
                blobs: 0,
            },
            hashes,
            blob_descriptors: empty_descriptors,
            capabilities: WorkbookCapabilitiesDto::default(),
            fidelity: FidelityReportDto::default(),
            diagnostics: Vec::new(),
            document: None,
            persist_computed_values: None,
        };
        let bundle = Self {
            manifest,
            package_entries: empty_entries,
            nodes,
            edges,
            blobs: Vec::new(),
        };
        bundle.check_bundle_limits(limits)?;
        bundle.validate_structure()?;
        Ok(bundle)
    }

    /// Creates a graph-only, read-only projection of this bundle's nodes,
    /// edges, and manifest metadata.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the projection would exceed default limits
    /// or violate invariants.
    pub fn to_graph_only(&self) -> Result<Self, BundleError> {
        let limits = BundleLimits::default();
        let empty_entries: Vec<PackageEntryDto> = Vec::new();
        let empty_descriptors: Vec<BlobDescriptorDto> = Vec::new();
        let hashes = compute_hashes(
            None,
            &empty_entries,
            &self.nodes,
            &self.edges,
            &empty_descriptors,
        )?;
        let manifest = BundleManifestDto {
            schema: SCHEMA_ID.to_owned(),
            schema_version: SCHEMA_VERSION,
            kind: BundleKindDto::GraphOnly,
            workbook_id: self.manifest.workbook_id.clone(),
            revision: self.manifest.revision,
            source_format: self.manifest.source_format.clone(),
            source_sha256: None,
            original_archive_blob: None,
            counts: BundleCountsDto {
                package_entries: 0,
                nodes: self.nodes.len() as u64,
                edges: self.edges.len() as u64,
                blobs: 0,
            },
            hashes,
            blob_descriptors: empty_descriptors,
            capabilities: self.manifest.capabilities.clone(),
            fidelity: self.manifest.fidelity.clone(),
            diagnostics: self.manifest.diagnostics.clone(),
            document: None,
            persist_computed_values: self.manifest.persist_computed_values,
        };
        let bundle = Self {
            manifest,
            package_entries: empty_entries,
            nodes: self.nodes.clone(),
            edges: self.edges.clone(),
            blobs: Vec::new(),
        };
        bundle.check_bundle_limits(&limits)?;
        bundle.validate_structure()?;
        Ok(bundle)
    }

    /// Sets the descriptive source format tag in the manifest.
    #[must_use]
    pub fn with_source_format(mut self, source_format: impl Into<String>) -> Self {
        self.manifest.source_format = Some(source_format.into());
        self
    }

    /// Returns the manifest.
    #[must_use]
    pub const fn manifest(&self) -> &BundleManifestDto {
        &self.manifest
    }

    /// Returns the bundle kind.
    #[must_use]
    pub const fn kind(&self) -> BundleKindDto {
        self.manifest.kind
    }

    /// Returns whether this is a graph-only projection.
    #[must_use]
    pub const fn is_graph_only(&self) -> bool {
        matches!(self.manifest.kind, BundleKindDto::GraphOnly)
    }

    /// Returns whether this is a full lossless workbook bundle.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        matches!(self.manifest.kind, BundleKindDto::Full)
    }

    /// Returns the bundle revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        Revision::new(self.manifest.revision)
    }

    /// Returns the workbook id stored in the manifest.
    #[must_use]
    pub fn workbook_id(&self) -> &str {
        &self.manifest.workbook_id
    }

    /// Returns ordered package entries.
    #[must_use]
    pub fn package_entries(&self) -> &[PackageEntryDto] {
        &self.package_entries
    }

    /// Returns graph node wire records.
    #[must_use]
    pub fn nodes(&self) -> &[NodeRecordDto] {
        &self.nodes
    }

    /// Returns graph edge wire records.
    #[must_use]
    pub fn edges(&self) -> &[EdgeRecordDto] {
        &self.edges
    }

    /// Returns unique content-addressed blobs in ascending digest order.
    #[must_use]
    pub fn blobs(&self) -> &[BundleBlob] {
        &self.blobs
    }

    /// Looks up a blob by SHA-256 digest.
    #[must_use]
    pub fn blob(&self, sha256: &str) -> Option<&BundleBlob> {
        self.blobs.iter().find(|blob| blob.sha256 == sha256)
    }

    /// Converts the wire graph records into validated domain graph records.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if an ID/kind/property is invalid or graph
    /// invariants fail.
    pub fn graph_records(&self) -> Result<(Vec<Node>, Vec<Edge>), BundleError> {
        decode_graph_records(&self.nodes, &self.edges)
    }

    /// Encodes the bundle as canonical single-file JSON with embedded blobs.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization fails or the default output
    /// limit is exceeded.
    pub fn to_canonical_json_string(&self) -> Result<String, BundleError> {
        codec::encode_json_string(self, &BundleLimits::default())
    }

    /// Encodes the bundle as canonical single-file JSON with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid/exceeded or serialization
    /// fails.
    pub fn to_canonical_json_string_with_limits(
        &self,
        limits: &BundleLimits,
    ) -> Result<String, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::encode_json_string(self, limits)
    }

    /// Encodes the bundle as canonical single-file JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization fails or the default output
    /// limit is exceeded.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, BundleError> {
        codec::encode_json_bytes(self, &BundleLimits::default())
    }

    /// Encodes the bundle as canonical single-file JSON bytes with explicit
    /// limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid/exceeded or serialization
    /// fails.
    pub fn to_json_bytes_with_limits(&self, limits: &BundleLimits) -> Result<Vec<u8>, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::encode_json_bytes(self, limits)
    }

    /// Writes canonical single-file JSON to a caller-provided writer.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization or writing fails.
    pub fn write_canonical_json<W: Write + ?Sized>(
        &self,
        writer: &mut W,
    ) -> Result<(), BundleError> {
        codec::write_json(self, writer, &BundleLimits::default())
    }

    /// Writes canonical single-file JSON to a caller-provided writer with
    /// explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid/exceeded or writing fails.
    pub fn write_canonical_json_with_limits<W: Write + ?Sized>(
        &self,
        writer: &mut W,
        limits: &BundleLimits,
    ) -> Result<(), BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::write_json(self, writer, limits)
    }

    /// Decodes a bundle from canonical (or compatible) single-file JSON text.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the input is malformed, newer-schema,
    /// inconsistent, exceeds default limits, or fails domain validation.
    pub fn from_json_str(input: &str) -> Result<Self, BundleError> {
        Self::from_json_str_with_limits(input, &BundleLimits::default())
    }

    /// Decodes a bundle from JSON text with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any validation or limit failure.
    pub fn from_json_str_with_limits(
        input: &str,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_json_bytes(input.as_bytes(), limits)
    }

    /// Decodes a bundle from single-file JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any validation or limit failure.
    pub fn from_json_bytes(input: &[u8]) -> Result<Self, BundleError> {
        Self::from_json_bytes_with_limits(input, &BundleLimits::default())
    }

    /// Decodes a bundle from single-file JSON bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any validation or limit failure.
    pub fn from_json_bytes_with_limits(
        input: &[u8],
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_json_bytes(input, limits)
    }

    /// Reads a JSON bundle from a caller-provided reader with default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on I/O, limit, or validation failure.
    pub fn read_json<R: Read>(reader: R) -> Result<Self, BundleError> {
        Self::read_json_with_limits(reader, &BundleLimits::default())
    }

    /// Reads a JSON bundle from a caller-provided reader with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on I/O, limit, or validation failure.
    pub fn read_json_with_limits<R: Read>(
        reader: R,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        limits.validate()?;
        let bytes = read_limited(reader, limits.max_bundle_bytes)?;
        Self::from_json_bytes_with_limits(&bytes, limits)
    }

    /// Encodes the bundle as the in-memory NDJSON directory layout
    /// (`manifest.json`, `nodes.ndjson`, `edges.ndjson`,
    /// `package_entries.ndjson`, and `blobs/<sha256>`).
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization fails or default limits are
    /// exceeded.
    pub fn to_directory_map(&self) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
        codec::encode_directory_map(self, &BundleLimits::default())
    }

    /// Encodes the NDJSON directory layout with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization fails or limits are exceeded.
    pub fn to_directory_map_with_limits(
        &self,
        limits: &BundleLimits,
    ) -> Result<BTreeMap<String, Vec<u8>>, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::encode_directory_map(self, limits)
    }

    /// Decodes a bundle from an in-memory NDJSON directory map.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on unsafe/missing/unexpected entries, invalid
    /// tables, integrity failure, or any validation error.
    pub fn from_directory_map(entries: &BTreeMap<String, Vec<u8>>) -> Result<Self, BundleError> {
        Self::from_directory_map_with_limits(entries, &BundleLimits::default())
    }

    /// Decodes a bundle from an in-memory NDJSON directory map with explicit
    /// limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on entry, integrity, limit, or domain failure.
    pub fn from_directory_map_with_limits(
        entries: &BTreeMap<String, Vec<u8>>,
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_directory_map(entries, limits)
    }

    /// Encodes the bundle as a deterministic ZIP container.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization/zip writing fails or default
    /// limits are exceeded.
    pub fn to_zip_bytes(&self) -> Result<Vec<u8>, BundleError> {
        codec::encode_zip_bytes(self, &BundleLimits::default())
    }

    /// Encodes the bundle as a deterministic ZIP container with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if serialization/zip writing fails or limits
    /// are exceeded.
    pub fn to_zip_bytes_with_limits(&self, limits: &BundleLimits) -> Result<Vec<u8>, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        codec::encode_zip_bytes(self, limits)
    }

    /// Writes a deterministic ZIP container to a caller-provided writer.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if zip encoding or writing fails.
    pub fn write_zip_bytes<W: Write + ?Sized>(&self, writer: &mut W) -> Result<(), BundleError> {
        let bytes = self.to_zip_bytes()?;
        writer.write_all(&bytes).map_err(|source| BundleError::Io {
            context: "write_zip_bytes",
            source,
        })
    }

    /// Decodes a bundle from deterministic ZIP container bytes.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on malformed/truncated/unsafe archives,
    /// unsupported features (such as encryption), limits, or domain validation.
    pub fn from_zip_bytes(input: &[u8]) -> Result<Self, BundleError> {
        Self::from_zip_bytes_with_limits(input, &BundleLimits::default())
    }

    /// Decodes a bundle from ZIP container bytes with explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] on any archive, integrity, limit, or domain
    /// failure.
    pub fn from_zip_bytes_with_limits(
        input: &[u8],
        limits: &BundleLimits,
    ) -> Result<Self, BundleError> {
        codec::decode_zip_bytes(input, limits)
    }

    /// Restores the bundle into core domain objects.
    ///
    /// For full bundles this returns the restored `Package`, `Workbook`,
    /// `WorkbookDocument`, validated graph node/edge records, and blobs. For
    /// graph-only projections it returns graph records with
    /// `read_only = true` and `package`/`workbook`/`document` set to `None`.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if the bundle is inconsistent or cannot be
    /// restored losslessly.
    pub fn restore(&self) -> Result<RestoredBundle, BundleError> {
        self.validate_structure()?;
        self.restore_unchecked(None)
    }

    /// Restores the bundle using explicit core document limits instead of the
    /// limits stored in the bundle.
    ///
    /// # Errors
    ///
    /// Returns a [`BundleError`] if limits are invalid or restoration fails.
    pub fn restore_with_limits(&self, limits: &Limits) -> Result<RestoredBundle, BundleError> {
        limits
            .validate()
            .map_err(|teburu_core::limits::LimitError::Zero { field }| {
                BundleError::InvalidLimit { field }
            })?;
        self.validate_structure()?;
        self.restore_unchecked(Some(limits))
    }

    pub(crate) fn finish_decode(self, limits: &BundleLimits) -> Result<Self, BundleError> {
        limits.validate()?;
        self.check_bundle_limits(limits)?;
        self.validate_structure()?;
        let _ = self.restore_unchecked(None)?;
        Ok(self)
    }

    pub(crate) fn check_bundle_limits(&self, limits: &BundleLimits) -> Result<(), BundleError> {
        let check = |limit: &'static str, actual: usize, maximum: usize| {
            if actual > maximum {
                Err(BundleError::LimitExceeded {
                    limit,
                    actual: actual as u64,
                    maximum: maximum as u64,
                })
            } else {
                Ok(())
            }
        };
        check("max_nodes", self.nodes.len(), limits.max_nodes)?;
        check("max_edges", self.edges.len(), limits.max_edges)?;
        check(
            "max_package_entries",
            self.package_entries.len(),
            limits.max_package_entries,
        )?;
        check("max_blobs", self.blobs.len(), limits.max_blobs)?;
        let mut total_blob_bytes: u64 = 0;
        for blob in &self.blobs {
            if blob.bytes.len() > limits.max_blob_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_blob_bytes",
                    actual: blob.bytes.len() as u64,
                    maximum: limits.max_blob_bytes as u64,
                });
            }
            total_blob_bytes = total_blob_bytes.saturating_add(blob.bytes.len() as u64);
            if total_blob_bytes > limits.max_total_blob_bytes as u64 {
                return Err(BundleError::LimitExceeded {
                    limit: "max_total_blob_bytes",
                    actual: total_blob_bytes,
                    maximum: limits.max_total_blob_bytes as u64,
                });
            }
        }
        if self.package_entries.len() > limits.core.max_archive_entries as usize {
            return Err(BundleError::LimitExceeded {
                limit: "max_archive_entries",
                actual: self.package_entries.len() as u64,
                maximum: u64::from(limits.core.max_archive_entries),
            });
        }
        let _ = &limits.max_total_blob_bytes;
        let mut total_part_bytes: u64 = 0;
        for entry in &self.package_entries {
            let Some(blob) = self.blob(&entry.blob) else {
                continue;
            };
            if blob.bytes.len() as u64 > limits.core.max_entry_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_entry_bytes",
                    actual: blob.bytes.len() as u64,
                    maximum: limits.core.max_entry_bytes,
                });
            }
            total_part_bytes = total_part_bytes.saturating_add(blob.bytes.len() as u64);
            if total_part_bytes > limits.core.max_uncompressed_bytes {
                return Err(BundleError::LimitExceeded {
                    limit: "max_uncompressed_bytes",
                    actual: total_part_bytes,
                    maximum: limits.core.max_uncompressed_bytes,
                });
            }
        }
        if let Some(archive_sha) = &self.manifest.original_archive_blob
            && let Some(blob) = self.blob(archive_sha)
            && blob.bytes.len() as u64 > limits.core.max_archive_bytes
        {
            return Err(BundleError::LimitExceeded {
                limit: "max_archive_bytes",
                actual: blob.bytes.len() as u64,
                maximum: limits.core.max_archive_bytes,
            });
        }
        if let Some(document) = &self.manifest.document {
            let mut cells: u64 = 0;
            for sheet in &document.workbook.sheets {
                cells = cells.saturating_add(sheet.cells.len() as u64);
                if cells > limits.core.max_cells {
                    return Err(BundleError::LimitExceeded {
                        limit: "max_cells",
                        actual: cells,
                        maximum: limits.core.max_cells,
                    });
                }
            }
        }
        Ok(())
    }

    pub(crate) fn validate_structure(&self) -> Result<(), BundleError> {
        if self.manifest.schema_version != SCHEMA_VERSION {
            return Err(BundleError::UnsupportedSchemaVersion {
                found: u64::from(self.manifest.schema_version),
                supported: SCHEMA_VERSION,
            });
        }
        if self.manifest.schema != SCHEMA_ID {
            return Err(BundleError::UnsupportedSchema {
                found: self.manifest.schema.clone(),
                expected: SCHEMA_ID,
            });
        }
        let workbook_id = WorkbookId::parse(&self.manifest.workbook_id).map_err(|error| {
            BundleError::InvalidId {
                kind: "workbook_id",
                value: self.manifest.workbook_id.clone(),
                reason: error.to_string(),
            }
        })?;
        validate_counts(
            "package_entries",
            self.manifest.counts.package_entries,
            self.package_entries.len(),
        )?;
        validate_counts("nodes", self.manifest.counts.nodes, self.nodes.len())?;
        validate_counts("edges", self.manifest.counts.edges, self.edges.len())?;
        validate_counts("blobs", self.manifest.counts.blobs, self.blobs.len())?;

        validate_blobs(&self.blobs, &self.manifest.blob_descriptors)?;
        let expected_hashes = compute_hashes(
            self.manifest.document.as_ref(),
            &self.package_entries,
            &self.nodes,
            &self.edges,
            &self.manifest.blob_descriptors,
        )?;
        compare_hash("nodes", &self.manifest.hashes.nodes, &expected_hashes.nodes)?;
        compare_hash("edges", &self.manifest.hashes.edges, &expected_hashes.edges)?;
        compare_hash(
            "package_entries",
            &self.manifest.hashes.package_entries,
            &expected_hashes.package_entries,
        )?;
        compare_hash("blobs", &self.manifest.hashes.blobs, &expected_hashes.blobs)?;
        match (&self.manifest.hashes.document, &expected_hashes.document) {
            (Some(actual), Some(expected)) => compare_hash("document", actual, expected)?,
            (None, None) => {}
            (None, Some(_)) => {
                return Err(BundleError::invalid_field(
                    "manifest.hashes",
                    "document",
                    "missing document section hash",
                ));
            }
            (Some(_), None) => {
                return Err(BundleError::invalid_field(
                    "manifest.hashes",
                    "document",
                    "document hash present for graph-only bundle",
                ));
            }
        }

        fidelity_from_dto(&self.manifest.fidelity)?;
        for diagnostic in &self.manifest.diagnostics {
            let _ = diagnostic_from_dto(diagnostic)?;
        }

        match self.manifest.kind {
            BundleKindDto::GraphOnly => {
                if self.manifest.document.is_some() {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "document",
                        "graph-only bundle must not contain document state",
                    ));
                }
                if !self.package_entries.is_empty() || !self.blobs.is_empty() {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "kind",
                        "graph-only bundle must not contain package entries or blobs",
                    ));
                }
                if !self.manifest.blob_descriptors.is_empty() {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "blob_descriptors",
                        "graph-only bundle must not contain blob descriptors",
                    ));
                }
                if self.manifest.original_archive_blob.is_some()
                    || self.manifest.source_sha256.is_some()
                {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "original_archive_blob",
                        "graph-only bundle must not reference source archive blobs",
                    ));
                }
                if let Some(value) = &self.manifest.source_format
                    && value.is_empty()
                {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "source_format",
                        "source_format cannot be empty",
                    ));
                }
                let (nodes, edges) = decode_graph_records(&self.nodes, &self.edges)?;
                validate_graph_errors(validate_graph_domain(&nodes, &edges))?;
                let workbook_nodes: Vec<&Node> = nodes
                    .iter()
                    .filter(|node| node.kind == NodeKind::Workbook)
                    .collect();
                if workbook_nodes.len() != 1 {
                    return Err(BundleError::InvalidGraphValue {
                        property: "workbook".to_owned(),
                        reason: format!(
                            "graph-only bundle must contain exactly one Workbook node (found {})",
                            workbook_nodes.len()
                        ),
                    });
                }
                if let Some(node) = workbook_nodes.first()
                    && node.property("workbook_id").and_then(GraphValue::as_str)
                        != Some(workbook_id.as_str())
                {
                    return Err(BundleError::InvalidGraphValue {
                        property: "workbook_id".to_owned(),
                        reason: "graph Workbook node workbook_id does not match manifest"
                            .to_owned(),
                    });
                }
            }
            BundleKindDto::Full => {
                let Some(document) = &self.manifest.document else {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "document",
                        "full bundle requires document state",
                    ));
                };
                if let Some(value) = &self.manifest.source_format
                    && value.is_empty()
                {
                    return Err(BundleError::invalid_field(
                        "manifest",
                        "source_format",
                        "source_format cannot be empty",
                    ));
                }
                match (&document.computation, self.manifest.persist_computed_values) {
                    (Some(computation), Some(persist)) => {
                        let overlay = computation_from_dto(computation)?;
                        if overlay.computed_values_persisted != persist {
                            return Err(BundleError::invalid_field(
                                "document.computation",
                                "computed_values_persisted",
                                "computed_values_persisted must match manifest.persist_computed_values",
                            ));
                        }
                        let check_workbook = workbook_from_dto(&document.workbook)?;
                        for (sheet_id, _) in overlay.cells.keys() {
                            if check_workbook.sheet(sheet_id).is_none() {
                                return Err(BundleError::InvalidDocument {
                                    reason: format!(
                                        "computation cell references unknown sheet {sheet_id}"
                                    ),
                                });
                            }
                        }
                        for edge in &overlay.dynamic_edges {
                            if check_workbook.sheet(&edge.dependent_sheet_id).is_none()
                                || check_workbook.sheet(&edge.target_sheet_id).is_none()
                            {
                                return Err(BundleError::InvalidDocument {
                                    reason: "computation dynamic edge references unknown sheet"
                                        .to_owned(),
                                });
                            }
                        }
                        for spill in &overlay.spills {
                            if check_workbook.sheet(&spill.sheet_id).is_none() {
                                return Err(BundleError::InvalidDocument {
                                    reason: "computation spill references unknown sheet".to_owned(),
                                });
                            }
                        }
                    }
                    (None, None) => {}
                    (Some(_), None) => {
                        return Err(BundleError::invalid_field(
                            "manifest",
                            "persist_computed_values",
                            "persist_computed_values is required when document.computation is present",
                        ));
                    }
                    (None, Some(_)) => {
                        return Err(BundleError::invalid_field(
                            "manifest",
                            "persist_computed_values",
                            "document.computation is required when persist_computed_values is present",
                        ));
                    }
                }
                match (
                    &self.manifest.original_archive_blob,
                    &self.manifest.source_sha256,
                ) {
                    (Some(archive), Some(source)) => {
                        validate_sha256_hex("manifest.original_archive_blob", archive)?;
                        validate_sha256_hex("manifest.source_sha256", source)?;
                        if archive != source {
                            return Err(BundleError::invalid_field(
                                "manifest",
                                "source_sha256",
                                "source_sha256 must equal the original archive blob digest",
                            ));
                        }
                    }
                    (None, None) => {}
                    _ => {
                        return Err(BundleError::invalid_field(
                            "manifest",
                            "source_sha256",
                            "original_archive_blob and source_sha256 must both be present or both null",
                        ));
                    }
                }
                let workbook = workbook_from_dto(&document.workbook)?;
                if workbook.id() != &workbook_id {
                    return Err(BundleError::InvalidDocument {
                        reason: format!(
                            "document workbook id {} does not match manifest workbook_id {}",
                            workbook.id(),
                            workbook_id
                        ),
                    });
                }
                let stored_limits = limits_from_dto(&document.limits)?;
                let _ = stored_limits;
                if document.baseline_revision > self.manifest.revision {
                    return Err(BundleError::InvalidDocument {
                        reason: "baseline_revision exceeds manifest revision".to_owned(),
                    });
                }
                let minimum_revision = document
                    .baseline_revision
                    .checked_add(document.changes.len() as u64)
                    .ok_or(BundleError::InvalidDocument {
                        reason: "revision arithmetic overflow".to_owned(),
                    })?;
                if self.manifest.revision < minimum_revision {
                    return Err(BundleError::InvalidDocument {
                        reason:
                            "manifest revision is smaller than baseline plus documented changes"
                                .to_owned(),
                    });
                }
                let mut previous_change: Option<(SheetId, teburu_core::address::CellAddr)> = None;
                for change in &document.changes {
                    let (sheet, addr, _baseline, _current) = change_from_dto(change)?;
                    if workbook.sheet(&sheet).is_none() {
                        return Err(BundleError::InvalidDocument {
                            reason: format!("change references unknown sheet {sheet}"),
                        });
                    }
                    let key = (sheet, addr);
                    if let Some(previous) = &previous_change
                        && previous >= &key
                    {
                        return Err(BundleError::InvalidDocument {
                            reason:
                                "document changes must be sorted and unique by (sheet_id, address)"
                                    .to_owned(),
                        });
                    }
                    previous_change = Some(key);
                }
                let mut previous_overlay: Option<(SheetId, teburu_core::address::CellAddr)> = None;
                for overlay in &document.overlays {
                    let (sheet, addr, _value, _kind) = overlay_from_dto(overlay)?;
                    if workbook.sheet(&sheet).is_none() {
                        return Err(BundleError::InvalidDocument {
                            reason: format!("overlay references unknown sheet {sheet}"),
                        });
                    }
                    let key = (sheet, addr);
                    if let Some(previous) = &previous_overlay
                        && previous >= &key
                    {
                        return Err(BundleError::InvalidDocument {
                            reason:
                                "document overlays must be sorted and unique by (sheet_id, address)"
                                    .to_owned(),
                        });
                    }
                    previous_overlay = Some(key);
                }

                let (nodes, edges) = decode_graph_records(&self.nodes, &self.edges)?;
                validate_graph_errors(validate_graph_domain(&nodes, &edges))?;
                if let Some(node) = nodes.iter().find(|node| node.kind == NodeKind::Workbook)
                    && node.property("workbook_id").and_then(GraphValue::as_str)
                        != Some(workbook_id.as_str())
                {
                    return Err(BundleError::InvalidGraphValue {
                        property: "workbook_id".to_owned(),
                        reason: "graph Workbook node workbook_id does not match manifest"
                            .to_owned(),
                    });
                }

                let mut referenced_blobs: BTreeSet<String> = BTreeSet::new();
                let mut seen_names: BTreeMap<String, ()> = BTreeMap::new();
                for (index, entry) in self.package_entries.iter().enumerate() {
                    if entry.order != index as u64 {
                        return Err(BundleError::PackageEntryOrderMismatch {
                            index,
                            declared: entry.order,
                        });
                    }
                    let name = PartName::new(&entry.name).map_err(|error| {
                        BundleError::InvalidPartName {
                            name: entry.name.clone(),
                            reason: error.to_string(),
                        }
                    })?;
                    if name.as_str() != entry.name {
                        return Err(BundleError::InvalidPartName {
                            name: entry.name.clone(),
                            reason: "part name must be stored in canonical package-relative form"
                                .to_owned(),
                        });
                    }
                    let folded = entry.name.to_ascii_lowercase();
                    if seen_names.insert(folded, ()).is_some() {
                        return Err(BundleError::DuplicatePackageEntry {
                            name: entry.name.clone(),
                        });
                    }
                    if let Some(role) = &entry.role {
                        let _ = part_role_from_wire(role)?;
                    }
                    let _ = zip_metadata_from_dto(
                        &entry.metadata,
                        &crate::base64::Base64Limits::DEFAULT,
                        &entry.name,
                    )?;
                    validate_sha256_hex("package_entry.blob", &entry.blob)?;
                    referenced_blobs.insert(entry.blob.clone());
                    if self.blob(&entry.blob).is_none() {
                        return Err(BundleError::MissingBlob {
                            sha256: entry.blob.clone(),
                            referenced_by: format!("package_entry {}", entry.name),
                        });
                    }
                }
                if let Some(archive) = &self.manifest.original_archive_blob {
                    referenced_blobs.insert(archive.clone());
                    if self.blob(archive).is_none() {
                        return Err(BundleError::MissingBlob {
                            sha256: archive.clone(),
                            referenced_by: "manifest.original_archive_blob".to_owned(),
                        });
                    }
                }
                for blob in &self.blobs {
                    if !referenced_blobs.contains(&blob.sha256) {
                        return Err(BundleError::UnreferencedBlob {
                            sha256: blob.sha256.clone(),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn restore_unchecked(
        &self,
        limit_override: Option<&Limits>,
    ) -> Result<RestoredBundle, BundleError> {
        let (nodes, edges) = decode_graph_records(&self.nodes, &self.edges)?;
        validate_graph_errors(validate_graph_domain(&nodes, &edges))?;
        let capabilities = capabilities_from_dto(&self.manifest.capabilities);
        let fidelity = fidelity_from_dto(&self.manifest.fidelity)?;
        let diagnostics = self
            .manifest
            .diagnostics
            .iter()
            .map(diagnostic_from_dto)
            .collect::<Result<Vec<_>, BundleError>>()?;
        if matches!(self.manifest.kind, BundleKindDto::GraphOnly) {
            return Ok(RestoredBundle {
                manifest: self.manifest.clone(),
                package: None,
                workbook: None,
                document: None,
                nodes,
                edges,
                blobs: self.blobs.clone(),
                read_only: true,
                capabilities,
                fidelity,
                diagnostics,
                computation: None,
            });
        }
        let Some(document_dto) = &self.manifest.document else {
            return Err(BundleError::invalid_field(
                "manifest",
                "document",
                "full bundle requires document state",
            ));
        };
        let workbook = workbook_from_dto(&document_dto.workbook)?;
        let manifest_workbook_id =
            WorkbookId::parse(&self.manifest.workbook_id).map_err(|error| {
                BundleError::InvalidId {
                    kind: "workbook_id",
                    value: self.manifest.workbook_id.clone(),
                    reason: error.to_string(),
                }
            })?;
        if workbook.id() != &manifest_workbook_id {
            return Err(BundleError::InvalidDocument {
                reason: "document workbook id does not match manifest workbook_id".to_owned(),
            });
        }
        let package = self.build_package()?;
        let effective_limits = match limit_override {
            Some(limits) => limits.clone(),
            None => limits_from_dto(&document_dto.limits)?,
        };

        let mut parsed_changes = Vec::with_capacity(document_dto.changes.len());
        for change in &document_dto.changes {
            parsed_changes.push(change_from_dto(change)?);
        }

        let mut baseline_workbook = workbook.clone();
        for (sheet, addr, baseline, _current) in &parsed_changes {
            let Some(sheet_ref) = baseline_workbook.sheet_mut(sheet) else {
                return Err(BundleError::InvalidDocument {
                    reason: format!("change references unknown sheet {sheet}"),
                });
            };
            match baseline {
                Some(cell) => {
                    let _ = sheet_ref.data_mut().insert(*addr, cell.clone());
                }
                None => {
                    let _ = sheet_ref.data_mut().remove(*addr);
                }
            }
        }

        let mut document = WorkbookDocument::new_with_revision(
            package,
            baseline_workbook,
            effective_limits,
            Revision::new(document_dto.baseline_revision),
        )?;
        for (sheet, addr, _baseline, current) in &parsed_changes {
            let edit = match current {
                None => DocumentEdit::clear(sheet.clone(), *addr),
                Some(cell) => match cell.content() {
                    CellContent::Value(CellValue::Empty) => {
                        return Err(BundleError::InvalidDocument {
                            reason: format!(
                                "cannot replay a documented edit to styled/blank cell {addr} on {sheet}"
                            ),
                        });
                    }
                    CellContent::Value(value) => {
                        DocumentEdit::set_value(sheet.clone(), *addr, value.clone())
                    }
                    CellContent::Formula(formula) => {
                        DocumentEdit::set_formula(sheet.clone(), *addr, formula.clone())
                    }
                },
            };
            document
                .apply_edit(edit)
                .map_err(|source| BundleError::InvalidDocument {
                    reason: format!("failed to replay documented edit: {source}"),
                })?;
        }
        if document.workbook() != &workbook {
            return Err(BundleError::InvalidDocument {
                reason: "replayed documented edits do not reproduce the canonical workbook"
                    .to_owned(),
            });
        }
        if document.changes().len() != parsed_changes.len() {
            return Err(BundleError::InvalidDocument {
                reason: "replayed change set size differs from documented changes".to_owned(),
            });
        }
        for (actual, (sheet, addr, baseline, current)) in
            document.changes().iter().zip(parsed_changes.iter())
        {
            if actual.sheet() != sheet
                || actual.addr() != *addr
                || actual.baseline() != baseline.as_ref()
                || actual.current() != current.as_ref()
            {
                return Err(BundleError::InvalidDocument {
                    reason: "replayed change set differs from documented changes".to_owned(),
                });
            }
        }
        if document.revision().get() != self.manifest.revision {
            document = document.with_revision(Revision::new(self.manifest.revision));
        }
        let mut previous_overlay: Option<(SheetId, teburu_core::address::CellAddr)> = None;
        for overlay_dto in &document_dto.overlays {
            let (sheet, addr, value, kind) = overlay_from_dto(overlay_dto)?;
            let key = (sheet.clone(), addr);
            if let Some(previous) = &previous_overlay
                && previous >= &key
            {
                return Err(BundleError::InvalidDocument {
                    reason: "document overlays must be sorted and unique by (sheet_id, address)"
                        .to_owned(),
                });
            }
            previous_overlay = Some(key);
            if document.workbook().sheet(&sheet).is_none() {
                return Err(BundleError::InvalidDocument {
                    reason: format!("overlay references unknown sheet {sheet}"),
                });
            }
            let changed = document
                .set_overlay(&sheet, addr, value, kind)
                .map_err(|source| BundleError::Document { source })?;
            if !changed {
                return Err(BundleError::InvalidDocument {
                    reason: "duplicate or no-op overlay could not be restored".to_owned(),
                });
            }
        }
        document.set_capabilities(capabilities.clone());
        document.set_fidelity(fidelity.clone());
        document = document.with_diagnostics(diagnostics.clone());
        let package_out = document.package().clone();
        let workbook_out = document.workbook().clone();
        let computation = document_dto
            .computation
            .as_ref()
            .map(computation_from_dto)
            .transpose()?;
        Ok(RestoredBundle {
            manifest: self.manifest.clone(),
            package: Some(package_out),
            workbook: Some(workbook_out),
            document: Some(document),
            nodes,
            edges,
            blobs: self.blobs.clone(),
            read_only: false,
            capabilities,
            fidelity,
            diagnostics,
            computation,
        })
    }

    fn build_package(&self) -> Result<Package, BundleError> {
        let mut parts = Vec::with_capacity(self.package_entries.len());
        for entry in &self.package_entries {
            let Some(blob) = self.blob(&entry.blob) else {
                return Err(BundleError::MissingBlob {
                    sha256: entry.blob.clone(),
                    referenced_by: format!("package_entry {}", entry.name),
                });
            };
            let part = package_part_from_dto(
                entry,
                blob.bytes.clone(),
                &crate::base64::Base64Limits::DEFAULT,
            )?;
            parts.push(part);
        }
        let archive = match &self.manifest.original_archive_blob {
            Some(sha) => {
                let Some(blob) = self.blob(sha) else {
                    return Err(BundleError::MissingBlob {
                        sha256: sha.clone(),
                        referenced_by: "manifest.original_archive_blob".to_owned(),
                    });
                };
                Some(blob.bytes.clone())
            }
            None => None,
        };
        Package::from_parts(parts, archive).map_err(|error| match error {
            PackageError::DuplicatePart { name }
            | PackageError::CaseConflict { existing: name, .. } => {
                BundleError::DuplicatePackageEntry {
                    name: name.as_str().to_owned(),
                }
            }
            PackageError::PartNotFound { name } => BundleError::InvalidField {
                context: "package",
                field: "entries",
                reason: format!("part {name} disappeared during restore"),
            },
        })
    }
}

/// Restored domain view of a decoded/imported bundle.
///
/// For full bundles `package`, `workbook`, and `document` are `Some`, and
/// `read_only` is `false`. For graph-only projections those three fields are
/// `None`, `read_only` is `true`, and accessors that require workbook state
/// return [`BundleError::GraphOnlyReadOnly`].
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredBundle {
    /// Manifest metadata of the imported bundle.
    pub manifest: BundleManifestDto,
    /// Restored core package (full bundles only).
    pub package: Option<Package>,
    /// Restored semantic workbook (full bundles only).
    pub workbook: Option<Workbook>,
    /// Restored workbook document (full bundles only).
    pub document: Option<WorkbookDocument>,
    /// Validated domain graph node records.
    pub nodes: Vec<Node>,
    /// Validated domain graph edge records.
    pub edges: Vec<Edge>,
    /// Bundle blobs in ascending digest order (empty for graph-only).
    pub blobs: Vec<BundleBlob>,
    /// Whether this restored state is read-only (always true for graph-only).
    pub read_only: bool,
    /// Restored capability flags.
    pub capabilities: WorkbookCapabilities,
    /// Restored fidelity report.
    pub fidelity: FidelityReport,
    /// Restored diagnostics in deterministic order.
    pub diagnostics: Vec<Diagnostic>,
    /// Optional persisted calculation/provenance state (`M7-02`); absent for
    /// legacy bundles, default exports, and graph-only projections.
    pub computation: Option<GraphComputationOverlay>,
}

/// Alias for [`RestoredBundle`].
pub type ImportedBundle = RestoredBundle;

impl RestoredBundle {
    /// Returns the restored catalog package or [`BundleError::GraphOnlyReadOnly`].
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn package(&self) -> Result<&Package, BundleError> {
        self.package.as_ref().ok_or(BundleError::GraphOnlyReadOnly)
    }

    /// Returns the restored semantic workbook or [`BundleError::GraphOnlyReadOnly`].
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn workbook(&self) -> Result<&Workbook, BundleError> {
        self.workbook.as_ref().ok_or(BundleError::GraphOnlyReadOnly)
    }

    /// Returns the restored document or [`BundleError::GraphOnlyReadOnly`].
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn document(&self) -> Result<&WorkbookDocument, BundleError> {
        self.document.as_ref().ok_or(BundleError::GraphOnlyReadOnly)
    }

    /// Consumes the restored bundle and returns the document, or fails for
    /// graph-only projections.
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn into_document(self) -> Result<WorkbookDocument, BundleError> {
        self.document.ok_or(BundleError::GraphOnlyReadOnly)
    }

    /// Consumes the restored bundle and returns the package, or fails for
    /// graph-only projections.
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn into_package(self) -> Result<Package, BundleError> {
        self.package.ok_or(BundleError::GraphOnlyReadOnly)
    }

    /// Consumes the restored bundle and returns the semantic workbook, or fails
    /// for graph-only projections.
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn into_workbook(self) -> Result<Workbook, BundleError> {
        self.workbook.ok_or(BundleError::GraphOnlyReadOnly)
    }

    /// Returns whether this restored bundle is read-only (true for graph-only).
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Consumes the restored bundle and returns `(package, workbook, document)`.
    ///
    /// # Errors
    ///
    /// Fails for graph-only projections.
    pub fn into_parts(self) -> Result<(Package, Workbook, WorkbookDocument), BundleError> {
        match (self.package, self.workbook, self.document) {
            (Some(package), Some(workbook), Some(document)) => Ok((package, workbook, document)),
            _ => Err(BundleError::GraphOnlyReadOnly),
        }
    }

    /// Rejects graph-only projections for operations that claim workbook
    /// emission is possible.
    ///
    /// # Errors
    ///
    /// Returns [`BundleError::GraphOnlyReadOnly`] for graph-only projections.
    pub fn require_emittable(&self) -> Result<(), BundleError> {
        if self.read_only || self.package.is_none() || self.document.is_none() {
            Err(BundleError::GraphOnlyReadOnly)
        } else {
            Ok(())
        }
    }

    /// Returns whether this restored bundle is a read-only graph-only
    /// projection.
    #[must_use]
    pub const fn is_graph_only(&self) -> bool {
        self.read_only
    }

    /// Returns the committed revision carried by the manifest.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        Revision::new(self.manifest.revision)
    }

    /// Returns the restored capability flags.
    #[must_use]
    pub const fn capabilities(&self) -> &WorkbookCapabilities {
        &self.capabilities
    }

    /// Returns the restored fidelity report.
    #[must_use]
    pub const fn fidelity(&self) -> &FidelityReport {
        &self.fidelity
    }

    /// Returns the restored diagnostics.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Returns restored graph node records.
    #[must_use]
    pub fn graph_nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Returns restored graph edge records.
    #[must_use]
    pub fn graph_edges(&self) -> &[Edge] {
        &self.edges
    }

    /// Returns both graph record slices.
    #[must_use]
    pub fn graph_records(&self) -> (&[Node], &[Edge]) {
        (&self.nodes, &self.edges)
    }

    /// Re-validates restored graph records against `teburu.graph.v1`.
    ///
    /// # Errors
    ///
    /// Returns [`BundleError::GraphInvariant`] on violation.
    pub fn validate_graph(&self) -> Result<(), BundleError> {
        validate_graph_errors(validate_graph_domain(&self.nodes, &self.edges))
    }

    /// Rebuilds a [`WorkbookGraph`] projection from the restored document.
    ///
    /// This is available only for full bundles; the exact imported node/edge
    /// records remain authoritative for round-trip fidelity.
    ///
    /// # Errors
    ///
    /// Returns [`BundleError::GraphOnlyReadOnly`] for graph-only projections.
    pub fn rebuild_graph(&self) -> Result<WorkbookGraph, BundleError> {
        let document = self.document()?;
        Ok(WorkbookGraph::from_document(document).graph)
    }

    /// Returns the persisted calculation/provenance state, if present.
    #[must_use]
    pub const fn computation_state(&self) -> Option<&GraphComputationOverlay> {
        self.computation.as_ref()
    }

    /// Looks up a blob by SHA-256 digest.
    #[must_use]
    pub fn blob(&self, sha256: &str) -> Option<&BundleBlob> {
        self.blobs.iter().find(|blob| blob.sha256 == sha256)
    }
}

fn validate_export_inputs(
    package: &Package,
    workbook: &Workbook,
    graph: &WorkbookGraph,
    limits: &Limits,
) -> Result<(), BundleError> {
    limits
        .validate()
        .map_err(
            |teburu_core::limits::LimitError::Zero { field }| BundleError::InvalidLimit { field },
        )?;
    workbook.validate()?;
    validate_graph_errors(graph.validate())?;
    let workbook_node_id = graph_manifest_identity(graph)?;
    if workbook_node_id.0 != *workbook.id() {
        return Err(BundleError::InvalidGraphValue {
            property: "workbook_id".to_owned(),
            reason: "graph Workbook node workbook_id does not match workbook".to_owned(),
        });
    }
    if let Some(archive) = package.original_archive()
        && archive.len() as u64 > limits.max_archive_bytes
    {
        return Err(BundleError::LimitExceeded {
            limit: "max_archive_bytes",
            actual: archive.len() as u64,
            maximum: limits.max_archive_bytes,
        });
    }
    if package.len() > limits.max_archive_entries as usize {
        return Err(BundleError::LimitExceeded {
            limit: "max_archive_entries",
            actual: package.len() as u64,
            maximum: u64::from(limits.max_archive_entries),
        });
    }
    let mut total = 0u64;
    for part in package.parts() {
        let size = part.payload().len() as u64;
        if size > limits.max_entry_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_entry_bytes",
                actual: size,
                maximum: limits.max_entry_bytes,
            });
        }
        total = total.saturating_add(size);
        if total > limits.max_uncompressed_bytes {
            return Err(BundleError::LimitExceeded {
                limit: "max_uncompressed_bytes",
                actual: total,
                maximum: limits.max_uncompressed_bytes,
            });
        }
    }
    let cells = workbook.cell_count();
    if cells > limits.max_cells {
        return Err(BundleError::LimitExceeded {
            limit: "max_cells",
            actual: cells,
            maximum: limits.max_cells,
        });
    }
    Ok(())
}

fn validate_graph_errors(
    result: Result<(), Vec<teburu_graph::GraphInvariantError>>,
) -> Result<(), BundleError> {
    result.map_err(|errors| BundleError::GraphInvariant { errors })
}

fn graph_manifest_identity(graph: &WorkbookGraph) -> Result<(WorkbookId, Revision), BundleError> {
    let node = graph
        .workbook_node()
        .ok_or_else(|| BundleError::InvalidGraphValue {
            property: "workbook".to_owned(),
            reason: "graph has no Workbook node".to_owned(),
        })?;
    let id_text = node
        .property("workbook_id")
        .and_then(GraphValue::as_str)
        .ok_or_else(|| BundleError::InvalidGraphValue {
            property: "workbook_id".to_owned(),
            reason: "Workbook node is missing string workbook_id".to_owned(),
        })?;
    let workbook_id = WorkbookId::parse(id_text).map_err(|error| BundleError::InvalidId {
        kind: "workbook_id",
        value: id_text.to_owned(),
        reason: error.to_string(),
    })?;
    let revision_text = node
        .property("revision")
        .and_then(GraphValue::as_str)
        .ok_or_else(|| BundleError::InvalidGraphValue {
            property: "revision".to_owned(),
            reason: "Workbook node is missing string revision".to_owned(),
        })?;
    let revision =
        Revision::from_str(revision_text).map_err(|error| BundleError::InvalidField {
            context: "graph",
            field: "revision",
            reason: error.to_string(),
        })?;
    Ok((workbook_id, revision))
}

fn graph_manifest_revision(graph: &WorkbookGraph) -> Result<Revision, BundleError> {
    let (workbook_id, revision) = graph_manifest_identity(graph)?;
    let _ = workbook_id;
    Ok(revision)
}

fn encode_package(package: &Package) -> Result<EncodedPackage, BundleError> {
    let mut blobs: BTreeMap<String, BundleBlob> = BTreeMap::new();
    let mut original_archive_blob = None;
    if let Some(archive) = package.original_archive() {
        let blob = BundleBlob::from_bytes(archive.to_vec(), "application/zip");
        original_archive_blob = Some(blob.sha256.clone());
        blobs.entry(blob.sha256.clone()).or_insert(blob);
    }
    for part in package.parts() {
        let media_type = part
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_owned();
        let blob = BundleBlob::from_bytes(part.payload().to_vec(), media_type);
        blobs.entry(blob.sha256.clone()).or_insert(blob);
    }
    let mut entries = Vec::with_capacity(package.parts().len());
    for (index, part) in package.parts().iter().enumerate() {
        let blob = sha256_hex(part.payload());
        entries.push(PackageEntryDto {
            order: index as u64,
            name: part.name().as_str().to_owned(),
            role: part.role().map(part_role_to_wire),
            content_type: part.content_type().map(str::to_owned),
            blob,
            dirty: part.is_dirty(),
            metadata: zip_metadata_to_dto(part.metadata()),
        });
    }
    Ok((
        entries,
        blobs.into_values().collect(),
        original_archive_blob,
    ))
}

fn encode_graph(
    graph: &WorkbookGraph,
) -> Result<(Vec<NodeRecordDto>, Vec<EdgeRecordDto>), BundleError> {
    validate_graph_errors(graph.validate())?;
    let nodes = graph
        .nodes()
        .iter()
        .map(node_to_dto)
        .collect::<Result<Vec<_>, BundleError>>()?;
    let edges = graph
        .edges()
        .iter()
        .map(edge_to_dto)
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok((nodes, edges))
}

fn decode_graph_records(
    nodes: &[NodeRecordDto],
    edges: &[EdgeRecordDto],
) -> Result<(Vec<Node>, Vec<Edge>), BundleError> {
    let mut seen_nodes = BTreeSet::new();
    let mut decoded_nodes = Vec::with_capacity(nodes.len());
    for node in nodes {
        if !seen_nodes.insert(node.id.clone()) {
            return Err(BundleError::DuplicateNodeId {
                id: node.id.clone(),
            });
        }
        decoded_nodes.push(node_from_dto(node)?);
    }
    let mut seen_edges = BTreeSet::new();
    let mut decoded_edges = Vec::with_capacity(edges.len());
    for edge in edges {
        if !seen_edges.insert(edge.id.clone()) {
            return Err(BundleError::DuplicateEdgeId {
                id: edge.id.clone(),
            });
        }
        decoded_edges.push(edge_from_dto(edge)?);
    }
    Ok((decoded_nodes, decoded_edges))
}

fn encode_blob_descriptors(blobs: &[BundleBlob]) -> Vec<BlobDescriptorDto> {
    blobs
        .iter()
        .map(|blob| BlobDescriptorDto {
            sha256: blob.sha256.clone(),
            size: blob.size,
            media_type: blob.media_type.clone(),
        })
        .collect()
}

fn compute_hashes(
    document: Option<&DocumentStateDto>,
    package_entries: &[PackageEntryDto],
    nodes: &[NodeRecordDto],
    edges: &[EdgeRecordDto],
    blob_descriptors: &[BlobDescriptorDto],
) -> Result<BundleHashesDto, BundleError> {
    let document_hash = match document {
        Some(document) => Some(codec::json_section_hash(document)?),
        None => None,
    };
    Ok(BundleHashesDto {
        nodes: codec::ndjson_section_hash(nodes)?,
        edges: codec::ndjson_section_hash(edges)?,
        package_entries: codec::ndjson_section_hash(package_entries)?,
        document: document_hash,
        blobs: codec::ndjson_section_hash(blob_descriptors)?,
    })
}

fn validate_counts(section: &'static str, declared: u64, actual: usize) -> Result<(), BundleError> {
    if declared != actual as u64 {
        return Err(BundleError::CountMismatch {
            section,
            declared,
            actual: actual as u64,
        });
    }
    Ok(())
}

pub(crate) fn validate_sha256_hex(context: &'static str, value: &str) -> Result<(), BundleError> {
    let valid = value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if valid {
        Ok(())
    } else {
        Err(BundleError::InvalidHash {
            context,
            value: value.to_owned(),
        })
    }
}

fn validate_blobs(
    blobs: &[BundleBlob],
    descriptors: &[BlobDescriptorDto],
) -> Result<(), BundleError> {
    let mut previous_sha: Option<&str> = None;
    let mut computed_total: u64 = 0;
    for (index, blob) in blobs.iter().enumerate() {
        validate_sha256_hex("blob.sha256", &blob.sha256)?;
        if let Some(previous) = previous_sha {
            if previous == blob.sha256.as_str() {
                return Err(BundleError::DuplicateBlob {
                    sha256: blob.sha256.clone(),
                });
            }
            if previous > blob.sha256.as_str() {
                return Err(BundleError::BlobMetadataMismatch {
                    sha256: blob.sha256.clone(),
                    reason: "blobs must be sorted strictly ascending by sha256".to_owned(),
                });
            }
        }
        previous_sha = Some(&blob.sha256);
        if blob.bytes.len() as u64 != blob.size {
            return Err(BundleError::BlobSizeMismatch {
                sha256: blob.sha256.clone(),
                expected: blob.size,
                actual: blob.bytes.len() as u64,
            });
        }
        let actual = sha256_hex(&blob.bytes);
        if actual != blob.sha256 {
            return Err(BundleError::BlobHashMismatch {
                expected: blob.sha256.clone(),
                actual,
            });
        }
        computed_total = computed_total.saturating_add(blob.size);
        let Some(descriptor) = descriptors.get(index) else {
            return Err(BundleError::BlobMetadataMismatch {
                sha256: blob.sha256.clone(),
                reason: "missing blob descriptor in manifest".to_owned(),
            });
        };
        if descriptor.sha256 != blob.sha256
            || descriptor.size != blob.size
            || descriptor.media_type != blob.media_type
        {
            return Err(BundleError::BlobMetadataMismatch {
                sha256: blob.sha256.clone(),
                reason: "manifest blob descriptor disagrees with blob record".to_owned(),
            });
        }
    }
    if descriptors.len() != blobs.len() {
        return Err(BundleError::CountMismatch {
            section: "blob_descriptors",
            declared: descriptors.len() as u64,
            actual: blobs.len() as u64,
        });
    }
    let mut previous_descriptor: Option<&str> = None;
    for descriptor in descriptors {
        validate_sha256_hex("manifest.blob_descriptors.sha256", &descriptor.sha256)?;
        if let Some(previous) = previous_descriptor {
            if previous == descriptor.sha256.as_str() {
                return Err(BundleError::DuplicateBlob {
                    sha256: descriptor.sha256.clone(),
                });
            }
            if previous > descriptor.sha256.as_str() {
                return Err(BundleError::BlobMetadataMismatch {
                    sha256: descriptor.sha256.clone(),
                    reason: "blob descriptors must be sorted strictly ascending by sha256"
                        .to_owned(),
                });
            }
        }
        previous_descriptor = Some(&descriptor.sha256);
    }
    let _ = computed_total;
    Ok(())
}

fn compare_hash(section: &'static str, actual: &str, expected: &str) -> Result<(), BundleError> {
    if actual == expected {
        Ok(())
    } else {
        Err(BundleError::HashMismatch {
            section,
            expected: expected.to_owned(),
            actual: actual.to_owned(),
        })
    }
}

fn read_limited<R: Read>(mut reader: R, limit: usize) -> Result<Vec<u8>, BundleError> {
    let mut output = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = reader.read(&mut buffer).map_err(|source| BundleError::Io {
            context: "read bundle",
            source,
        })?;
        if read == 0 {
            break;
        }
        if output.len().saturating_add(read) > limit {
            return Err(BundleError::LimitExceeded {
                limit: "max_bundle_bytes",
                actual: output.len().saturating_add(read) as u64,
                maximum: limit as u64,
            });
        }
        output.extend_from_slice(&buffer[..read]);
    }
    Ok(output)
}

impl fmt::Display for BundleBlob {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "blob {} ({} bytes, {})",
            self.sha256, self.size, self.media_type
        )
    }
}
