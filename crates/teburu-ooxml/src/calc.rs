//! Lossless calculation-metadata patching (`calcPr`, `calcChain.xml` removal).
//!
//! Calc-affecting edits update only the `fullCalcOnLoad`/`forceFullCalc`
//! attributes of the existing workbook `calcPr` element (preserving
//! `calcMode`, iterative settings, `calcId`, unknown attributes, namespace
//! prefixes, comments, and every other workbook byte), or insert a minimal
//! `calcPr` in schema order when absent. A stale `calcChain.xml` part is
//! removed together with its relationship entries and content-type override
//! using the same lossless span patcher, leaving all other XML bytes intact.

use std::collections::BTreeSet;

use quick_xml::events::{BytesStart, Event};
use teburu_core::{Limits, Package, PartName, PartRole};

use crate::error::{OoxmlError, OoxmlResult};
use crate::lossless::{
    RawEditSet, apply_local_edits, attr_local_edits, decode_start_tag_for_edit,
    expand_self_closing_tag, parse_start_tag, replace_part_payload_preserving_metadata,
};
use crate::opc::{
    RelationshipTarget, relationships_part_for_part, resolve_internal_target,
    source_for_relationships_part,
};
use crate::worksheet::{NamespaceScope, is_spreadsheet_namespace, split_qname};
use crate::xml::{XmlEncoding, attribute_value, visit_xml_events};

const NS_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

#[derive(Debug, Clone)]
struct WorkbookRoot {
    prefix: Option<String>,
    qname: String,
    namespace: String,
    start: usize,
    start_tag_end: usize,
    end: usize,
    end_tag_start: Option<usize>,
    self_closing: bool,
    children: Vec<WorkbookChild>,
}

#[derive(Debug, Clone)]
struct WorkbookChild {
    local: String,
    namespace: Option<String>,
    start: usize,
}

#[derive(Debug, Clone)]
struct CalcPrLayout {
    start: usize,
    start_tag_end: usize,
}

