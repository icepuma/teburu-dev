//! Minimal OPC metadata: content types, relationships, part roles, and safe
//! relationship-target resolution.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_core::{Limits, PartName, PartRole};

use crate::detect::OoxmlWorkbookKind;
use crate::error::{OoxmlError, OoxmlResult};
use crate::xml::{attribute_value, root_element_and_namespace, scan_xml};

/// Canonical OPC content-types stream name.
pub const CONTENT_TYPES_STREAM: &str = "[Content_Types].xml";
/// Canonical root package relationships stream name.
pub const ROOT_RELATIONSHIPS_STREAM: &str = "_rels/.rels";

/// Content-types stream parsed from `[Content_Types].xml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContentTypes {
    defaults: BTreeMap<String, String>,
    overrides: BTreeMap<PartName, String>,
}

impl ContentTypes {
    /// Returns default content types keyed by lowercased extension (without a
    /// leading dot).
    #[must_use]
    pub fn defaults(&self) -> &BTreeMap<String, String> {
        &self.defaults
    }

    /// Returns content-type overrides keyed by canonical part name.
    #[must_use]
    pub fn overrides(&self) -> &BTreeMap<PartName, String> {
        &self.overrides
    }

    /// Looks up the effective content type for a part: overrides take
    /// precedence over extension defaults.
    #[must_use]
    pub fn content_type_for(&self, part: &PartName) -> Option<&str> {
        if let Some(value) = self.overrides.get(part) {
            return Some(value.as_str());
        }
        let file_name = part.as_str().rsplit('/').next().unwrap_or(part.as_str());
        let extension = file_name.rsplit_once('.').map(|(_, ext)| ext)?;
        let key = extension.to_ascii_lowercase();
        self.defaults.get(&key).map(String::as_str)
    }

    /// Looks up the effective content type for a part name string after
    /// validating it with [`PartName`].
    #[must_use]
    pub fn content_type_for_name(&self, name: &str) -> Option<&str> {
        PartName::new(name)
            .ok()
            .and_then(|part| self.content_type_for(&part))
    }
}

/// Source of an OPC relationships stream.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RelationshipSource {
    /// Package-level relationships (`_rels/.rels`).
    Package,
    /// Relationships owned by a package part (`.../_rels/<file>.rels`).
    Part(PartName),
}

impl RelationshipSource {
    /// Returns the owning part, or `None` for package-level relationships.
    #[must_use]
    pub const fn part(&self) -> Option<&PartName> {
        match self {
            Self::Package => None,
            Self::Part(part) => Some(part),
        }
    }

    /// Returns the canonical relationships stream name for this source, if the
    /// derived name is a valid part name.
    #[must_use]
    pub fn relationships_part_name(&self) -> Option<PartName> {
        match self {
            Self::Package => PartName::new(ROOT_RELATIONSHIPS_STREAM).ok(),
            Self::Part(part) => relationships_part_for_part(part),
        }
    }
}

/// Resolves a relationship target to either an internal part or an external
/// target.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RelationshipTarget {
    /// Internal package part (normalized, package-relative).
    Internal(PartName),
    /// External target string (`TargetMode="External"`), preserved verbatim.
    External(String),
}

impl RelationshipTarget {
    /// Returns whether the target is external.
    #[must_use]
    pub const fn is_external(&self) -> bool {
        matches!(self, Self::External(_))
    }

    /// Returns whether the target is internal.
    #[must_use]
    pub const fn is_internal(&self) -> bool {
        matches!(self, Self::Internal(_))
    }

    /// Returns the internal part name, if internal.
    #[must_use]
    pub const fn as_part(&self) -> Option<&PartName> {
        match self {
            Self::Internal(part) => Some(part),
            Self::External(_) => None,
        }
    }

    /// Returns the external target text, if external.
    #[must_use]
    pub fn as_external(&self) -> Option<&str> {
        match self {
            Self::External(target) => Some(target.as_str()),
            Self::Internal(_) => None,
        }
    }
}

/// One OPC relationship edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    id: String,
    rel_type: String,
    target: RelationshipTarget,
    raw_target: String,
}

