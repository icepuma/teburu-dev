//! Facade convenience wrappers for importing workbooks from OOXML bytes,
//! inspecting capabilities/fidelity, building graphs, evaluating formulas,
//! emitting, and constructing runtimes.
//!
//! All behavior is implemented by the underlying `teburu-ooxml`,
//! `teburu-graph`, `teburu-calc`, `teburu-runtime`, `teburu-vba`, and
//! `teburu-wire` crates; this module only composes them.

use teburu_calc::{MockEnvironment, WorkbookEvaluation, WorkbookEvaluator};
use teburu_core::diagnostic::Diagnostic;
use teburu_core::document::{FidelityReport, WorkbookDocument};
use teburu_core::limits::Limits;
use teburu_core::package::Package;
use teburu_core::workbook::Workbook;
use teburu_graph::{GraphBuildResult, PackedGraph, WorkbookGraph};
use teburu_ooxml::{
    EmitOptions, EmittedWorkbook, EmittedWorkbookView, OoxmlCapabilities, OoxmlInfo, OoxmlPackage,
    emit_document, emit_document_borrowed, read_document_owned,
};
use teburu_runtime::{BindingManifest, RuntimeOptions, WorkbookRuntime};
use teburu_vba::VbaProject;
use teburu_wire::bundle::{GraphBundleMetadata, WorkbookBundle};
use teburu_wire::runtime::{RuntimeWireLimits, decode_manifest_json, encode_manifest_json};

use crate::error::FacadeError;

/// A workbook imported from OOXML bytes (or a validated package) together with
/// its OOXML capability/info snapshot and lossless [`WorkbookDocument`].
///
/// Construct with [`ImportedWorkbook::from_bytes`] or
/// [`import_workbook_bytes`]. The document owns the untouched package (for F0
/// pass-through), sparse semantic model, and revision.
#[derive(Debug, Clone)]
pub struct ImportedWorkbook {
    document: WorkbookDocument,
    info: OoxmlInfo,
}

