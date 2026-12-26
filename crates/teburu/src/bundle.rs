//! Facade convenience APIs for lossless `WorkbookBundle` export/import and
//! feed-forward workbook emission.
//!
//! The wire crate owns the codec; the OOXML crate owns emission; this module
//! composes them into one-call flows:
//!
//! - [`export_bundle_json`] / [`export_bundle_json_bytes`] — canonical
//!   single-file JSON with Base64-embedded content-addressed blobs.
//! - [`export_bundle_ndjson`] — `BTreeMap<String, Vec<u8>>` table + blob layout
//!   (`manifest.json`, `nodes.ndjson`, `edges.ndjson`,
//!   `package_entries.ndjson`, `blobs/<sha256>`).
//! - [`export_bundle_zip_bytes`] — deterministic ZIP container wrapping the
//!   NDJSON table layout.
//! - [`import_bundle_json`], [`import_bundle_json_bytes`],
//!   [`import_bundle_ndjson`], [`import_bundle_zip_bytes`],
//!   [`import_bundle_bytes`] — fail-closed decode + restore.
//! - [`export_graph_only_json`] — read-only graph projection (no package blobs).
//! - [`emit_bundle`] — verify required blobs and emit the restored workbook via
//!   `teburu-ooxml` with F0 exact bytes for unmodified workbooks; graph-only
//!   bundles and missing/corrupt blobs fail closed.
//!
//! There is no database, storage adapter, or persistence client; hosts store
//! the returned bytes/maps wherever they choose (ADR-0011).
//!
//! # Example
//!
//! ```
//! use teburu::bundle::{emit_bundle, export_bundle_json, import_bundle_json};
//! use teburu::teburu_ooxml::fixtures::WorkbookFixtureBuilder;
//! use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
//! use teburu::workbook::ImportedWorkbook;
//!
//! let bytes = WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional)
//!     .build()
//!     .expect("fixture workbook");
//! let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
//! let json = export_bundle_json(imported.document()).expect("bundle json");
//! let restored = import_bundle_json(&json).expect("restore");
//! let emitted = emit_bundle(&restored).expect("emit");
//! assert_eq!(emitted.bytes, bytes);
//! ```

mod fast_export;

use std::collections::BTreeMap;

use teburu_core::document::WorkbookDocument;
use teburu_core::sha256::sha256_hex;
use teburu_core::workbook::Workbook;
use teburu_graph::WorkbookGraph;
use teburu_graph::overlay::GraphComputationOverlay;
use teburu_ooxml::{EmitOptions, EmittedWorkbook, emit_document};
use teburu_wire::bundle::{BundleBlob, BundleLimits, GraphBundleMetadata, encode_bundle};
pub use teburu_wire::bundle::{BundleError, BundleFormat, RestoredBundle, WorkbookBundle};

use crate::error::FacadeError;

/// Builds a full lossless bundle from `document`, projecting its graph
/// internally.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] when the graph/workbook/package violates
/// bundle invariants or limits.
pub fn bundle_from_document(document: &WorkbookDocument) -> Result<WorkbookBundle, FacadeError> {
    let graph = WorkbookGraph::from_document(document);
    Ok(WorkbookBundle::from_document(document, &graph.graph)?)
}

/// Builds a full lossless bundle enriched with a calc-aware computation
/// overlay and persisted calculation/provenance state (`M7-01`/`M7-02`).
///
/// When `persist_computed_values` is `false`, computed values are omitted from
/// both the enriched graph properties and the persisted computation section
/// while provenance, dirty flags, revision/epoch, spill relationships, and
/// dependency markers are retained.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] when inputs/overlay are invalid or limits
/// are exceeded.
pub fn bundle_from_document_with_computation(
    document: &WorkbookDocument,
    computation: &GraphComputationOverlay,
    persist_computed_values: bool,
) -> Result<WorkbookBundle, FacadeError> {
    let mut normalized = computation.clone();
    normalized.normalize();
    let effective = if persist_computed_values {
        normalized
    } else {
        normalized.without_computed_values()
    };
    let base_graph = WorkbookGraph::from_document(document).graph;
    let graph = base_graph.apply_computation_overlay(document.workbook(), &effective);
    Ok(WorkbookBundle::from_document_with_computation(
        document,
        &graph,
        &effective,
        persist_computed_values,
    )?)
}

/// Exports a document plus computation state as canonical single-file bundle
/// JSON.
///
/// # Errors
///
/// See [`bundle_from_document_with_computation`].
pub fn export_bundle_json_with_computation(
    document: &WorkbookDocument,
    computation: &GraphComputationOverlay,
    persist_computed_values: bool,
) -> Result<String, FacadeError> {
    Ok(
        bundle_from_document_with_computation(document, computation, persist_computed_values)?
            .to_canonical_json_string()?,
    )
}