impl Relationship {
    /// Returns the relationship id (`Id` attribute).
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the relationship type IRI (`Type` attribute).
    #[must_use]
    pub fn rel_type(&self) -> &str {
        &self.rel_type
    }

    /// Returns the raw target attribute as stored in XML.
    #[must_use]
    pub fn raw_target(&self) -> &str {
        &self.raw_target
    }

    /// Returns the resolved target.
    #[must_use]
    pub const fn target(&self) -> &RelationshipTarget {
        &self.target
    }

    /// Returns whether the relationship targets an external resource.
    #[must_use]
    pub const fn is_external(&self) -> bool {
        self.target.is_external()
    }

    /// Returns whether the relationship type ends with `suffix` (for example
    /// `/officeDocument`).
    #[must_use]
    pub fn type_ends_with(&self, suffix: &str) -> bool {
        self.rel_type.ends_with(suffix)
    }
}

/// Parsed relationships stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationships {
    source: RelationshipSource,
    part: PartName,
    items: Vec<Relationship>,
    // Item positions ordered by id.
    by_id: Vec<usize>,
}

impl Relationships {
    /// Returns the source owning this relationships stream.
    #[must_use]
    pub const fn source(&self) -> &RelationshipSource {
        &self.source
    }

    /// Returns the canonical relationships part name (for example
    /// `xl/_rels/workbook.xml.rels`).
    #[must_use]
    pub const fn part(&self) -> &PartName {
        &self.part
    }

    /// Returns relationships in document order.
    #[must_use]
    pub fn items(&self) -> &[Relationship] {
        &self.items
    }

    /// Returns the number of relationships.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns whether the stream has no relationships.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Looks up a relationship by `Id`.
    #[must_use]
    pub fn by_id(&self, id: &str) -> Option<&Relationship> {
        let position = self
            .by_id
            .binary_search_by(|&index| self.items[index].id.as_str().cmp(id))
            .ok()?;
        self.items.get(self.by_id[position])
    }

    /// Iterates relationships whose `Type` ends with `suffix`.
    pub fn by_type_suffix<'a>(&'a self, suffix: &'a str) -> impl Iterator<Item = &'a Relationship> {
        self.items
            .iter()
            .filter(move |relationship| relationship.rel_type.ends_with(suffix))
    }

    /// Iterates relationships whose `Type` equals `rel_type`.
    pub fn by_type<'a>(&'a self, rel_type: &'a str) -> impl Iterator<Item = &'a Relationship> {
        self.items
            .iter()
            .filter(move |relationship| relationship.rel_type == rel_type)
    }
}

/// Metadata for one package part in the OPC graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OoxmlPartInfo {
    name: PartName,
    content_type: Option<String>,
    role: Option<PartRole>,
}

impl OoxmlPartInfo {
    /// Creates a part descriptor.
    #[must_use]
    pub(crate) fn new(
        name: PartName,
        content_type: Option<String>,
        role: Option<PartRole>,
    ) -> Self {
        Self {
            name,
            content_type,
            role,
        }
    }

    /// Returns the canonical part name.
    #[must_use]
    pub const fn name(&self) -> &PartName {
        &self.name
    }

    /// Returns the resolved content type, if declared by `[Content_Types].xml`.
    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// Returns the detected semantic role, or `None` for opaque/unknown parts.
    #[must_use]
    pub const fn role(&self) -> Option<&PartRole> {
        self.role.as_ref()
    }
}

/// OPC metadata view: content types, relationships, and part descriptors.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OoxmlMetadata {
    content_types: ContentTypes,
    relationships: BTreeMap<RelationshipSource, Relationships>,
    parts: Vec<OoxmlPartInfo>,
    part_index: BTreeMap<PartName, usize>,
}

impl OoxmlMetadata {
    /// Creates metadata from parsed components.
    #[must_use]
    pub(crate) fn new(
        content_types: ContentTypes,
        relationships: BTreeMap<RelationshipSource, Relationships>,
        parts: Vec<OoxmlPartInfo>,
    ) -> Self {
        let mut part_index = BTreeMap::new();
        for (index, part) in parts.iter().enumerate() {
            part_index.insert(part.name.clone(), index);
        }
        Self {
            content_types,
            relationships,
            parts,
            part_index,
        }
    }

