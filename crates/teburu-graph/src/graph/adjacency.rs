//! Compressed sparse row adjacency. Each node owns one contiguous slice of
//! edge positions. Empty and single-edge rows require no separate allocation.
use super::{Edge, Node, NodeId, Positions};

#[derive(Debug)]
pub(crate) struct Adjacency {
    offsets: Vec<usize>,
    positions: Vec<usize>,
}

fn find_with_hint(
    index: &Positions,
    nodes: &[Node],
    id: &NodeId,
    hint: &mut Option<usize>,
) -> Option<usize> {
    if let Some(pos) = *hint {
        if nodes.get(pos).is_some_and(|node| node.id == *id) {
            return Some(pos);
        }
        if nodes.get(pos + 1).is_some_and(|node| node.id == *id) {
            *hint = Some(pos + 1);
            return Some(pos + 1);
        }
    }
    let found = index.find(nodes, id);
    if found.is_some() {
        *hint = found;
    }
    found
}

impl Adjacency {
    pub(super) fn build(index: &Positions, nodes: &[Node], edges: &[Edge]) -> (Self, Self) {
        let mut from_hint = None;
        let mut to_hint = None;
        let endpoints: Vec<_> = edges
            .iter()
            .map(|edge| {
                let from = find_with_hint(index, nodes, &edge.from, &mut from_hint);
                let to = find_with_hint(index, nodes, &edge.to, &mut to_hint);
                from.zip(to)
            })
            .collect();
        Self::from_positions(
            nodes.len(),
            edges.len(),
            |i| endpoints[i],
            |i| {
                let edge = &edges[i];
                (endpoints[i].map(|p| p.0), edge.kind, edge.ordinal, i)
            },
            0..nodes.len(),
        )
    }

    pub(crate) fn from_positions<K: Ord>(
        count: usize,
        edge_count: usize,
        endpoints: impl Fn(usize) -> Option<(usize, usize)>,
        key: impl Fn(usize) -> K,
        order: impl DoubleEndedIterator<Item = usize>,
    ) -> (Self, Self) {
        let mut incoming = vec![0; count + 1];
        let mut outgoing = vec![0; count + 1];
        for i in 0..edge_count {
            if let Some((source, target)) = endpoints(i) {
                incoming[target + 1] += 1;
                outgoing[source + 1] += 1;
            }
        }
        let mut incoming = Self::allocate(incoming);
        let mut outgoing = Self::allocate(outgoing);
        for position in 0..edge_count {
            if let Some((_, target)) = endpoints(position) {
                incoming.insert(target, position);
            }
        }
        // Insert backwards in target ID order. Both directions use the same
        // tie breakers for edges between the same endpoints.
        for target in order.rev() {
            let row =
                &mut incoming.positions[incoming.offsets[target]..incoming.offsets[target + 1]];
            row.sort_unstable_by_key(|&position| key(position));
            for &position in row.iter().rev() {
                if let Some((source, _)) = endpoints(position) {
                    outgoing.insert(source, position);
                }
            }
        }
        (outgoing, incoming)
    }

    fn allocate(mut offsets: Vec<usize>) -> Self {
        // Start each cursor at the end of its row. Inserting backwards
        // leaves the final row starts and the total length as a sentinel.
        let mut total = 0;
        for i in 1..offsets.len() {
            total += offsets[i];
            offsets[i - 1] = total;
        }
        if let Some(last) = offsets.last_mut() {
            *last = total;
        }
        Self {
            offsets,
            positions: vec![0; total],
        }
    }

    fn insert(&mut self, row: usize, position: usize) {
        self.offsets[row] -= 1;
        self.positions[self.offsets[row]] = position;
    }

    pub(crate) fn get(&self, index: usize) -> Option<&[usize]> {
        let start = *self.offsets.get(index)?;
        let end = *self.offsets.get(index + 1)?;
        self.positions.get(start..end)
    }

    pub(super) fn storage_len(&self) -> usize {
        self.positions.len() + self.offsets.len()
    }
}

impl std::ops::Index<usize> for Adjacency {
    type Output = [usize];
    fn index(&self, index: usize) -> &[usize] {
        &self.positions[self.offsets[index]..self.offsets[index + 1]]
    }
}
