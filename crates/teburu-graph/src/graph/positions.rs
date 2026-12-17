//! Prefix directory for ID-sorted nodes. Equal prefixes stay in one slice.
//! Always compare the complete ID, including when a slice has only one item.
use super::{Node, NodeId};

#[derive(Debug)]
pub(super) struct Positions {
    offsets: Vec<usize>,
    digits: usize,
}

impl Positions {
    pub(super) fn build(nodes: &[Node]) -> Self {
        let mut digits = 0;
        let mut buckets = 1;
        while buckets * 4 < nodes.len() && digits < 5 {
            buckets *= 16;
            digits += 1;
        }
        let mut offsets = Vec::with_capacity(buckets + 1);
        for (i, node) in nodes.iter().enumerate() {
            let b = prefix(&node.id, digits);
            if b >= offsets.len() {
                offsets.resize(b + 1, i);
            }
        }
        offsets.resize(buckets + 1, nodes.len());
        Self { offsets, digits }
    }

    pub(super) fn find(&self, nodes: &[Node], id: &NodeId) -> Option<usize> {
        let b = prefix(id, self.digits);
        let start = self.offsets[b];
        let end = self.offsets[b + 1];
        nodes[start..end]
            .binary_search_by(|node| node.id.cmp(id))
            .ok()
            .map(|pos| pos + start)
    }

    pub(super) fn bytes(&self) -> usize {
        self.offsets.len() * size_of::<usize>()
    }
}

// NodeId constructors enforce the lowercase hexadecimal representation.
fn prefix(id: &NodeId, digits: usize) -> usize {
    let mut value = 0;
    for &byte in &id.as_str().as_bytes()[NodeId::PREFIX.len()..][..digits] {
        let nibble = if byte.is_ascii_digit() {
            byte - b'0'
        } else {
            byte - b'a' + 10
        };
        value = value * 16 + usize::from(nibble);
    }
    value
}