impl ImportedWorkbook {
    /// Imports a `.xlsx`/`.xlsm`/`.xltx`/`.xltm` archive from bytes using
    /// default [`Limits`].
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] for malformed/unsupported archives,
    /// format detection failures, or semantic import errors.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, FacadeError> {
        Self::from_bytes_with_limits(bytes, &Limits::default())
    }

    /// Imports a workbook archive from bytes using explicit [`Limits`].
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] for malformed/unsupported archives,
    /// format detection failures, limit exhaustion, or semantic import errors.
    pub fn from_bytes_with_limits(bytes: &[u8], limits: &Limits) -> Result<Self, FacadeError> {
        Self::from_owned_bytes_with_limits(bytes.to_vec(), limits)
    }

    /// Imports an archive with default limits and retains the input buffer
    /// for lossless emission without copying it.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::from_bytes`].
    pub fn from_owned_bytes(bytes: Vec<u8>) -> Result<Self, FacadeError> {
        Self::from_owned_bytes_with_limits(bytes, &Limits::default())
    }

    /// Imports an archive with explicit limits and retains the input buffer.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::from_bytes_with_limits`].
    pub fn from_owned_bytes_with_limits(
        bytes: Vec<u8>,
        limits: &Limits,
    ) -> Result<Self, FacadeError> {
        let (info, document) = read_document_owned(bytes, limits)?;
        Ok(Self { document, info })
    }

    /// Imports a workbook from an already validated [`OoxmlPackage`].
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] if semantic workbook import fails.
    pub fn from_package(package: OoxmlPackage, limits: &Limits) -> Result<Self, FacadeError> {
        let info = package.info().clone();
        let document = package.into_document(limits)?;
        Ok(Self { document, info })
    }

    /// Returns the owned lossless document snapshot.
    #[must_use]
    pub const fn document(&self) -> &WorkbookDocument {
        &self.document
    }

    /// Consumes the wrapper and returns the lossless document.
    #[must_use]
    pub fn into_document(self) -> WorkbookDocument {
        self.document
    }

    /// Returns the semantic workbook model.
    #[must_use]
    pub const fn workbook(&self) -> &Workbook {
        self.document.workbook()
    }

    /// Returns the underlying OPC package (raw parts + original archive).
    #[must_use]
    pub const fn package(&self) -> &Package {
        self.document.package()
    }

    /// Returns the OOXML package info snapshot.
    #[must_use]
    pub const fn info(&self) -> &OoxmlInfo {
        &self.info
    }

    /// Returns OOXML capability/opaque-part flags.
    #[must_use]
    pub const fn capabilities(&self) -> &OoxmlCapabilities {
        self.info.capabilities()
    }

    /// Returns the document fidelity report (opaque features/edit blockers/notes).
    #[must_use]
    pub const fn fidelity(&self) -> &FidelityReport {
        self.document.fidelity()
    }

    /// Returns import diagnostics attached to the document.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        self.document.diagnostics()
    }

    /// Returns whether the document is eligible for F0 byte-identical emission.
    #[must_use]
    pub fn is_f0_eligible(&self) -> bool {
        self.document.is_f0_eligible()
    }

    /// Projects the deterministic property graph plus build diagnostics.
    #[must_use]
    pub fn build_graph(&self) -> GraphBuildResult {
        WorkbookGraph::from_document(&self.document)
    }

    /// Builds all typed property records and adjacency indexes. The graph
    /// borrows this workbook until dropped. Use `build_graph` for owned slices.
    #[must_use]
    pub fn packed_graph(&self) -> PackedGraph<'_> {
        PackedGraph::from_document(&self.document)
    }

    /// Returns the projected property graph (discarding build diagnostics).
    #[must_use]
    pub fn graph(&self) -> WorkbookGraph {
        self.build_graph().graph
    }

    /// Evaluates all formulas using the default built-in registry and mock
    /// deterministic environment, without mutating the document.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Evaluation`] if an engine limit is exhausted.
    pub fn evaluate(&self) -> Result<WorkbookEvaluation, FacadeError> {
        evaluate_document(&self.document)
    }

    /// Emits this workbook with default options and limits: F0 exact original
    /// bytes when unmodified, or F1 lossless patching for committed edits.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Ooxml`] for blocked/unsupported edits or
    /// emission failures.
    pub fn emit(&self) -> Result<EmittedWorkbook, FacadeError> {
        Ok(emit_document(
            &self.document,
            EmitOptions::default(),
            self.document.limits(),
        )?)
    }

    /// Emits the workbook and its report without copying the original archive
    /// for pass-through. Call [`EmittedWorkbookView::into_owned`] to detach it.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::emit`].
    pub fn emit_borrowed(&self) -> Result<EmittedWorkbookView<'_>, FacadeError> {
        Ok(emit_document_borrowed(
            &self.document,
            EmitOptions::default(),
            self.document.limits(),
        )?)
    }

    /// Exports the full lossless bundle (document + graph + package blobs +
    /// original archive).
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Bundle`] / [`FacadeError::Ooxml`] if graph or
    /// bundle validation fails.
    pub fn to_bundle(&self) -> Result<WorkbookBundle, FacadeError> {
        let graph = self.graph();
        Ok(WorkbookBundle::from_document(&self.document, &graph)?)
    }

    /// Exports a graph-only projection (read-only for workbook emission).
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Bundle`] if graph validation fails.
    pub fn to_graph_only_bundle(&self) -> Result<WorkbookBundle, FacadeError> {
        let graph = self.graph();
        Ok(WorkbookBundle::from_graph_with_metadata(
            &graph,
            &GraphBundleMetadata {
                source_format: Some(self.info.kind().as_str().to_owned()),
                revision: Some(self.document.revision()),
            },
        )?)
    }

    /// Creates a runtime session from a clone of this document and manifest.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Runtime`] for invalid manifests, target
    /// resolution failures, or exhausted limits.
    pub fn runtime(
        &self,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<WorkbookRuntime, FacadeError> {
        let document = self.document.clone();
        Ok(WorkbookRuntime::new(document, manifest, options)?)
    }

    /// Consumes this imported workbook and creates a runtime session.
    ///
    /// # Errors
    ///
    /// See [`Self::runtime`].
    pub fn into_runtime(
        self,
        manifest: BindingManifest,
        options: RuntimeOptions,
    ) -> Result<WorkbookRuntime, FacadeError> {
        Ok(WorkbookRuntime::new(self.document, manifest, options)?)
    }

    /// Returns raw read-only `vbaProject.bin` bytes, if the package contains a
    /// VBA project part.
    #[must_use]
    pub fn vba_project_bytes(&self) -> Option<&[u8]> {
        self.document.package().vba_project_bytes()
    }

    /// Parses the workbook's `vbaProject.bin` read-only, returning `None` when
    /// no VBA project is present.
    ///
    /// Macros are never executed or modified by this operation.
    ///
    /// # Errors
    ///
    /// Returns [`FacadeError::Vba`] when the project part is present but
    /// malformed.
    pub fn vba_project(&self) -> Result<Option<VbaProject>, FacadeError> {
        match self.vba_project_bytes() {
            Some(bytes) => Ok(Some(VbaProject::parse(bytes)?)),
            None => Ok(None),
        }
    }
}

/// Imports workbook bytes with default limits (facade convenience alias).
///
/// # Errors
///
/// See [`ImportedWorkbook::from_bytes`].
pub fn import_workbook_bytes(bytes: &[u8]) -> Result<ImportedWorkbook, FacadeError> {
    ImportedWorkbook::from_bytes(bytes)
}

/// Imports workbook bytes with explicit limits.
///
/// # Errors
///
/// See [`ImportedWorkbook::from_bytes_with_limits`].
pub fn import_workbook_bytes_with_limits(
    bytes: &[u8],
    limits: &Limits,
) -> Result<ImportedWorkbook, FacadeError> {
    ImportedWorkbook::from_bytes_with_limits(bytes, limits)
}