    /// Returns the parsed `[Content_Types].xml` view.
    #[must_use]
    pub const fn content_types(&self) -> &ContentTypes {
        &self.content_types
    }

    /// Returns part descriptors in package/ZIP entry order.
    #[must_use]
    pub fn parts(&self) -> &[OoxmlPartInfo] {
        &self.parts
    }

    /// Looks up a part descriptor by canonical part name.
    #[must_use]
    pub fn part(&self, name: &PartName) -> Option<&OoxmlPartInfo> {
        let index = self.part_index.get(name)?;
        self.parts.get(*index)
    }

    /// Looks up a part descriptor by name string.
    #[must_use]
    pub fn part_by_name(&self, name: &str) -> Option<&OoxmlPartInfo> {
        let part = PartName::new(name).ok()?;
        self.part(&part)
    }

    /// Returns the effective content type for a part.
    #[must_use]
    pub fn content_type_for_part(&self, part: &PartName) -> Option<&str> {
        self.content_types.content_type_for(part)
    }

    /// Returns the effective content type for a part name string.
    #[must_use]
    pub fn content_type_for_part_name(&self, name: &str) -> Option<&str> {
        self.content_types.content_type_for_name(name)
    }

    /// Returns all relationships streams keyed by source.
    #[must_use]
    pub const fn relationships(&self) -> &BTreeMap<RelationshipSource, Relationships> {
        &self.relationships
    }

    /// Returns the package-level `_rels/.rels` view, if present.
    #[must_use]
    pub fn package_relationships(&self) -> Option<&Relationships> {
        self.relationships.get(&RelationshipSource::Package)
    }

    /// Returns relationships for a part, if a relationships stream exists.
    #[must_use]
    pub fn relationships_for_part(&self, part: &PartName) -> Option<&Relationships> {
        self.relationships
            .get(&RelationshipSource::Part(part.clone()))
    }

    /// Returns relationships for a part name string after validating it.
    #[must_use]
    pub fn relationships_for_part_name(&self, name: &str) -> Option<&Relationships> {
        let part = PartName::new(name).ok()?;
        self.relationships_for_part(&part)
    }

    /// Returns all relationships streams in deterministic source order.
    pub fn all_relationships(&self) -> impl Iterator<Item = &Relationships> {
        self.relationships.values()
    }
}

/// Computes the canonical relationships stream name for a package part.
///
/// For example `xl/workbook.xml` maps to `xl/_rels/workbook.xml.rels` and a
/// root-level `foo.xml` maps to `_rels/foo.xml.rels`.
#[must_use]
pub fn relationships_part_for_part(part: &PartName) -> Option<PartName> {
    let name = part.as_str();
    let relationships_name = match name.rsplit_once('/') {
        Some((directory, file_name)) => format!("{directory}/_rels/{file_name}.rels"),
        None => format!("_rels/{name}.rels"),
    };
    PartName::new(relationships_name).ok()
}

/// Computes the relationship source owning a relationships stream part.
///
/// Returns `None` when the part name is not a canonical relationships stream
/// part name (`_rels/.rels` or `.../_rels/<file>.rels`).
#[must_use]
pub fn source_for_relationships_part(rels_part: &PartName) -> Option<RelationshipSource> {
    let name = rels_part.as_str();
    if name == ROOT_RELATIONSHIPS_STREAM {
        return Some(RelationshipSource::Package);
    }
    let (directory, file_name) = name.rsplit_once('/')?;
    let stem = file_name.strip_suffix(".rels")?;
    if stem.is_empty() {
        return None;
    }
    let owner = if directory == "_rels" {
        stem.to_owned()
    } else {
        let parent = directory.strip_suffix("/_rels")?;
        format!("{parent}/{stem}")
    };
    let owner_part = PartName::new(owner).ok()?;
    Some(RelationshipSource::Part(owner_part))
}

