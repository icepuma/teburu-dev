//! Encode row-local arithmetic references as direct record positions.
//! A range shared across batches or a different reference form selects
//! the general graph before any partial results become visible.
use super::super::{ModelIndex, RangeForm, RangeRef, RangeSheetScope, build, ids, parse_formula};
use super::{
    Adjacency, Digest, EdgeKind, Link, NodeId, NodeKind, Packed, Payload, Records, Revision,
    Vertex, Workbook, decode_id,
};
use std::collections::BTreeMap;
use teburu_core::Sheet;

pub(super) fn build(workbook: &Workbook, revision: Revision) -> Option<Packed<'_>> {
    let [sheet] = workbook.sheets() else {
        return None;
    };
    if !workbook.tables().is_empty() || !workbook.external_links().is_empty() {
        return None;
    }
    let used = sheet.data().used_range()?;
    let index = ModelIndex::new(workbook);
    let meta = index.sheet_meta(sheet.id())?.clone();
    let header = build::header(workbook, revision, &index);
    if !header.diagnostics.is_empty()
        || header
            .range_keys
            .keys()
            .any(|key| key.form == RangeForm::Cell)
    {
        return None;
    }
    let ids: BTreeMap<_, _> = header
        .nodes
        .keys()
        .enumerate()
        .map(|(i, k)| (k.clone(), i))
        .collect();
    let sheet_id = ids::sheet_node_id(workbook.id(), sheet.id());
    let parent = *ids.get(&sheet_id)?;
    let mut records = Records::default();
    for node in header.nodes.into_values() {
        records.vertices.push(Vertex {
            digest: decode_id(node.id.as_str())?,
            data: Payload::Structural(Box::new(node)),
        });
    }
    for edge in header.edges.into_values() {
        records.links.push(Link {
            digest: decode_id(edge.id.as_str())?,
            source: *ids.get(&edge.from)?,
            target: *ids.get(&edge.to)?,
            kind: edge.kind,
            ordinal: edge.ordinal,
            record: Some(Box::new(edge)),
        });
    }
    let project = |range| project(sheet, workbook, &sheet_id, range);
    #[cfg(not(target_arch = "wasm32"))]
    let batches = build::parallel::batches(sheet, project);
    #[cfg(target_arch = "wasm32")]
    let batches = None::<Vec<Option<Records<'_>>>>;
    let batches = batches
        .unwrap_or_else(|| vec![project(used)])
        .into_iter()
        .collect::<Option<Vec<_>>>()?;
    records
        .vertices
        .reserve_exact(batches.iter().map(|b| b.vertices.len()).sum());
    records
        .links
        .reserve_exact(batches.iter().map(|b| b.links.len()).sum());
    for batch in batches {
        let base = records.vertices.len();
        records.vertices.extend(batch.vertices);
        records
            .links
            .extend(batch.links.into_iter().map(|mut edge| {
                edge.source = if edge.kind == EdgeKind::Contains {
                    parent
                } else {
                    edge.source + base
                };
                edge.target += base;
                edge
            }));
    }
    let nodes = || order(&records.vertices, |v| &v.digest);
    let edges = || order(&records.links, |e| &e.digest);
    #[cfg(not(target_arch = "wasm32"))]
    let sorted = if records.vertices.len() >= 16384 {
        std::thread::scope(|s| {
            let task = std::thread::Builder::new().spawn_scoped(s, edges).ok()?;
            Some((nodes(), task.join().ok()?))
        })
    } else {
        None
    };
    #[cfg(target_arch = "wasm32")]
    let sorted = None;
    let (nodes, edges) = sorted.unwrap_or_else(|| (nodes(), edges()));
    let (outgoing, incoming) = Adjacency::from_positions(
        nodes.len(),
        edges.len(),
        |i| {
            let e = &records.links[i];
            Some((e.source, e.target))
        },
        |i| {
            let e = &records.links[i];
            (
                records.vertices[e.source].digest,
                e.kind,
                e.ordinal,
                e.digest,
            )
        },
        nodes.iter().copied(),
    );
    Some(Packed {
        sheet: meta,
        cells: super::cells::Cells::build(&records),
        records,
        nodes,
        edges,
        outgoing,
        incoming,
    })
}

fn project<'a>(
    sheet: &'a Sheet,
    workbook: &Workbook,
    parent: &NodeId,
    range: RangeRef,
) -> Option<Records<'a>> {
    let mut records = Records::default();
    let scope = RangeSheetScope::Single(sheet.name().as_str().to_owned()).canonical_string();
    let mut points = BTreeMap::new();
    let mut refs = Vec::new();
    let mut row = 0;
    for (address, cell) in sheet.data().iter_range_compact(range) {
        let text = address.to_a1();
        let digest = ids::node_digest(
            NodeKind::Cell,
            &[workbook.id().as_str(), sheet.id().as_str(), &text],
        );
        let id = NodeId::from_digest(digest);
        let source = records.vertices.len();
        refs.clear();
        if let Some(formula) = cell.formula() {
            let parsed = parse_formula(formula.raw_text()).ok()?;
            crate::graph::collect_arithmetic(parsed.expr(), address, &mut refs)?;
        }
        records.vertices.push(Vertex {
            digest,
            data: Payload::Cell {
                address,
                cell,
                references: refs.len(),
            },
        });
        records.links.push(Link {
            digest: ids::edge_digest(parent, &id, EdgeKind::Contains, 0),
            source: 0,
            target: source,
            kind: EdgeKind::Contains,
            ordinal: 0,
            record: None,
        });
        for (occurrence, &(_, addr)) in refs.iter().enumerate() {
            if addr.row() != address.row() {
                return None;
            }
            if row != addr.row() {
                points.clear();
                row = addr.row();
            }
            let target = *points.entry(addr).or_insert_with(|| {
                let target = records.vertices.len();
                let digest = ids::node_digest(
                    NodeKind::Range,
                    &[
                        workbook.id().as_str(),
                        RangeForm::Cell.as_str(),
                        &scope,
                        &addr.to_a1(),
                        "",
                    ],
                );
                records.vertices.push(Vertex {
                    digest,
                    data: Payload::Point(addr),
                });
                target
            });
            let ordinal = u32::try_from(occurrence).ok()?;
            let to = NodeId::from_digest(records.vertices[target].digest);
            records.links.push(Link {
                digest: ids::edge_digest(&id, &to, EdgeKind::References, ordinal),
                source,
                target,
                ordinal,
                kind: EdgeKind::References,
                record: None,
            });
        }
    }
    Some(records)
}

fn order<T>(items: &[T], digest: impl Fn(&T) -> &Digest) -> Vec<usize> {
    let mut keys: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let mut key = [0; 8];
            key.copy_from_slice(&digest(item)[..8]);
            (u64::from_be_bytes(key), i)
        })
        .collect();
    keys.sort_unstable_by_key(|p| p.0);
    for tied in keys.chunk_by_mut(|a, b| a.0 == b.0) {
        if tied.len() > 1 {
            tied.sort_unstable_by_key(|p| digest(&items[p.1]));
        }
    }
    keys.into_iter().map(|(_, i)| i).collect()
}
