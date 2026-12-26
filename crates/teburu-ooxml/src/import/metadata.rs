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
/// empty set. Malformed metadata XML or security/limit violations fail closed.
pub(crate) fn parse_dynamic_array_metadata(
    package: &OoxmlPackage,
    limits: &Limits,
) -> OoxmlResult<BTreeSet<u32>> {
    let Some(part) = find_metadata_part(package) else {
        return Ok(BTreeSet::new());
    };
    let xml = payload_for(package, &part)?;
    parse_metadata_xml(part.as_str(), xml, limits)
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
    let mut in_metadata_root = false;
    let mut types_depth: Option<u32> = None;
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
    let mut cell_meta_rcs: Vec<(u32, u32, u32)> = Vec::new();

    read_xml_events(part, xml, limits, |event, depth, position| {
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                let local = element.local_name().into_inner();
                match local {
                    "metadata" if depth == 1 && !is_empty => {
                        in_metadata_root = true;
                    }
                    "metadataTypes" if in_metadata_root && depth == 2 && !is_empty => {
                        types_depth = Some(depth);
                    }
                    "metadataType" if types_depth.is_some_and(|d| depth == d + 1) => {
                        let name = attribute_local_value(part, element, "name", position)?;
                        if name.as_deref() == Some("XLDAPR") {
                            xldapr_types.insert(next_type_index);
                        }
                        next_type_index = next_type_index.saturating_add(1);
                    }
                    "futureMetadata" if in_metadata_root && depth == 2 => {
                        let name = attribute_local_value(part, element, "name", position)?;
                        if !is_empty && name.as_deref() == Some("XLDAPR") {
                            in_future_xldapr = true;
                            future_depth = Some(depth);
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
                    "cellMetadata" if in_metadata_root && depth == 2 && !is_empty => {
                        cell_meta_depth = Some(depth);
                    }
                    "bk" if cell_meta_depth.is_some_and(|d| depth == d + 1) => {
                        if !is_empty {
                            in_cm_bk = true;
                        } else {
                            next_cm_index = next_cm_index.saturating_add(1);
                        }
                    }
                    "rc" if in_cm_bk && cell_meta_depth.is_some_and(|d| depth == d + 2) => {
                        let t = attribute_local_value(part, element, "t", position)?
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        let v = attribute_local_value(part, element, "v", position)?
                            .and_then(|v| v.trim().parse::<u32>().ok());
                        if let (Some(t), Some(v)) = (t, v) {
                            cell_meta_rcs.push((next_cm_index, t, v));
                        }
                    }
                    _ => {}
                }
            }
            Event::End(element) => {
                let local = element.local_name().into_inner();
                match local {
                    "metadata" if depth == 1 => {
                        in_metadata_root = false;
                    }
                    "metadataTypes" if types_depth == Some(depth) => {
                        types_depth = None;
                    }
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

    let mut dynamic_cm = BTreeSet::new();
    for (cm_index, t, v) in cell_meta_rcs {
        if xldapr_types.contains(&t) && xldapr_dynamic_entries.contains(&v) {
            dynamic_cm.insert(cm_index);
        }
    }
    Ok(dynamic_cm)
}

#[cfg(test)]
mod tests {
    use crate::error::OoxmlError;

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

    #[test]
    fn resolves_out_of_order_cell_metadata_and_scopes_metadata_types() {
        let xml = r#"<metadata>
            <cellMetadata count="2">
                <bk><rc t="1" v="0"/></bk>
                <bk><rc t="1" v="1"/></bk>
            </cellMetadata>
            <extLst><ext><metadataType name="FAKE"/></ext></extLst>
            <metadataTypes count="1">
                <metadataType name="XLDAPR"/>
            </metadataTypes>
            <futureMetadata name="XLDAPR" count="2">
                <bk><extLst><ext><dynamicArrayProperties fDynamic="1"/></ext></extLst></bk>
                <bk><extLst><ext><dynamicArrayProperties fDynamic="0"/></ext></extLst></bk>
            </futureMetadata>
        </metadata>"#;
        let result = parse_metadata_xml("xl/metadata.xml", xml.as_bytes(), &Limits::default())
            .expect("metadata parses");
        assert_eq!(result, BTreeSet::from([1u32]));
    }

    #[test]
    fn rejects_dtd_malformed_and_overdeep_metadata() {
        let dtd = br#"<!DOCTYPE metadata><metadata/>"#;
        assert!(matches!(
            parse_metadata_xml("xl/metadata.xml", dtd, &Limits::default()),
            Err(OoxmlError::DtdForbidden { .. })
        ));

        let malformed = br#"<metadata><cellMetadata></metadata>"#;
        assert!(matches!(
            parse_metadata_xml("xl/metadata.xml", malformed, &Limits::default()),
            Err(OoxmlError::Xml { .. })
        ));

        let deep = br#"<metadata><a><b><c/></b></a></metadata>"#;
        let shallow = Limits {
            max_xml_depth: 2,
            ..Limits::default()
        };
        assert!(matches!(
            parse_metadata_xml("xl/metadata.xml", deep, &shallow),
            Err(OoxmlError::XmlDepthExceeded { .. })
        ));
    }
}