/// Patches `xl/workbook.xml` calculation properties.
///
/// Returns `Ok(None)` when the workbook already carries both
/// `fullCalcOnLoad` and `forceFullCalc` as true values (no byte change is
/// needed). Otherwise returns the patched workbook XML bytes.
pub(crate) fn patch_workbook_calc_pr(
    part: &str,
    xml: &[u8],
    limits: &Limits,
) -> OoxmlResult<Option<Vec<u8>>> {
    if xml.len() as u64 > limits.max_entry_bytes {
        return Err(OoxmlError::PartTooLarge {
            part: part.to_owned(),
            size: xml.len() as u64,
            limit: limits.max_entry_bytes,
        });
    }
    let mut encoding: Option<XmlEncoding> = None;
    let mut scope = NamespaceScope::new();
    let mut root: Option<WorkbookRoot> = None;
    let mut root_namespace: Option<String> = None;
    let mut calc_pr: Option<CalcPrLayout> = None;
    let mut open_child: Option<usize> = None;

    visit_xml_events(part, xml, limits, |event, depth, span| {
        encoding = Some(span.encoding);
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                scope.push_frame(part, element, span.raw_start)?;
                let raw_name = element.name().into_inner();
                let (prefix, local) = split_qname(part, raw_name, span.raw_start)?;
                let namespace = match &prefix {
                    Some(prefix) => scope.resolve(prefix),
                    None => scope.resolve(""),
                };
                if depth == 1 {
                    if root.is_some() {
                        return Err(OoxmlError::InvalidWorkbook {
                            part: part.to_owned(),
                            detail: "multiple <workbook> roots".to_owned(),
                        });
                    }
                    if local != "workbook" || !is_spreadsheet_namespace(namespace.as_deref()) {
                        return Err(OoxmlError::InvalidWorkbook {
                            part: part.to_owned(),
                            detail: format!(
                                "expected <workbook> in a SpreadsheetML namespace, found <{raw_name}> with namespace {:?}",
                                namespace
                            ),
                        });
                    }
                    let ns = namespace.unwrap_or_default();
                    root_namespace = Some(ns.clone());
                    root = Some(WorkbookRoot {
                        prefix,
                        qname: raw_name.to_owned(),
                        namespace: ns,
                        start: span.raw_start,
                        start_tag_end: span.raw_end,
                        end: if is_empty { span.raw_end } else { 0 },
                        end_tag_start: None,
                        self_closing: is_empty,
                        children: Vec::new(),
                    });
                } else if depth == 2
                    && let Some(root_layout) = &mut root
                {
                    let index = root_layout.children.len();
                    root_layout.children.push(WorkbookChild {
                        local: local.clone(),
                        namespace: namespace.clone(),
                        start: span.raw_start,
                    });
                    if !is_empty {
                        open_child = Some(index);
                    }
                    if root_namespace.as_deref() == namespace.as_deref() && local == "calcPr" {
                        if calc_pr.is_some() {
                            return Err(OoxmlError::InvalidWorkbook {
                                part: part.to_owned(),
                                detail: "duplicate <calcPr> element".to_owned(),
                            });
                        }
                        calc_pr = Some(CalcPrLayout {
                            start: span.raw_start,
                            start_tag_end: span.raw_end,
                        });
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
                Ok(())
            }
            Event::End(_) => {
                let _ = open_child.take();
                if depth == 1
                    && let Some(root_layout) = &mut root
                {
                    root_layout.end = span.raw_end;
                    root_layout.end_tag_start = Some(span.raw_start);
                    root_layout.self_closing = false;
                }
                scope.pop_frame();
                Ok(())
            }
            _ => Ok(()),
        }
    })?;

    let encoding = encoding.ok_or_else(|| OoxmlError::InvalidWorkbook {
        part: part.to_owned(),
        detail: "empty workbook XML".to_owned(),
    })?;
    let root = root.ok_or_else(|| OoxmlError::InvalidWorkbook {
        part: part.to_owned(),
        detail: "missing <workbook> root element".to_owned(),
    })?;

    let mut edits = RawEditSet::new(encoding);
    if let Some(calc) = &calc_pr {
        let tag_text =
            decode_start_tag_for_edit(part, encoding, xml, calc.start, calc.start_tag_end)?;
        let tag = parse_start_tag(&tag_text).map_err(|detail| OoxmlError::InvalidWorkbook {
            part: part.to_owned(),
            detail: format!("malformed <calcPr> start tag: {detail}"),
        })?;
        let mut local_edits = Vec::new();
        for name in ["fullCalcOnLoad", "forceFullCalc"] {
            let desired = match tag.attr(name) {
                Some(attribute) => {
                    if is_xsd_true(&attribute.raw_value) {
                        attribute.raw_value.clone()
                    } else {
                        "1".to_owned()
                    }
                }
                None => "1".to_owned(),
            };
            local_edits.extend(attr_local_edits(&tag, name, Some(&desired))?);
        }
        if local_edits.is_empty() {
            return Ok(None);
        }
        let updated_tag = apply_local_edits(&tag_text, local_edits)?;
        edits.replace_utf8(calc.start, calc.start_tag_end, &updated_tag);
        let patched = edits.finish(xml, part, limits)?;
        return Ok(Some(patched));
    }

    // No calcPr: insert a minimal element in schema order (or expand a
    // self-closing root).
    let calc_qname = qualified_name(root.prefix.as_deref(), "calcPr");
    let calc_xml = format!("<{calc_qname} fullCalcOnLoad=\"1\" forceFullCalc=\"1\"/>");
    if root.self_closing {
        let tag_text =
            decode_start_tag_for_edit(part, encoding, xml, root.start, root.start_tag_end)?;
        let opened = expand_self_closing_tag(&tag_text)?;
        let replacement = format!("{opened}{calc_xml}</{}>", root.qname);
        edits.replace_utf8(root.start, root.end, &replacement);
    } else {
        let anchor = workbook_insertion_anchor(part, &root, &calc_xml)?;
        edits.insert_utf8(anchor, &calc_xml);
    }
    let patched = edits.finish(xml, part, limits)?;
    Ok(Some(patched))
}

fn is_xsd_true(raw: &str) -> bool {
    matches!(raw.trim(), "1" | "true")
}

fn qualified_name(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{local}"),
        _ => local.to_owned(),
    }
}

fn workbook_insertion_anchor(
    part: &str,
    root: &WorkbookRoot,
    _calc_xml: &str,
) -> OoxmlResult<usize> {
    const CALC_PR_ORDER: u8 = 10;
    let mut anchor: Option<usize> = None;
    for child in &root.children {
        if child.namespace.as_deref() != Some(root.namespace.as_str()) {
            continue;
        }
        if let Some(order) = workbook_child_order(&child.local) {
            if order > CALC_PR_ORDER && anchor.is_none() {
                anchor = Some(child.start);
            }
        } else {
            return Err(OoxmlError::UnsupportedEdit {
                detail: format!(
                    "cannot insert <calcPr> because workbook child <{}> has unprovable schema order",
                    child.local
                ),
            });
        }
    }
    anchor
        .or(root.end_tag_start)
        .ok_or_else(|| OoxmlError::InvalidWorkbook {
            part: part.to_owned(),
            detail: "workbook root has no insertion point".to_owned(),
        })
}