/// Exports a document plus computation state as NDJSON tables + blobs.
///
/// # Errors
///
/// See [`bundle_from_document_with_computation`].
pub fn export_bundle_ndjson_with_computation(
    document: &WorkbookDocument,
    computation: &GraphComputationOverlay,
    persist_computed_values: bool,
) -> Result<BTreeMap<String, Vec<u8>>, FacadeError> {
    Ok(
        bundle_from_document_with_computation(document, computation, persist_computed_values)?
            .to_directory_map()?,
    )
}

/// Exports a document plus computation state as deterministic ZIP bytes.
///
/// # Errors
///
/// See [`bundle_from_document_with_computation`].
pub fn export_bundle_zip_bytes_with_computation(
    document: &WorkbookDocument,
    computation: &GraphComputationOverlay,
    persist_computed_values: bool,
) -> Result<Vec<u8>, FacadeError> {
    Ok(
        bundle_from_document_with_computation(document, computation, persist_computed_values)?
            .to_zip_bytes()?,
    )
}

/// Builds a read-only graph-only projection bundle from `graph`.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] when the graph is invalid.
pub fn bundle_from_graph(graph: &WorkbookGraph) -> Result<WorkbookBundle, FacadeError> {
    Ok(WorkbookBundle::from_graph(graph)?)
}

/// Builds a graph-only projection from `document`'s graph, carrying optional
/// source format metadata.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] when the graph is invalid.
pub fn graph_only_bundle_from_document(
    document: &WorkbookDocument,
    source_format: Option<&str>,
) -> Result<WorkbookBundle, FacadeError> {
    let graph = WorkbookGraph::from_document(document);
    Ok(WorkbookBundle::from_graph_with_metadata(
        &graph.graph,
        &GraphBundleMetadata {
            source_format: source_format.map(ToOwned::to_owned),
            revision: Some(document.revision()),
        },
    )?)
}

/// Exports a document as canonical single-file bundle JSON.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on bundle validation/encoding failure.
pub fn export_bundle_json(document: &WorkbookDocument) -> Result<String, FacadeError> {
    if fast_export::can_fast_export(document) {
        let bytes = fast_export::export_json_bytes_fast(document)?;
        return String::from_utf8(bytes).map_err(|error| {
            FacadeError::Bundle(BundleError::Json {
                context: "encode bundle json",
                source: teburu_wire::json::JsonError::Serialization(format!(
                    "non-utf8 canonical JSON: {error}"
                )),
            })
        });
    }
    Ok(bundle_from_document(document)?.to_canonical_json_string()?)
}

/// Exports a document as canonical single-file bundle JSON bytes.
///
/// # Errors
///
/// See [`export_bundle_json`].
pub fn export_bundle_json_bytes(document: &WorkbookDocument) -> Result<Vec<u8>, FacadeError> {
    if fast_export::can_fast_export(document) {
        return Ok(fast_export::export_json_bytes_fast(document)?);
    }
    Ok(bundle_from_document(document)?.to_json_bytes()?)
}

/// Exports a document as the NDJSON tables + raw blob files directory map.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on bundle validation/encoding failure.
pub fn export_bundle_ndjson(
    document: &WorkbookDocument,
) -> Result<BTreeMap<String, Vec<u8>>, FacadeError> {
    if fast_export::can_fast_export(document) {
        return Ok(fast_export::export_ndjson_fast(document)?);
    }
    Ok(bundle_from_document(document)?.to_directory_map()?)
}

/// Exports a document as a deterministic ZIP container wrapping the NDJSON
/// table layout and raw blobs.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on bundle validation/encoding failure.
pub fn export_bundle_zip_bytes(document: &WorkbookDocument) -> Result<Vec<u8>, FacadeError> {
    Ok(bundle_from_document(document)?.to_zip_bytes()?)
}

/// Exports a document in the requested single-file bundle format (`Json` or
/// `ZipContainer`).
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on bundle validation/encoding failure.
pub fn export_bundle_bytes(
    document: &WorkbookDocument,
    format: BundleFormat,
) -> Result<Vec<u8>, FacadeError> {
    if format == BundleFormat::Json && fast_export::can_fast_export(document) {
        return Ok(fast_export::export_json_bytes_fast(document)?);
    }
    let bundle = bundle_from_document(document)?;
    Ok(encode_bundle(&bundle, format)?)
}

/// Exports a graph-only projection bundle as canonical JSON.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] when the graph is invalid or encoding fails.
pub fn export_graph_only_json(graph: &WorkbookGraph) -> Result<String, FacadeError> {
    Ok(bundle_from_graph(graph)?.to_canonical_json_string()?)
}

