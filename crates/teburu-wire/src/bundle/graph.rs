use super::{
    BTreeMap, BTreeSet, BlobDescriptorDto, BundleBlob, BundleError, BundleHashesDto,
    DocumentStateDto, Edge, EdgeRecordDto, EncodedPackage, FromStr, GraphValue, Node,
    NodeRecordDto, Package, PackageEntryDto, Read, Revision, WorkbookGraph, WorkbookId, codec,
    edge_from_dto, edge_to_dto, node_from_dto, node_to_dto, part_role_to_wire, sha256_hex,
    zip_metadata_to_dto,
};

pub(super) fn validate_graph_errors(
    result: Result<(), Vec<teburu_graph::GraphInvariantError>>,
) -> Result<(), BundleError> {
    result.map_err(|errors| BundleError::GraphInvariant { errors })
}

pub(super) fn graph_manifest_identity(
    graph: &WorkbookGraph,
) -> Result<(WorkbookId, Revision), BundleError> {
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

pub(super) fn graph_manifest_revision(graph: &WorkbookGraph) -> Result<Revision, BundleError> {
    let (workbook_id, revision) = graph_manifest_identity(graph)?;
    let _ = workbook_id;
    Ok(revision)
}

pub(super) fn encode_package(package: &Package) -> Result<EncodedPackage, BundleError> {
    let mut blobs: BTreeMap<String, BundleBlob> = BTreeMap::new();
    let mut original_archive_blob = None;
    if let Some(archive) = package.original_archive() {
        let sha256 = sha256_hex(archive);
        blobs.entry(sha256.clone()).or_insert_with(|| BundleBlob {
            sha256: sha256.clone(),
            media_type: "application/zip".to_owned(),
            size: archive.len() as u64,
            bytes: archive.to_vec(),
        });
        original_archive_blob = Some(sha256);
    }
    let mut entries = Vec::with_capacity(package.parts().len());
    for (index, part) in package.parts().iter().enumerate() {
        let payload = part.payload();
        let sha256 = sha256_hex(payload);
        blobs.entry(sha256.clone()).or_insert_with(|| BundleBlob {
            sha256: sha256.clone(),
            media_type: part
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_owned(),
            size: payload.len() as u64,
            bytes: payload.to_vec(),
        });
        entries.push(PackageEntryDto {
            order: index as u64,
            name: part.name().as_str().to_owned(),
            role: part.role().map(part_role_to_wire),
            content_type: part.content_type().map(str::to_owned),
            blob: sha256,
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

pub(super) fn encode_graph(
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

pub(super) fn decode_graph_records(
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

pub(super) fn encode_blob_descriptors(blobs: &[BundleBlob]) -> Vec<BlobDescriptorDto> {
    blobs
        .iter()
        .map(|blob| BlobDescriptorDto {
            sha256: blob.sha256.clone(),
            size: blob.size,
            media_type: blob.media_type.clone(),
        })
        .collect()
}

pub(super) fn compute_hashes(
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

pub(super) fn validate_counts(
    section: &'static str,
    declared: u64,
    actual: usize,
) -> Result<(), BundleError> {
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

pub(super) fn validate_blobs(
    blobs: &[BundleBlob],
    descriptors: &[BlobDescriptorDto],
    verify_digests: bool,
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
        if verify_digests {
            let actual = sha256_hex(&blob.bytes);
            if actual != blob.sha256 {
                return Err(BundleError::BlobHashMismatch {
                    expected: blob.sha256.clone(),
                    actual,
                });
            }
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

pub(super) fn compare_hash(
    section: &'static str,
    actual: &str,
    expected: &str,
) -> Result<(), BundleError> {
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

pub(super) fn read_limited<R: Read>(mut reader: R, limit: usize) -> Result<Vec<u8>, BundleError> {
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
