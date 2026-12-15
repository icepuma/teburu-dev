//! Workbook-level OOXML package info and capability detection.

use teburu_core::{Package, PartName, PartRole};

use crate::detect::{NamespaceFlavor, OoxmlFormat, OoxmlWorkbookKind};
use crate::opc::{OoxmlMetadata, RelationshipTarget};

/// Feature and opaque-part report for an OOXML package.
///
/// These flags are detected from part names, content types, and relationships
/// only; no semantic workbook parsing is performed in this layer. Unmodeled
/// features are preserved byte-for-byte and listed in [`Self::opaque_parts`]
/// when no known role is recognized.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OoxmlCapabilities {
    /// Total number of package parts (excluding skipped ZIP directory entries).
    pub part_count: usize,
    /// Number of relationships streams (`*.rels`).
    pub relationship_part_count: usize,
    /// Number of worksheet parts detected.
    pub worksheet_count: usize,
    /// A `vbaProject.bin` part is present.
    pub has_vba_project: bool,
    /// At least one external-link part or relationship is present.
    pub has_external_links: bool,
    /// At least one table part/relationship is present.
    pub has_tables: bool,
    /// At least one chart part/relationship is present.
    pub has_charts: bool,
    /// At least one drawing part/relationship is present.
    pub has_drawings: bool,
    /// At least one pivot table part/relationship is present.
    pub has_pivot_tables: bool,
    /// At least one pivot cache part/relationship is present.
    pub has_pivot_caches: bool,
    /// At least one slicer or slicer cache part is present.
    pub has_slicers: bool,
    /// A workbook connections part/relationship is present.
    pub has_connections: bool,
    /// At least one query table part is present.
    pub has_query_tables: bool,
    /// At least one legacy comments part is present.
    pub has_comments: bool,
    /// At least one threaded-comments part is present.
    pub has_threaded_comments: bool,
    /// Package digital-signature parts are present.
    pub has_signatures: bool,
    /// An IRM/rights-management protection marker is present.
    pub has_irm_protection: bool,
    /// A `metadata.xml` / `sheetMetadata` part is present.
    pub has_metadata: bool,
    /// Custom XML parts are present.
    pub has_custom_xml: bool,
    /// ActiveX control parts are present.
    pub has_active_x: bool,
    /// Web extension or task pane parts are present.
    pub has_web_extensions: bool,
    /// Parts with no recognized semantic role, in package order.
    ///
    /// These parts are preserved verbatim and reported as opaque.
    pub opaque_parts: Vec<PartName>,
}

impl OoxmlCapabilities {
    /// Returns the number of opaque/unrecognized parts.
    #[must_use]
    pub fn opaque_part_count(&self) -> usize {
        self.opaque_parts.len()
    }

    /// Returns whether any opaque/unrecognized parts are present.
    #[must_use]
    pub fn has_opaque_parts(&self) -> bool {
        !self.opaque_parts.is_empty()
    }
}

/// Validated OOXML package information and capability flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OoxmlInfo {
    kind: OoxmlWorkbookKind,
    namespace_flavor: NamespaceFlavor,
    workbook_part: PartName,
    workbook_content_type: String,
    capabilities: OoxmlCapabilities,
}

impl OoxmlInfo {
    /// Creates package info from validated components.
    #[must_use]
    pub(crate) fn new(
        kind: OoxmlWorkbookKind,
        namespace_flavor: NamespaceFlavor,
        workbook_part: PartName,
        workbook_content_type: String,
        capabilities: OoxmlCapabilities,
    ) -> Self {
        Self {
            kind,
            namespace_flavor,
            workbook_part,
            workbook_content_type,
            capabilities,
        }
    }

    /// Returns the workbook flavor (`.xlsx`, `.xlsm`, `.xltx`, `.xltm`).
    #[must_use]
    pub const fn kind(&self) -> OoxmlWorkbookKind {
        self.kind
    }