/// Resolves a raw relationship target safely inside the package.
///
/// Internal targets are resolved relative to the source part's directory (or
/// package root for package-level relationships), allowing `.` and `..`
/// segments but rejecting any target that escapes the package root or produces
/// an invalid part name. Absolute targets beginning with `/` resolve from the
/// package root.
pub(crate) fn resolve_internal_target(
    rels_part: &str,
    id: &str,
    source: &RelationshipSource,
    raw_target: &str,
) -> OoxmlResult<PartName> {
    if raw_target.is_empty() {
        return Err(OoxmlError::InvalidRelationshipTarget {
            part: rels_part.to_owned(),
            id: id.to_owned(),
            target: raw_target.to_owned(),
            detail: "empty target".to_owned(),
        });
    }
    if raw_target.starts_with("//") {
        return Err(OoxmlError::InvalidRelationshipTarget {
            part: rels_part.to_owned(),
            id: id.to_owned(),
            target: raw_target.to_owned(),
            detail: "target has multiple leading slashes".to_owned(),
        });
    }

    let absolute = raw_target.starts_with('/');
    let target_path = raw_target.strip_prefix('/').unwrap_or(raw_target);
    if target_path.is_empty() {
        return Err(OoxmlError::InvalidRelationshipTarget {
            part: rels_part.to_owned(),
            id: id.to_owned(),
            target: raw_target.to_owned(),
            detail: "target resolves to package root".to_owned(),
        });
    }

    let mut segments: Vec<&str> = if absolute {
        Vec::new()
    } else {
        match source {
            RelationshipSource::Package => Vec::new(),
            RelationshipSource::Part(part) => part
                .as_str()
                .rsplit_once('/')
                .map(|(directory, _)| directory.split('/').collect())
                .unwrap_or_default(),
        }
    };

    for segment in target_path.split('/') {
        match segment {
            "" => {
                return Err(OoxmlError::InvalidRelationshipTarget {
                    part: rels_part.to_owned(),
                    id: id.to_owned(),
                    target: raw_target.to_owned(),
                    detail: "target contains an empty path segment".to_owned(),
                });
            }
            "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(OoxmlError::InvalidRelationshipTarget {
                        part: rels_part.to_owned(),
                        id: id.to_owned(),
                        target: raw_target.to_owned(),
                        detail: "target escapes the package root".to_owned(),
                    });
                }
            }
            other => segments.push(other),
        }
    }

    if segments.is_empty() {
        return Err(OoxmlError::InvalidRelationshipTarget {
            part: rels_part.to_owned(),
            id: id.to_owned(),
            target: raw_target.to_owned(),
            detail: "target resolves to package root".to_owned(),
        });
    }

    let joined = segments.join("/");
    PartName::new(joined).map_err(|error| OoxmlError::InvalidRelationshipTarget {
        part: rels_part.to_owned(),
        id: id.to_owned(),
        target: raw_target.to_owned(),
        detail: error.to_string(),
    })
}