fn workbook_child_order(local: &str) -> Option<u8> {
    Some(match local {
        "fileVersion" => 1,
        "fileSharing" => 2,
        "workbookPr" => 3,
        "workbookProtection" => 4,
        "bookViews" => 5,
        "sheets" => 6,
        "functionGroups" => 7,
        "externalReferences" => 8,
        "definedNames" => 9,
        "calcPr" => 10,
        "oleSize" => 11,
        "customWorkbookViews" => 12,
        "pivotCaches" => 13,
        "smartTagPr" => 14,
        "smartTagTypes" => 15,
        "webPublishing" => 16,
        "fileRecoveryPr" => 17,
        "webPublishObjects" => 18,
        "extLst" => 19,
        _ => return None,
    })
}

/// Finds calc-chain parts referenced by role, name, content type, or
/// relationship type. Only parts actually present in the package are returned.
pub(crate) fn find_calc_chain_parts(
    package: &Package,
    limits: &Limits,
) -> OoxmlResult<BTreeSet<PartName>> {
    let mut names = BTreeSet::new();
    for part in package.parts() {
        let lower_name = part.name().as_str().to_ascii_lowercase();
        let lower_type = part.content_type().unwrap_or_default().to_ascii_lowercase();
        if matches!(part.role(), Some(PartRole::CalcChain))
            || lower_name == "xl/calcchain.xml"
            || lower_type.contains("calcchain+xml")
        {
            names.insert(part.name().clone());
        }
    }
    for part in package.parts() {
        let Some(source) = source_for_relationships_part(part.name()) else {
            continue;
        };
        let relationships =
            crate::opc::parse_relationships(part.name(), source, part.payload(), limits)?;
        for relationship in relationships.items() {
            if relationship.rel_type().ends_with("/calcChain")
                && let RelationshipTarget::Internal(target) = relationship.target()
                && package.contains(target)
            {
                names.insert(target.clone());
            }
        }
    }
    names.retain(|name| package.contains(name));
    Ok(names)
}

/// Removes calc-chain parts, their inbound relationships, their owned
/// relationships streams, and content-type overrides via lossless edits.
///
/// Returns the removed part names in deterministic order.
pub(crate) fn remove_calc_chain(
    package: &mut Package,
    calc_parts: &BTreeSet<PartName>,
    limits: &Limits,
) -> OoxmlResult<Vec<PartName>> {
    if calc_parts.is_empty() {
        return Ok(Vec::new());
    }
    let mut to_remove: BTreeSet<PartName> = calc_parts.clone();
    for part in calc_parts {
        if let Some(rels) = relationships_part_for_part(part)
            && package.contains(&rels)
        {
            to_remove.insert(rels);
        }
    }

    // Patch relationships streams that reference removed parts or are typed as
    // calcChain relationships.
    let rels_parts: Vec<PartName> = package
        .parts()
        .iter()
        .filter(|part| {
            !to_remove.contains(part.name()) && source_for_relationships_part(part.name()).is_some()
        })
        .map(|part| part.name().clone())
        .collect();
    for rels_part in rels_parts {
        let Some(payload) = package.part(&rels_part).map(|part| part.payload().to_vec()) else {
            continue;
        };
        let Some(source) = source_for_relationships_part(&rels_part) else {
            continue;
        };
        let (encoding, spans) = collect_direct_child_removals(
            rels_part.as_str(),
            &payload,
            limits,
            "Relationships",
            NS_RELATIONSHIPS,
            "Relationship",
            |element, position| {
                if let Some(rel_type) =
                    attribute_value(rels_part.as_str(), element, "Type", position as u64)?
                    && rel_type.trim().ends_with("/calcChain")
                {
                    return Ok(true);
                }
                let target_mode =
                    attribute_value(rels_part.as_str(), element, "TargetMode", position as u64)?;
                if target_mode
                    .as_deref()
                    .is_some_and(|mode| mode != "Internal")
                {
                    return Ok(false);
                }
                let Some(target) =
                    attribute_value(rels_part.as_str(), element, "Target", position as u64)?
                else {
                    return Ok(false);
                };
                let id = attribute_value(rels_part.as_str(), element, "Id", position as u64)?
                    .unwrap_or_default();
                let Ok(resolved) =
                    resolve_internal_target(rels_part.as_str(), &id, &source, target.trim())
                else {
                    return Ok(false);
                };
                Ok(to_remove.contains(&resolved))
            },
        )?;
        if !spans.is_empty() {
            let mut edits = RawEditSet::new(encoding);
            for (start, end) in spans {
                edits.replace_raw(start, end, Vec::new());
            }
            let patched = edits.finish(&payload, rels_part.as_str(), limits)?;
            replace_part_payload_preserving_metadata(package, &rels_part, patched)?;
        }
    }

    // Remove content-type overrides for every removed part.
    let content_types_name = package
        .parts()
        .iter()
        .find(|part| {
            matches!(part.role(), Some(PartRole::ContentTypes))
                || part
                    .name()
                    .as_str()
                    .eq_ignore_ascii_case(teburu_core::CONTENT_TYPES_PART_NAME)
        })
        .map(|part| part.name().clone());
    if let Some(ct_part) = content_types_name {
        let payload = package
            .part(&ct_part)
            .map(|part| part.payload().to_vec())
            .ok_or_else(|| OoxmlError::PartNotFound {
                name: ct_part.to_string(),
            })?;
        let (encoding, spans) = collect_direct_child_removals(
            ct_part.as_str(),
            &payload,
            limits,
            "Types",
            NS_CONTENT_TYPES,
            "Override",
            |element, position| {
                let Some(raw_part) =
                    attribute_value(ct_part.as_str(), element, "PartName", position as u64)?
                else {
                    return Ok(false);
                };
                let part = PartName::new(raw_part).map_err(|error| {
                    OoxmlError::InvalidContentTypeEntry {
                        part: ct_part.to_string(),
                        detail: error.to_string(),
                    }
                })?;
                Ok(to_remove.contains(&part))
            },
        )?;
        if !spans.is_empty() {
            let mut edits = RawEditSet::new(encoding);
            for (start, end) in spans {
                edits.replace_raw(start, end, Vec::new());
            }
            let patched = edits.finish(&payload, ct_part.as_str(), limits)?;
            replace_part_payload_preserving_metadata(package, &ct_part, patched)?;
        }
    }

    // Remove the parts themselves in package order for deterministic bookkeeping.
    let removal_order: Vec<PartName> = package
        .parts()
        .iter()
        .filter(|part| to_remove.contains(part.name()))
        .map(|part| part.name().clone())
        .collect();
    let mut removed = Vec::new();
    for name in removal_order {
        if package.remove_part(&name).is_some() {
            removed.push(name);
        }
    }
    Ok(removed)
}