/// Exports a graph-only projection bundle as canonical JSON bytes.
///
/// # Errors
///
/// See [`export_graph_only_json`].
pub fn export_graph_only_json_bytes(graph: &WorkbookGraph) -> Result<Vec<u8>, FacadeError> {
    Ok(bundle_from_graph(graph)?.to_json_bytes()?)
}

/// Exports a graph-only projection bundle as NDJSON table files.
///
/// # Errors
///
/// See [`export_graph_only_json`].
pub fn export_graph_only_ndjson(
    graph: &WorkbookGraph,
) -> Result<BTreeMap<String, Vec<u8>>, FacadeError> {
    Ok(bundle_from_graph(graph)?.to_directory_map()?)
}

/// Exports a graph-only projection bundle as a deterministic ZIP container.
///
/// # Errors
///
/// See [`export_graph_only_json`].
pub fn export_graph_only_zip_bytes(graph: &WorkbookGraph) -> Result<Vec<u8>, FacadeError> {
    Ok(bundle_from_graph(graph)?.to_zip_bytes()?)
}

/// Decodes and restores a canonical single-file JSON bundle.
///
/// Fail-closed: malformed JSON, unknown fields, newer schema versions, missing
/// or corrupt blobs, count/hash mismatches, and graph/document invalidities
/// return [`FacadeError::Bundle`].
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on any decode/validation/restore failure.
pub fn import_bundle_json(input: &str) -> Result<RestoredBundle, FacadeError> {
    Ok(WorkbookBundle::restore_from_bytes(
        input.as_bytes(),
        BundleFormat::Json,
        &BundleLimits::default(),
    )?)
}

/// Decodes and restores a canonical single-file JSON bundle from bytes.
///
/// # Errors
///
/// See [`import_bundle_json`].
pub fn import_bundle_json_bytes(input: &[u8]) -> Result<RestoredBundle, FacadeError> {
    Ok(WorkbookBundle::restore_from_bytes(
        input,
        BundleFormat::Json,
        &BundleLimits::default(),
    )?)
}

/// Decodes and restores an NDJSON directory map bundle.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on unsafe/missing/duplicate entries,
/// malformed NDJSON/JSON, missing/corrupt blobs, or restore failure.
pub fn import_bundle_ndjson(
    entries: &BTreeMap<String, Vec<u8>>,
) -> Result<RestoredBundle, FacadeError> {
    Ok(WorkbookBundle::restore_from_directory_map(
        entries,
        &BundleLimits::default(),
    )?)
}

/// Decodes and restores a deterministic ZIP container bundle.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] on malformed/unsafe ZIP, missing/corrupt
/// blobs, schema/hash/graph errors, or restore failure.
pub fn import_bundle_zip_bytes(input: &[u8]) -> Result<RestoredBundle, FacadeError> {
    Ok(WorkbookBundle::restore_from_bytes(
        input,
        BundleFormat::ZipContainer,
        &BundleLimits::default(),
    )?)
}

/// Decodes and restores a bundle in the requested single-file format.
///
/// # Errors
///
/// See [`import_bundle_json`] / [`import_bundle_zip_bytes`].
pub fn import_bundle_bytes(
    input: &[u8],
    format: BundleFormat,
) -> Result<RestoredBundle, FacadeError> {
    Ok(WorkbookBundle::restore_from_bytes(
        input,
        format,
        &BundleLimits::default(),
    )?)
}

