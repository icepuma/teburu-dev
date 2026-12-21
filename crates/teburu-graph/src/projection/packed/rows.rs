//! Encode row-local arithmetic references as direct record positions.
//! A range shared across batches or a different reference form selects
//! the general graph before any partial results become visible.
use super::super::{ModelIndex, RangeForm, RangeRef, RangeSheetScope, build, ids, parse_formula};
use super::{
    Adjacency, Digest, EdgeKind, Link, NodeId, Packed, Payload, Records, Revision, Vertex, Workbook,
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
            digest: *node.id.digest(),
            data: Payload::Structural(Box::new(node)),
        });
    }
    for edge in header.edges.into_values() {
        records.links.push(Link {
            digest: *edge.id.digest(),
            source: *ids.get(&edge.from)?,
            target: *ids.get(&edge.to)?,
            kind: edge.kind,
            ordinal: edge.ordinal,
            record: Some(Box::new(edge)),
        });
    }
    let cells = project(sheet, workbook, &sheet_id, used)?;
    let base = records.vertices.len();
    records.vertices.reserve_exact(cells.vertices.len());
    records.links.reserve_exact(cells.links.len());
    records.vertices.extend(cells.vertices);
    records
        .links
        .extend(cells.links.into_iter().map(|mut edge| {
            edge.source = if edge.kind == EdgeKind::Contains {
                parent
            } else {
                edge.source + base
            };
            edge.target += base;
            edge
        }));
    let nodes = order(&records.vertices, |v| &v.digest);
    let edges = order(&records.links, |e| &e.digest);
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
    // One digest per scope. Every ID below is built from fields.
    let cell_ids = ids::Structural::cells(workbook.id(), sheet.id());
    let point_ids = ids::Structural::points(workbook.id(), &scope);
    let contains_ids = ids::Structural::contains(parent, &cell_ids.at(range.top_left()));
    let reference_ids = ids::Structural::references(&cell_ids.at(range.top_left()));
    for (address, cell) in sheet.data().iter_range_compact(range) {
        let digest = cell_ids.at(address);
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
            digest: contains_ids.edge(&digest, 0),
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
                let digest = point_ids.at(addr);
                records.vertices.push(Vertex {
                    digest,
                    data: Payload::Point(addr),
                });
                target
            });
            let ordinal = u32::try_from(occurrence).ok()?;
            records.links.push(Link {
                digest: reference_ids.edge(&digest, ordinal),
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

// IDs of one scope share their first 16 bytes, and the records of one scope
// arrive in row and column order. Group by scope, then sort each group. The
// stable sort returns at once for a group that is already in order.
fn order<T>(items: &[T], digest: impl Fn(&T) -> &Digest) -> Vec<usize> {
    let mut scopes: BTreeMap<&[u8], Vec<usize>> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        scopes.entry(&digest(item)[..16]).or_default().push(i);
    }
    let mut positions = Vec::with_capacity(items.len());
    for mut group in scopes.into_values() {
        group.sort_by(|&a, &b| digest(&items[a]).cmp(digest(&items[b])));
        positions.append(&mut group);
    }
    positions
}