#[allow(clippy::type_complexity)]
fn collect_direct_child_removals<F>(
    part: &str,
    xml: &[u8],
    limits: &Limits,
    root_local: &str,
    root_namespace: &str,
    child_local: &str,
    mut predicate: F,
) -> OoxmlResult<(XmlEncoding, Vec<(usize, usize)>)>
where
    F: FnMut(&BytesStart<'_>, usize) -> OoxmlResult<bool>,
{
    let mut encoding: Option<XmlEncoding> = None;
    let mut scope = NamespaceScope::new();
    let mut root_ns: Option<String> = None;
    let mut saw_root = false;
    let mut spans = Vec::new();
    let mut pending_span: Option<usize> = None;

    visit_xml_events(part, xml, limits, |event, depth, span| {
        encoding = Some(span.encoding);
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                scope.push_frame(part, element, span.raw_start)?;
                let raw_name = element.name().into_inner();
                let (prefix, local) = split_qname(part, raw_name, span.raw_start)?;
                let namespace = match &prefix {
                    Some(prefix) => scope.resolve(prefix),
                    None => scope.resolve(""),
                };
                if depth == 1 {
                    if saw_root {
                        return Err(container_error(part, root_local, "multiple root elements"));
                    }
                    saw_root = true;
                    if local != root_local || namespace.as_deref() != Some(root_namespace) {
                        return Err(container_error(
                            part,
                            root_local,
                            format!(
                                "expected <{root_local}> in namespace {root_namespace}, found <{raw_name}> with namespace {:?}",
                                namespace
                            ),
                        ));
                    }
                    root_ns = namespace;
                } else if depth == 2
                    && root_ns.as_deref() == namespace.as_deref()
                    && local == child_local
                    && predicate(element, span.raw_start)?
                {
                    if is_empty {
                        spans.push((span.raw_start, span.raw_end));
                    } else {
                        pending_span = Some(span.raw_start);
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
                Ok(())
            }
            Event::End(_) => {
                if depth == 2
                    && let Some(start) = pending_span.take()
                {
                    spans.push((start, span.raw_end));
                }
                scope.pop_frame();
                Ok(())
            }
            Event::DocType(_) => Err(OoxmlError::DtdForbidden {
                part: part.to_owned(),
            }),
            _ => Ok(()),
        }
    })?;
    let encoding =
        encoding.ok_or_else(|| container_error(part, root_local, "empty XML document"))?;
    if !saw_root {
        return Err(container_error(part, root_local, "missing root element"));
    }
    Ok((encoding, spans))
}

fn container_error(part: &str, root_local: &str, detail: impl Into<String>) -> OoxmlError {
    let detail = detail.into();
    if root_local == "Types" {
        OoxmlError::InvalidContentTypeEntry {
            part: part.to_owned(),
            detail,
        }
    } else {
        OoxmlError::InvalidRelationships {
            part: part.to_owned(),
            detail,
        }
    }
}
