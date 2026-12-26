//! Scope-prefix directory for ID-sorted nodes. Equal 16-byte prefixes stay in
//! one contiguous slice. Always compare the complete ID, including when a slice
//! has only one item.
use super::{Node, NodeId};

#[derive(Debug)]
pub(super) struct Positions {
    scopes: Vec<([u8; 16], usize, usize)>,
}

impl Positions {
    pub(super) fn build(nodes: &[Node]) -> Self {
        let mut scopes = Vec::new();
        let mut start = 0usize;
        while start < nodes.len() {
            let prefix = scope_prefix(&nodes[start].id);
            let mut end = start + 1;
            while end < nodes.len() && scope_prefix(&nodes[end].id) == prefix {
                end += 1;
            }
            scopes.push((prefix, start, end));
            start = end;
        }
        Self { scopes }
    }

    pub(super) fn find(&self, nodes: &[Node], id: &NodeId) -> Option<usize> {
        let prefix = scope_prefix(id);
        let idx = self
            .scopes
            .binary_search_by_key(&prefix, |&(key, _, _)| key)
            .ok()?;
        let (_, start, end) = self.scopes[idx];
        if end - start == 1 {
            return (nodes[start].id == *id).then_some(start);
        }
        nodes[start..end]
            .binary_search_by(|node| node.id.cmp(id))
            .ok()
            .map(|pos| pos + start)
    }

    pub(super) fn bytes(&self) -> usize {
        self.scopes.capacity() * size_of::<([u8; 16], usize, usize)>()
    }
}

fn scope_prefix(id: &NodeId) -> [u8; 16] {
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&id.digest()[..16]);
    prefix
}