/// Parses `[Content_Types].xml`.
pub(crate) fn parse_content_types(
    part_name: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<ContentTypes> {
    let mut defaults: BTreeMap<String, String> = BTreeMap::new();
    let mut overrides: BTreeMap<PartName, String> = BTreeMap::new();
    let mut folded_parts: BTreeMap<String, PartName> = BTreeMap::new();
    let mut saw_root = false;

    scan_xml(part_name, xml, limits, |element, depth, position| {
        let local = element.local_name();
        let local = local.into_inner();
        if depth == 1 {
            if saw_root || local != "Types" {
                return Err(OoxmlError::InvalidContentTypeEntry {
                    part: part_name.to_owned(),
                    detail: format!("expected root <Types>, found <{local}>"),
                });
            }
            saw_root = true;
            return Ok(());
        }
        if depth != 2 {
            return Err(OoxmlError::InvalidContentTypeEntry {
                part: part_name.to_owned(),
                detail: format!("unexpected nested element <{local}>"),
            });
        }
        match local {
            "Default" => {
                let extension = attribute_value(part_name, element, "Extension", position)?
                    .ok_or_else(|| OoxmlError::InvalidContentTypeEntry {
                        part: part_name.to_owned(),
                        detail: "<Default> is missing Extension".to_owned(),
                    })?;
                let content_type = attribute_value(part_name, element, "ContentType", position)?
                    .ok_or_else(|| OoxmlError::InvalidContentTypeEntry {
                        part: part_name.to_owned(),
                        detail: "<Default> is missing ContentType".to_owned(),
                    })?;
                validate_extension(part_name, &extension)?;
                validate_content_type_value(part_name, &content_type)?;
                let key = extension.to_ascii_lowercase();
                if defaults.contains_key(&key) {
                    return Err(OoxmlError::DuplicateContentTypeDefault { extension: key });
                }
                defaults.insert(key, content_type);
            }
            "Override" => {
                let raw_part = attribute_value(part_name, element, "PartName", position)?
                    .ok_or_else(|| OoxmlError::InvalidContentTypeEntry {
                        part: part_name.to_owned(),
                        detail: "<Override> is missing PartName".to_owned(),
                    })?;
                let content_type = attribute_value(part_name, element, "ContentType", position)?
                    .ok_or_else(|| OoxmlError::InvalidContentTypeEntry {
                        part: part_name.to_owned(),
                        detail: "<Override> is missing ContentType".to_owned(),
                    })?;
                validate_content_type_value(part_name, &content_type)?;
                let part = PartName::new(raw_part.clone()).map_err(|error| {
                    OoxmlError::InvalidContentTypeEntry {
                        part: part_name.to_owned(),
                        detail: format!("invalid override PartName {raw_part:?}: {error}"),
                    }
                })?;
                if overrides.contains_key(&part) {
                    return Err(OoxmlError::DuplicateContentTypeOverride {
                        part: part.to_string(),
                    });
                }
                let folded = part.as_str().to_ascii_lowercase();
                if let Some(existing) = folded_parts.get(&folded) {
                    return Err(OoxmlError::CaseConflict {
                        existing: existing.to_string(),
                        incoming: part.to_string(),
                    });
                }
                folded_parts.insert(folded, part.clone());
                overrides.insert(part, content_type);
            }
            other => {
                return Err(OoxmlError::InvalidContentTypeEntry {
                    part: part_name.to_owned(),
                    detail: format!("unexpected element <{other}>"),
                });
            }
        }
        Ok(())
    })?;

    if !saw_root {
        return Err(OoxmlError::InvalidContentTypeEntry {
            part: part_name.to_owned(),
            detail: "missing <Types> root element".to_owned(),
        });
    }
    Ok(ContentTypes {
        defaults,
        overrides,
    })
}

fn validate_extension(part_name: &str, extension: &str) -> OoxmlResult<()> {
    if extension.is_empty()
        || extension.contains('.')
        || extension.contains('/')
        || extension.contains('\\')
        || extension
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(OoxmlError::InvalidContentTypeEntry {
            part: part_name.to_owned(),
            detail: format!("invalid Default Extension {extension:?}"),
        });
    }
    Ok(())
}