/// Builds a runtime directly from workbook bytes using default import limits.
///
/// # Errors
///
/// Returns [`FacadeError::Ooxml`] for invalid archives or
/// [`FacadeError::Runtime`] for invalid manifests or limits.
pub fn runtime_from_bytes(
    bytes: &[u8],
    manifest: BindingManifest,
    options: RuntimeOptions,
) -> Result<WorkbookRuntime, FacadeError> {
    let limits = options.limits.clone();
    let imported = ImportedWorkbook::from_bytes_with_limits(bytes, &limits)?;
    imported.into_runtime(manifest, options)
}

/// Builds a runtime from an owned [`WorkbookDocument`].
///
/// # Errors
///
/// Returns [`FacadeError::Runtime`] for invalid manifests or limits.
pub fn runtime_from_document(
    document: WorkbookDocument,
    manifest: BindingManifest,
    options: RuntimeOptions,
) -> Result<WorkbookRuntime, FacadeError> {
    Ok(WorkbookRuntime::new(document, manifest, options)?)
}

/// Builds a runtime from a restored full bundle. Graph-only bundles and
/// missing blobs are rejected fail-closed.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] for graph-only/missing-blob input or
/// [`FacadeError::Runtime`] for manifest/limit failures.
pub fn runtime_from_bundle(
    restored: &teburu_wire::bundle::RestoredBundle,
    manifest: BindingManifest,
    options: RuntimeOptions,
) -> Result<WorkbookRuntime, FacadeError> {
    crate::bundle::verify_restored_bundle_blobs(restored)?;
    restored.require_emittable()?;
    let document = restored.document()?.clone();
    let mut runtime = WorkbookRuntime::new(document, manifest, options)?;
    if let Some(overlay) = restored.computation_state() {
        runtime.restore_computation_state(overlay)?;
    }
    Ok(runtime)
}

/// Builds a runtime from a canonical single-file bundle JSON string.
///
/// # Errors
///
/// Returns [`FacadeError::Bundle`] for malformed/missing-blob/graph-only
/// bundle input or [`FacadeError::Runtime`] for manifest/limit failures.
pub fn runtime_from_bundle_json(
    bundle_json: &str,
    manifest: BindingManifest,
    options: RuntimeOptions,
) -> Result<WorkbookRuntime, FacadeError> {
    let restored = WorkbookBundle::restore_from_bytes(
        bundle_json.as_bytes(),
        teburu_wire::bundle::BundleFormat::Json,
        &teburu_wire::bundle::BundleLimits::default(),
    )?;
    runtime_from_bundle(&restored, manifest, options)
}

/// Parses a versioned binding manifest JSON document
/// (`teburu.runtime.manifest.v1`).
///
/// # Errors
///
/// Returns [`FacadeError::RuntimeWire`] for malformed JSON, unknown fields,
/// unsupported schema/version, reserved/duplicate names, or invalid defaults.
pub fn manifest_from_json(input: &str) -> Result<BindingManifest, FacadeError> {
    Ok(decode_manifest_json(input)?)
}

/// Parses a versioned binding manifest from JSON bytes.
///
/// # Errors
///
/// See [`manifest_from_json`].
pub fn manifest_from_json_bytes(input: &[u8]) -> Result<BindingManifest, FacadeError> {
    Ok(teburu_wire::runtime::decode_manifest_json_bytes(input)?)
}

/// Encodes a binding manifest as canonical versioned JSON.
///
/// # Errors
///
/// Returns [`FacadeError::RuntimeWire`] for invalid manifests or encoding
/// failures.
pub fn manifest_to_json(manifest: &BindingManifest) -> Result<String, FacadeError> {
    Ok(encode_manifest_json(manifest)?)
}

/// Encodes a binding manifest as canonical versioned JSON bytes.
///
/// # Errors
///
/// See [`manifest_to_json`].
pub fn manifest_to_json_bytes(manifest: &BindingManifest) -> Result<Vec<u8>, FacadeError> {
    Ok(teburu_wire::runtime::encode_manifest_json_bytes(manifest)?)
}

/// Decodes a binding manifest JSON document with explicit wire limits.
///
/// # Errors
///
/// See [`manifest_from_json`].
pub fn manifest_from_json_with_limits(
    input: &str,
    limits: &RuntimeWireLimits,
) -> Result<BindingManifest, FacadeError> {
    Ok(teburu_wire::runtime::decode_manifest_json_with_limits(
        input, limits,
    )?)
}

/// Evaluates all formulas in `document` without mutating it, using the default
/// built-in function registry and deterministic mock environment.
///
/// # Errors
///
/// Returns [`FacadeError::Evaluation`] when an evaluation limit/fuel budget is
/// exhausted.
pub fn evaluate_document(document: &WorkbookDocument) -> Result<WorkbookEvaluation, FacadeError> {
    let registry = teburu_functions::builtin_registry();
    let mut environment = MockEnvironment::default();
    let mut evaluator = WorkbookEvaluator::new(
        document.workbook(),
        &registry,
        &mut environment,
        document.limits(),
    );
    Ok(evaluator.evaluate_all()?)
}
