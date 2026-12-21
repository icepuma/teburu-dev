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

// The first `digits` hexadecimal digits of the digest, as a number.
fn prefix(id: &NodeId, digits: usize) -> usize {
    (0..digits).fold(0, |value, digit| {
        let byte = id.digest()[digit / 2];
        let nibble = if digit % 2 == 0 {
            byte >> 4
        } else {
            byte & 0x0f
        };
        value * 16 + usize::from(nibble)
    })
}