fn validate_content_type_value(part_name: &str, content_type: &str) -> OoxmlResult<()> {
    if content_type.is_empty()
        || content_type.trim() != content_type
        || content_type
            .chars()
            .any(|ch| ch.is_control() || ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n')
    {
        return Err(OoxmlError::InvalidContentTypeEntry {
            part: part_name.to_owned(),
            detail: format!("invalid ContentType {content_type:?}"),
        });
    }
    Ok(())
}

/// Parses a relationships stream and resolves its targets.
pub(crate) fn parse_relationships(
    rels_part: &PartName,
    source: RelationshipSource,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<Relationships> {
    let rels_part_text = rels_part.as_str();
    let mut items = Vec::new();
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut saw_root = false;

    scan_xml(rels_part_text, xml, limits, |element, depth, position| {
        let local_name = element.local_name();
        let local = local_name.into_inner();
        if depth == 1 {
            if saw_root || local != "Relationships" {
                return Err(OoxmlError::InvalidRelationships {
                    part: rels_part_text.to_owned(),
                    detail: format!("expected root <Relationships>, found <{local}>"),
                });
            }
            saw_root = true;
            return Ok(());
        }
        if depth != 2 || local != "Relationship" {
            return Err(OoxmlError::InvalidRelationships {
                part: rels_part_text.to_owned(),
                detail: format!("unexpected element <{local}>"),
            });
        }

        let id = attribute_value(rels_part_text, element, "Id", position)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| OoxmlError::InvalidRelationship {
                part: rels_part_text.to_owned(),
                id: String::new(),
                detail: "missing or empty Id".to_owned(),
            })?;
        if !ids.insert(id.clone()) {
            return Err(OoxmlError::DuplicateRelationshipId {
                part: rels_part_text.to_owned(),
                id,
            });
        }
        let rel_type = attribute_value(rels_part_text, element, "Type", position)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| OoxmlError::InvalidRelationship {
                part: rels_part_text.to_owned(),
                id: id.clone(),
                detail: "missing or empty Type".to_owned(),
            })?;
        let raw_target =
            attribute_value(rels_part_text, element, "Target", position)?.ok_or_else(|| {
                OoxmlError::InvalidRelationship {
                    part: rels_part_text.to_owned(),
                    id: id.clone(),
                    detail: "missing Target".to_owned(),
                }
            })?;
        let target_mode = attribute_value(rels_part_text, element, "TargetMode", position)?;
        let target = match target_mode.as_deref() {
            None | Some("Internal") => RelationshipTarget::Internal(resolve_internal_target(
                rels_part_text,
                &id,
                &source,
                &raw_target,
            )?),
            Some("External") => {
                if raw_target.is_empty() {
                    return Err(OoxmlError::InvalidRelationshipTarget {
                        part: rels_part_text.to_owned(),
                        id: id.clone(),
                        target: raw_target.clone(),
                        detail: "empty external target".to_owned(),
                    });
                }
                RelationshipTarget::External(raw_target.clone())
            }
            Some(other) => {
                return Err(OoxmlError::InvalidRelationship {
                    part: rels_part_text.to_owned(),
                    id: id.clone(),
                    detail: format!("unknown TargetMode {other:?}"),
                });
            }
        };
        items.push(Relationship {
            id,
            rel_type,
            target,
            raw_target,
        });
        Ok(())
    })?;

    if !saw_root {
        return Err(OoxmlError::InvalidRelationships {
            part: rels_part_text.to_owned(),
            detail: "missing <Relationships> root element".to_owned(),
        });
    }

    let mut by_id: Vec<usize> = (0..items.len()).collect();
    by_id.sort_by(|&a, &b| items[a].id.cmp(&items[b].id));
    Ok(Relationships {
        source,
        part: rels_part.clone(),
        items,
        by_id,
    })
}

