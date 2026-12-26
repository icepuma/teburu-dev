//! Read-only parser for `xl/metadata.xml` dynamic-array cell metadata (`XLDAPR`).
//!
//! Identifies 1-based `cm` cell-metadata indices that reference an `XLDAPR`
//! `futureMetadata` block carrying `dynamicArrayProperties fDynamic="1"`.
//! The package part itself is never modified.

use std::collections::BTreeSet;

use quick_xml::events::Event;
use teburu_core::{Limits, PartName, PartRole};

use crate::error::OoxmlResult;
use crate::import::{parse_xsd_bool, payload_for};
use crate::opc::RelationshipTarget;
use crate::package::OoxmlPackage;
use crate::xml::{attribute_local_value, read_xml_events};

/// Returns the set of 1-based `cm` indices marked as dynamic array formulas.
///
/// Missing parts or metadata without `XLDAPR` dynamic-array entries return an
/// empty set without failing workbook import.
pub(crate) fn parse_dynamic_array_metadata(
    package: &OoxmlPackage,
    limits: &Limits,
) -> OoxmlResult<BTreeSet<u32>> {
    let Some(part) = find_metadata_part(package) else {
        return Ok(BTreeSet::new());
    };
    let xml = payload_for(package, &part)?;
    parse_metadata_xml(part.as_str(), xml, limits).or_else(|_| Ok(BTreeSet::new()))
}

fn find_metadata_part(package: &OoxmlPackage) -> Option<PartName> {
    if let Some(relationships) = package.relationships_for_part(package.workbook_part())
        && let Some(relationship) = relationships
            .by_type_suffix("/sheetMetadata")
            .chain(relationships.by_type_suffix("/metadata"))
            .next()
        && let RelationshipTarget::Internal(part) = relationship.target()
        && package.package().contains(part)
    {
        return Some(part.clone());
    }
    if let Some(info) = package
        .metadata()
        .parts()
        .iter()
        .find(|part| matches!(part.role(), Some(PartRole::Metadata)))
        && package.package().contains(info.name())
    {
        return Some(info.name().clone());
    }
    let fallback = PartName::new("xl/metadata.xml").ok()?;
    package.package().contains(&fallback).then_some(fallback)
}

fn parse_metadata_xml(part: &str, xml: &[u8], limits: &Limits) -> OoxmlResult<BTreeSet<u32>> {
    let mut xldapr_types = BTreeSet::new();
    let mut next_type_index = 1u32;

    let mut in_future_xldapr = false;
    let mut future_depth: Option<u32> = None;
    let mut future_bk_index = 0u32;
    let mut in_future_bk = false;
    let mut future_bk_dynamic = false;
    let mut xldapr_dynamic_entries = BTreeSet::new();

    let mut cell_meta_depth: Option<u32> = None;
    let mut next_cm_index = 1u32;
    let mut in_cm_bk = false;
    let mut cm_bk_is_dynamic = false;
    let mut dynamic_cm = BTreeSet::new();

    read_xml_events(part, xml, limits, |event, depth, position| {
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let local = element.local_name().into_inner();
                match local {
                    "metadataType" => {
                        let name = attribute_local_value(part, element, "name", position)?;
                        if name.as_deref() == Some("XLDAPR") {
                            xldapr_types.insert(next_type_index);
                        }
                        next_type_index = next_type_index.saturating_add(1);
                    }
                    "futureMetadata" => {
                        let name = attribute_local_value(part, element, "name", position)?;
                        if !is_empty && name.as_deref() == Some("XLDAPR") {
                            in_future_xldapr = true;
                            future_depth = Some(depth);
                            future_bk_index = 0;
                        }
                    }
                    "bk" if in_future_xldapr && future_depth.is_some_and(|d| depth == d + 1) => {
                        if !is_empty {
                            in_future_bk = true;
                            future_bk_dynamic = false;
                        } else {
                            future_bk_index = future_bk_index.saturating_add(1);
                        }
                    }
                    "dynamicArrayProperties" if in_future_bk => {
                        if let Some(flag) =
                            attribute_local_value(part, element, "fDynamic", position)?
                            && parse_xsd_bool(flag.trim()) == Some(true)
                        {
                            future_bk_dynamic = true;
                        }
                    }
                    "cellMetadata" if !is_empty => {
                        cell_meta_depth = Some(depth);
                        next_cm_index = 1;
                    }
                    "bk" if cell_meta_depth.is_some_and(|d| depth == d + 1) => {
                        if !is_empty {
                            in_cm_bk = true;
                            cm_bk_is_dynamic = false;
                        } else {
                            next_cm_index = next_cm_index.saturating_add(1);
                        }
                    }
                    "rc" if in_cm_bk => {
                        let t = attribute_local_value(part, element, "t", position)?
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        let v = attribute_local_value(part, element, "v", position)?
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        if let (Some(t), Some(v)) = (t, v)
                            && xldapr_types.contains(&t)
                            && xldapr_dynamic_entries.contains(&v)
                        {
                            cm_bk_is_dynamic = true;
                        }
                    }
                    _ => {}
                }
            }
            Event::End(element) => {
                let local = element.local_name().into_inner();
                match local {
                    "futureMetadata" if future_depth == Some(depth) => {
                        in_future_xldapr = false;
                        future_depth = None;
                        in_future_bk = false;
                    }
                    "bk" if in_future_bk && future_depth.is_some_and(|d| depth == d + 1) => {
                        if future_bk_dynamic {
                            xldapr_dynamic_entries.insert(future_bk_index);
                        }
                        future_bk_index = future_bk_index.saturating_add(1);
                        in_future_bk = false;
                    }
                    "cellMetadata" if cell_meta_depth == Some(depth) => {
                        cell_meta_depth = None;
                        in_cm_bk = false;
                    }
                    "bk" if in_cm_bk && cell_meta_depth.is_some_and(|d| depth == d + 1) => {
                        if cm_bk_is_dynamic {
                            dynamic_cm.insert(next_cm_index);
                        }
                        next_cm_index = next_cm_index.saturating_add(1);
                        in_cm_bk = false;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    })?;

    Ok(dynamic_cm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xldapr_dynamic_array_cm_indices() {
        let xml = r#"<metadata>
            <metadataTypes count="2">
                <metadataType name="XLRICHVALUE"/>
                <metadataType name="XLDAPR"/>
            </metadataTypes>
            <futureMetadata name="XLDAPR" count="2">
                <bk><extLst><ext><dynamicArrayProperties fDynamic="0"/></ext></extLst></bk>
                <bk><extLst><ext><dynamicArrayProperties fDynamic="1"/></ext></extLst></bk>
            </futureMetadata>
            <cellMetadata count="2">
                <bk><rc t="2" v="0"/></bk>
                <bk><rc t="2" v="1"/></bk>
            </cellMetadata>
        </metadata>"#;
        let result = parse_metadata_xml("xl/metadata.xml", xml.as_bytes(), &Limits::default())
            .expect("metadata parses");
        assert_eq!(result, BTreeSet::from([2u32]));
    }
}