/// Verifies that every blob referenced by a restored full bundle is present
/// and content-address-valid, including the original archive blob needed for
/// F0 pass-through.
///
/// This is an explicit fail-closed pre-emission check: if a restored bundle
/// value was constructed or mutated to remove/alter a required blob, emission
/// is refused with the corresponding [`BundleError`].
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] with
/// [`BundleError::MissingBlob`], [`BundleError::BlobHashMismatch`],
/// [`BundleError::BlobSizeMismatch`], or
/// [`BundleError::BlobMetadataMismatch`].
pub fn verify_restored_bundle_blobs(restored: &RestoredBundle) -> Result<(), FacadeError> {
    let blobs_sorted = restored
        .blobs
        .windows(2)
        .all(|pair| pair[0].sha256 < pair[1].sha256);
    let descriptors_sorted = restored
        .manifest
        .blob_descriptors
        .windows(2)
        .all(|pair| pair[0].sha256 < pair[1].sha256);
    let lookup = |sha256: &str, referenced_by: &str| -> Result<&BundleBlob, BundleError> {
        let found = if blobs_sorted {
            restored
                .blobs
                .binary_search_by(|blob| blob.sha256.as_str().cmp(sha256))
                .ok()
                .map(|index| &restored.blobs[index])
        } else {
            restored.blobs.iter().find(|blob| blob.sha256 == sha256)
        };
        found.ok_or_else(|| BundleError::MissingBlob {
            sha256: sha256.to_owned(),
            referenced_by: referenced_by.to_owned(),
        })
    };

    for (index, descriptor) in restored.manifest.blob_descriptors.iter().enumerate() {
        let referenced_by = format!("manifest.blob_descriptors[{index}]");
        let blob = lookup(&descriptor.sha256, &referenced_by)?;
        if blob.size != descriptor.size {
            return Err(FacadeError::Bundle(BundleError::BlobSizeMismatch {
                sha256: descriptor.sha256.clone(),
                expected: descriptor.size,
                actual: blob.size,
            }));
        }
        if blob.media_type != descriptor.media_type {
            return Err(FacadeError::Bundle(BundleError::BlobMetadataMismatch {
                sha256: descriptor.sha256.clone(),
                reason: format!(
                    "media_type descriptor {:?} != blob {:?}",
                    descriptor.media_type, blob.media_type
                ),
            }));
        }
    }

    let package = restored.package()?;
    for part in package.parts() {
        let digest = sha256_hex(part.payload());
        let referenced_by = format!("package part {}", part.name());
        let _ = lookup(&digest, &referenced_by)?;
    }
    if let Some(archive_sha) = &restored.manifest.original_archive_blob {
        let referenced_by = "manifest.original_archive_blob";
        let _ = lookup(archive_sha, referenced_by)?;
        match package.original_archive() {
            Some(archive) => {
                let actual = sha256_hex(archive);
                if actual != *archive_sha {
                    return Err(FacadeError::Bundle(BundleError::BlobHashMismatch {
                        expected: archive_sha.clone(),
                        actual,
                    }));
                }
            }
            None => {
                return Err(FacadeError::Bundle(BundleError::MissingBlob {
                    sha256: archive_sha.clone(),
                    referenced_by: "restored package original_archive".to_owned(),
                }));
            }
        }
    }

    for (index, blob) in restored.blobs.iter().enumerate() {
        if blob.bytes.len() as u64 != blob.size {
            return Err(FacadeError::Bundle(BundleError::BlobSizeMismatch {
                sha256: blob.sha256.clone(),
                expected: blob.size,
                actual: blob.bytes.len() as u64,
            }));
        }
        let actual = sha256_hex(&blob.bytes);
        if actual != blob.sha256 {
            return Err(FacadeError::Bundle(BundleError::BlobHashMismatch {
                expected: blob.sha256.clone(),
                actual,
            }));
        }
        let listed = if descriptors_sorted {
            restored
                .manifest
                .blob_descriptors
                .binary_search_by(|descriptor| descriptor.sha256.as_str().cmp(&blob.sha256))
                .is_ok()
        } else {
            restored
                .manifest
                .blob_descriptors
                .iter()
                .any(|descriptor| descriptor.sha256 == blob.sha256)
        };
        if !listed {
            return Err(FacadeError::Bundle(BundleError::BlobMetadataMismatch {
                sha256: blob.sha256.clone(),
                reason: format!("blob at index {index} is not listed in manifest.blob_descriptors"),
            }));
        }
    }
    Ok(())
}

/// Emits a restored full bundle back to workbook bytes with default emission
/// options.
///
/// F0: an unmodified restored document returns the exact original archive
/// bytes. Graph-only bundles are refused with
/// [`BundleError::GraphOnlyReadOnly`],
/// and missing/corrupt blobs fail closed before emission.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] for graph-only or missing/corrupt blob
/// bundles, [`FacadeError::Ooxml`] for emission failures.
pub fn emit_bundle(restored: &RestoredBundle) -> Result<EmittedWorkbook, FacadeError> {
    emit_bundle_with_options(restored, EmitOptions::default())
}

/// Emits a restored full bundle using explicit emission options.
///
/// # Errors
///
/// See [`emit_bundle`].
pub fn emit_bundle_with_options(
    restored: &RestoredBundle,
    options: EmitOptions,
) -> Result<EmittedWorkbook, FacadeError> {
    verify_restored_bundle_blobs(restored)?;
    restored.require_emittable()?;
    let document = restored.document()?;
    Ok(emit_document(document, options, document.limits())?)
}

/// Emits a document with default options and its stored limits.
///
/// # Errors
///
/// Returns [`FacadeError::Ooxml`] on blocked/unsupported edits or emission
/// failure.
pub fn emit_document_default(document: &WorkbookDocument) -> Result<EmittedWorkbook, FacadeError> {
    Ok(emit_document(
        document,
        EmitOptions::default(),
        document.limits(),
    )?)
}

/// Convenience helper returning the workbook model from a restored bundle or
/// failing closed for graph-only bundles.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] for graph-only bundles.
pub fn restored_workbook(restored: &RestoredBundle) -> Result<&Workbook, FacadeError> {
    Ok(restored.workbook()?)
}