/// Extracts the SpreadsheetML namespace flavor and root element name from the
/// workbook main part.
pub(crate) fn parse_workbook_namespace(
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<(String, Option<String>)> {
    root_element_and_namespace(part, xml, limits)
}

/// Classifies a package part into a semantic role.
pub(crate) fn classify_part(
    name: &PartName,
    content_type: Option<&str>,
    workbook_part: &PartName,
    is_relationships: bool,
) -> Option<PartRole> {
    if name.as_str() == CONTENT_TYPES_STREAM {
        return Some(PartRole::ContentTypes);
    }
    if is_relationships {
        return Some(PartRole::Relationships);
    }
    if name == workbook_part || content_type.is_some_and(is_workbook_content_type) {
        return Some(PartRole::Workbook);
    }

    let lower_name = name.as_str().to_ascii_lowercase();
    let ct = content_type.unwrap_or_default();
    let lower_ct = ct.to_ascii_lowercase();

    if lower_name.ends_with("/vbaproject.bin") || lower_ct == "application/vnd.ms-office.vbaproject"
    {
        return Some(PartRole::VbaProject);
    }
    if lower_name.starts_with("customxml/")
        || lower_ct.contains("customxmlproperties")
        || lower_ct.contains("customxmlitem")
    {
        return Some(PartRole::CustomXml);
    }
    if lower_name.starts_with("xl/worksheets/") || lower_ct.contains("spreadsheetml.worksheet+xml")
    {
        return Some(PartRole::Worksheet);
    }
    if lower_name == "xl/sharedstrings.xml" || lower_ct.contains("sharedstrings+xml") {
        return Some(PartRole::SharedStrings);
    }
    if lower_name == "xl/styles.xml" || lower_ct.contains("spreadsheetml.styles+xml") {
        return Some(PartRole::Styles);
    }
    if lower_name.starts_with("xl/theme/") || lower_ct.contains("theme+xml") {
        return Some(PartRole::Theme);
    }
    if lower_name.starts_with("xl/tables/") || lower_ct.contains("spreadsheetml.table+xml") {
        return Some(PartRole::Table);
    }
    if lower_name == "xl/calcchain.xml" || lower_ct.contains("calcchain+xml") {
        return Some(PartRole::CalcChain);
    }
    if lower_name == "xl/metadata.xml"
        || lower_name == "xl/sheetmetadata.xml"
        || lower_ct.contains("sheetmetadata+xml")
    {
        return Some(PartRole::Metadata);
    }
    if lower_name.starts_with("xl/charts/") || lower_ct.contains("drawingml.chart+xml") {
        return Some(PartRole::Chart);
    }
    if lower_name.starts_with("xl/drawings/")
        || lower_ct.contains("drawing+xml")
        || lower_ct.contains("vml.drawing")
        || lower_ct.contains("vmldrawing")
    {
        return Some(PartRole::Drawing);
    }

    if lower_name.starts_with("xl/externallinks/") || lower_ct.contains("externallink+xml") {
        return Some(PartRole::Other("external_link".to_owned()));
    }
    if lower_name.starts_with("xl/pivottables/") || lower_ct.contains("pivottable+xml") {
        return Some(PartRole::Other("pivot_table".to_owned()));
    }
    if lower_name.starts_with("xl/pivotcache/") || lower_ct.contains("pivotcache") {
        return Some(PartRole::Other("pivot_cache".to_owned()));
    }
    if lower_name.starts_with("xl/slicers/")
        || lower_name.starts_with("xl/slicercaches/")
        || lower_ct.contains("slicer")
    {
        return Some(PartRole::Other("slicer".to_owned()));
    }
    if lower_name == "xl/connections.xml" || lower_ct.contains("connections+xml") {
        return Some(PartRole::Other("connections".to_owned()));
    }
    if lower_name.starts_with("xl/querytables/") || lower_ct.contains("querytable+xml") {
        return Some(PartRole::Other("query_table".to_owned()));
    }
    if lower_name.starts_with("xl/threadedcomments/") || lower_ct.contains("threadedcomments") {
        return Some(PartRole::Other("threaded_comments".to_owned()));
    }
    if (lower_name.starts_with("xl/comments") && lower_name.ends_with(".xml"))
        || lower_ct.contains("spreadsheetml.comments+xml")
    {
        return Some(PartRole::Other("comments".to_owned()));
    }
    if lower_name.starts_with("xl/activex/") || lower_ct.contains("activex") {
        return Some(PartRole::Other("active_x".to_owned()));
    }
    if lower_name.starts_with("xl/webextensions/")
        || lower_name.starts_with("xl/taskpanes/")
        || lower_ct.contains("webextension")
        || lower_ct.contains("taskpanes")
    {
        return Some(PartRole::Other("web_extension".to_owned()));
    }
    if lower_name.starts_with("_xmlsignatures/") || lower_ct.contains("digital-signature") {
        return Some(PartRole::Other("digital_signature".to_owned()));
    }
    if lower_name.starts_with("docprops/") || lower_ct.contains("-properties+xml") {
        return Some(PartRole::Other("document_properties".to_owned()));
    }
    if lower_name.starts_with("xl/printersettings/")
        || lower_ct.contains("printersettings")
        || lower_name.starts_with("xl/media/")
        || lower_name.starts_with("xl/embeddings/")
        || lower_name.starts_with("xl/richdata/")
        || lower_name.starts_with("xl/ctrlprops/")
        || lower_name.starts_with("xl/controls/")
    {
        return Some(PartRole::Other("auxiliary".to_owned()));
    }

    None
}

fn is_workbook_content_type(content_type: &str) -> bool {
    OoxmlWorkbookKind::from_content_type(content_type).is_some()
}

impl fmt::Display for RelationshipSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package => formatter.write_str("package"),
            Self::Part(part) => write!(formatter, "{part}"),
        }
    }
}