    /// Returns the SpreadsheetML namespace flavor.
    #[must_use]
    pub const fn namespace_flavor(&self) -> NamespaceFlavor {
        self.namespace_flavor
    }

    /// Returns the canonical workbook main part name.
    #[must_use]
    pub const fn workbook_part(&self) -> &PartName {
        &self.workbook_part
    }

    /// Returns the workbook main part content type.
    #[must_use]
    pub fn workbook_content_type(&self) -> &str {
        &self.workbook_content_type
    }

    /// Returns the capability and opaque-part report.
    #[must_use]
    pub const fn capabilities(&self) -> &OoxmlCapabilities {
        &self.capabilities
    }

    /// Returns a compact format descriptor.
    #[must_use]
    pub const fn format(&self) -> OoxmlFormat {
        OoxmlFormat::new(self.kind, self.namespace_flavor)
    }

    /// Returns the conventional extension hint for this workbook flavor.
    #[must_use]
    pub const fn extension_hint(&self) -> &'static str {
        self.kind.extension_hint()
    }
}

pub(crate) fn detect_capabilities(
    package: &Package,
    metadata: &OoxmlMetadata,
) -> OoxmlCapabilities {
    let mut capabilities = OoxmlCapabilities {
        part_count: metadata.parts().len(),
        relationship_part_count: metadata
            .parts()
            .iter()
            .filter(|part| matches!(part.role(), Some(PartRole::Relationships)))
            .count(),
        has_vba_project: package.vba_project_part().is_some(),
        ..OoxmlCapabilities::default()
    };

    for part in metadata.parts() {
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let content_type = part.content_type().unwrap_or_default().to_ascii_lowercase();
        let role = part.role();

        match role {
            Some(PartRole::Worksheet) => capabilities.worksheet_count += 1,
            Some(PartRole::VbaProject) => capabilities.has_vba_project = true,
            Some(PartRole::CustomXml) => capabilities.has_custom_xml = true,
            Some(PartRole::Other(tag)) => match tag.as_str() {
                "external_link" => capabilities.has_external_links = true,
                "pivot_table" => capabilities.has_pivot_tables = true,
                "pivot_cache" => capabilities.has_pivot_caches = true,
                "slicer" => capabilities.has_slicers = true,
                "connections" => capabilities.has_connections = true,
                "query_table" => capabilities.has_query_tables = true,
                "comments" => capabilities.has_comments = true,
                "threaded_comments" => capabilities.has_threaded_comments = true,
                "digital_signature" => capabilities.has_signatures = true,
                "active_x" => capabilities.has_active_x = true,
                "web_extension" => capabilities.has_web_extensions = true,
                _ => {}
            },
            Some(PartRole::Table) => capabilities.has_tables = true,
            Some(PartRole::Drawing) => capabilities.has_drawings = true,
            Some(PartRole::Chart) => capabilities.has_charts = true,
            Some(
                PartRole::ContentTypes
                | PartRole::Relationships
                | PartRole::Workbook
                | PartRole::SharedStrings
                | PartRole::Styles
                | PartRole::Theme
                | PartRole::CalcChain
                | PartRole::Metadata,
            ) => {}
            None => capabilities.opaque_parts.push(part.name().clone()),
        }

        if lower_name.starts_with("xl/externallinks/") {
            capabilities.has_external_links = true;
        }
        if lower_name.starts_with("xl/tables/") {
            capabilities.has_tables = true;
        }
        if lower_name.starts_with("xl/charts/") {
            capabilities.has_charts = true;
        }
        if lower_name.starts_with("xl/drawings/") {
            capabilities.has_drawings = true;
        }
        if lower_name.starts_with("xl/pivottables/") || content_type.contains("pivottable+xml") {
            capabilities.has_pivot_tables = true;
        }
        if lower_name.starts_with("xl/pivotcache/") || content_type.contains("pivotcache") {
            capabilities.has_pivot_caches = true;
        }
        if lower_name.starts_with("xl/slicers/") || lower_name.starts_with("xl/slicercaches/") {
            capabilities.has_slicers = true;
        }
        if lower_name == "xl/connections.xml" || content_type.contains("connections+xml") {
            capabilities.has_connections = true;
        }
        if lower_name.starts_with("xl/querytables/") || content_type.contains("querytable+xml") {
            capabilities.has_query_tables = true;
        }
        if lower_name.starts_with("xl/threadedcomments/")
            || content_type.contains("threadedcomments")
        {
            capabilities.has_threaded_comments = true;
        }
        if (lower_name.starts_with("xl/comments") && lower_name.ends_with(".xml"))
            || content_type.contains("spreadsheetml.comments+xml")
        {
            capabilities.has_comments = true;
        }
        if lower_name.starts_with("_xmlsignatures/") || content_type.contains("digital-signature") {
            capabilities.has_signatures = true;
        }
        if lower_name.contains("/irm")
            || lower_name.starts_with("irm")
            || content_type.contains(".irm")
            || content_type.contains("irm-")
            || content_type.contains("rightsmanagement")
            || content_type.contains("rights-management")
        {
            capabilities.has_irm_protection = true;
        }
        if matches!(role, Some(PartRole::Metadata))
            || lower_name == "xl/metadata.xml"
            || lower_name == "xl/sheetmetadata.xml"
            || content_type.contains("sheetmetadata+xml")
        {
            capabilities.has_metadata = true;
        }
        if lower_name.starts_with("customxml/") {
            capabilities.has_custom_xml = true;
        }
        if lower_name.starts_with("xl/activex/") || content_type.contains("activex") {
            capabilities.has_active_x = true;
        }
        if lower_name.starts_with("xl/webextensions/")
            || lower_name.starts_with("xl/taskpanes/")
            || content_type.contains("webextension")
            || content_type.contains("taskpanes")
        {
            capabilities.has_web_extensions = true;
        }
    }

    for relationships in metadata.all_relationships() {
        for relationship in relationships.items() {
            let rel_type = relationship.rel_type();
            if rel_type.ends_with("/externalLink") {
                capabilities.has_external_links = true;
            }
            if rel_type.ends_with("/table") {
                capabilities.has_tables = true;
            }
            if rel_type.ends_with("/chart") {
                capabilities.has_charts = true;
            }
            if rel_type.ends_with("/drawing") {
                capabilities.has_drawings = true;
            }
            if rel_type.ends_with("/pivotTable") {
                capabilities.has_pivot_tables = true;
            }
            if rel_type.ends_with("/pivotCacheDefinition")
                || rel_type.ends_with("/pivotCacheRecords")
            {
                capabilities.has_pivot_caches = true;
            }
            if rel_type.ends_with("/slicer") || rel_type.ends_with("/slicerCache") {
                capabilities.has_slicers = true;
            }
            if rel_type.ends_with("/connections") {
                capabilities.has_connections = true;
            }
            if rel_type.ends_with("/queryTable") {
                capabilities.has_query_tables = true;
            }
            if rel_type.ends_with("/comments") {
                capabilities.has_comments = true;
            }
            if rel_type.ends_with("/threadedComment") {
                capabilities.has_threaded_comments = true;
            }
            if rel_type.ends_with("/customXml") {
                capabilities.has_custom_xml = true;
            }
            if rel_type.ends_with("/control") {
                capabilities.has_active_x = true;
            }
            if rel_type.ends_with("/webextension") || rel_type.ends_with("/taskpanes") {
                capabilities.has_web_extensions = true;
            }
            if rel_type.to_ascii_lowercase().contains("irm")
                || rel_type.to_ascii_lowercase().contains("rightsmanagement")
            {
                capabilities.has_irm_protection = true;
            }
            if rel_type.ends_with("/sheetMetadata") {
                capabilities.has_metadata = true;
            }
            if let RelationshipTarget::Internal(part) = relationship.target()
                && part
                    .as_str()
                    .to_ascii_lowercase()
                    .starts_with("_xmlsignatures/")
            {
                capabilities.has_signatures = true;
            }
        }
    }

    capabilities
}
