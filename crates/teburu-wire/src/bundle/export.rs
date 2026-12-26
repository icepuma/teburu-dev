//! Construct full bundles from workbook documents and package parts.

use super::{
    BundleCountsDto, BundleError, BundleKindDto, BundleLimits, BundleManifestDto, DocumentStateDto,
    FidelityReportDto, FullBundleContext, FullBundleExtras, GraphComputationOverlay, Package,
    Revision, SCHEMA_ID, SCHEMA_VERSION, Workbook, WorkbookBundle, WorkbookCapabilities,
    WorkbookDocument, WorkbookGraph, capabilities_to_dto, change_to_dto, computation_to_dto,
    compute_hashes, diagnostic_to_dto, encode_blob_descriptors, encode_graph_unchecked,
    encode_package, fidelity_to_dto, graph_manifest_revision, limits_to_dto, overlay_to_dto,
    validate_export_inputs, workbook_to_dto,
};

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
        if !document.changed_name_indices().is_empty() {
            return Err(BundleError::InvalidField {
                context: "document.change",
                field: "defined_names",
                reason: "Emit and reload the workbook before bundling name edits".to_owned(),
            });
        }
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
        let baseline_revision = document.baseline_revision().get();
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
        if !document.changed_name_indices().is_empty() {
            return Err(BundleError::InvalidField {
                context: "document.change",
                field: "defined_names",
                reason: "Emit and reload the workbook before bundling name edits".to_owned(),
            });
        }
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
        let baseline_revision = document.baseline_revision().get();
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
        for (sheet_id, _) in overlay_ref.cells.keys() {
            if document.workbook().sheet(sheet_id).is_none() {
                return Err(BundleError::InvalidDocument {
                    reason: format!("computation cell references unknown sheet {sheet_id}"),
                });
            }
        }
        for edge in &overlay_ref.dynamic_edges {
            if document
                .workbook()
                .sheet(&edge.dependent_sheet_id)
                .is_none()
                || document.workbook().sheet(&edge.target_sheet_id).is_none()
            {
                return Err(BundleError::InvalidDocument {
                    reason: "computation dynamic edge references unknown sheet".to_owned(),
                });
            }
        }
        for spill in &overlay_ref.spills {
            if document.workbook().sheet(&spill.sheet_id).is_none() {
                return Err(BundleError::InvalidDocument {
                    reason: "computation spill references unknown sheet".to_owned(),
                });
            }
        }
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
        let (mut nodes, edges) = encode_graph_unchecked(graph)?;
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
            workbook_id: workbook.id().to_string().to_owned(),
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
        Ok(bundle)
    }
}
