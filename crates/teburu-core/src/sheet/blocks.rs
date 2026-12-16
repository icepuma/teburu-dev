//! Dense, sorted blocks of populated cells. Gaps cost no space. The tree
//! indexes inclusive lower bounds, which stay valid when a cell is removed.

use std::collections::BTreeMap;

use super::{BTREE_ENTRY_OVERHEAD, Cell, CellAddr};

type Entry = (CellAddr, Cell);
const BLOCK_LEN: usize = 128;

#[derive(Debug, Clone, Default)]
pub(super) struct CellBlocks {
    blocks: BTreeMap<CellAddr, Vec<Entry>>,
    len: usize,
}

impl CellBlocks {
    pub(super) const fn new() -> Self {
        Self {
            blocks: BTreeMap::new(),
            len: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn get(&self, addr: CellAddr) -> Option<&Cell> {
        let (_, block) = self.blocks.range(..=addr).next_back()?;
        let i = block.binary_search_by_key(&addr, |entry| entry.0).ok()?;
        Some(&block[i].1)
    }

    pub(super) fn insert(&mut self, addr: CellAddr, cell: Cell) -> Option<Cell> {
        let Some((_, block)) = self.blocks.range_mut(..=addr).next_back() else {
            // Cover the whole gap preceding the first block, including reverse inserts.
            let start = CellAddr::new(1, 1).unwrap_or(addr);
            self.blocks.insert(start, vec![(addr, cell)]);
            self.len += 1;
            return None;
        };

        // Row-major imports fill each block before starting the next one.
        let pos = if block.last().is_some_and(|entry| entry.0 < addr) {
            block.len()
        } else {
            match block.binary_search_by_key(&addr, |entry| entry.0) {
                Ok(i) => return Some(std::mem::replace(&mut block[i].1, cell)),
                Err(i) => i,
            }
        };
        if block.len() < BLOCK_LEN {
            block.insert(pos, (addr, cell));
        } else if pos == BLOCK_LEN {
            self.blocks.insert(addr, vec![(addr, cell)]);
        } else {
            // Limit the cost of an edit to one block, even on a large sheet.
            let mid = BLOCK_LEN / 2;
            let mut right = block.split_off(mid);
            if pos < mid {
                block.insert(pos, (addr, cell));
            } else {
                right.insert(pos - mid, (addr, cell));
            }
            self.blocks.insert(right[0].0, right);
        }
        self.len += 1;
        None
    }

    pub(super) fn remove(&mut self, addr: CellAddr) -> Option<Cell> {
        let (&start, block) = self.blocks.range_mut(..=addr).next_back()?;
        let i = block.binary_search_by_key(&addr, |entry| entry.0).ok()?;
        let (_, cell) = block.remove(i);
        if block.is_empty() {
            self.blocks.remove(&start);
        } else if block.len() <= block.capacity() / 4 {
            block.shrink_to_fit();
        }
        self.len -= 1;
        Some(cell)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (CellAddr, &Cell)> {
        self.blocks
            .values()
            .flatten()
            .map(|(addr, cell)| (*addr, cell))
    }

    pub(super) fn range(
        &self,
        start: CellAddr,
        end: CellAddr,
    ) -> impl Iterator<Item = (CellAddr, &Cell)> {
        let first = self
            .blocks
            .range(..=start)
            .next_back()
            .map_or(start, |(&key, _)| key);
        self.blocks.range(first..=end).flat_map(move |(_, block)| {
            let from = block.partition_point(|entry| entry.0 < start);
            let to = block.partition_point(|entry| entry.0 <= end);
            block[from..to].iter().map(|(addr, cell)| (*addr, cell))
        })
    }

    pub(super) fn storage_bytes(&self) -> usize {
        let overhead = size_of::<CellAddr>() + size_of::<Vec<Entry>>() + BTREE_ENTRY_OVERHEAD;
        self.blocks.values().fold(0usize, |total, block| {
            total
                .saturating_add(overhead)
                .saturating_add(block.capacity().saturating_mul(size_of::<Entry>()))
        })
    }
}

impl PartialEq for CellBlocks {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CellValue;

    fn addr(n: u32) -> CellAddr {
        CellAddr::new(n / 8 + 1, n % 8 + 1).expect("valid address")
    }

    fn value(n: u32) -> Cell {
        Cell::from_value(CellValue::Number(f64::from(n)))
    }

    #[test]
    fn ordered_import_packs_blocks_and_ignores_grid_gaps() {
        let mut cells = CellBlocks::new();
        for n in 0..1024 {
            cells.insert(addr(n), value(n));
        }
        assert_eq!(cells.blocks.len(), 1024 / BLOCK_LEN);
        assert!(cells.storage_bytes() < 1024 * (size_of::<Entry>() + 2));
        let mut reverse = CellBlocks::new();
        for n in (0..1024).rev() {
            reverse.insert(addr(n), value(n));
        }
        assert_eq!(cells, reverse);
        // Empty the first and an interior block, then restore both in reverse.
        for n in (0..128).chain(384..512) {
            assert_eq!(cells.remove(addr(n)), Some(value(n)));
            assert_eq!(cells.get(addr(n)), None);
        }
        assert_eq!(cells.range(addr(0), addr(128)).count(), 1);
        for n in (0..128).chain(384..512).rev() {
            cells.insert(addr(n), value(n));
        }
        assert_eq!(cells, reverse);
    }

    #[test]
    fn mixed_edits_and_range_scans_match_ordered_map() {
        let mut reference = BTreeMap::new();
        let mut cells = CellBlocks::new();
        for n in 0..12000 {
            let key = addr((n * 313) % 2053);
            if n % 5 == 0 {
                assert_eq!(cells.remove(key), reference.remove(&key));
            } else {
                assert_eq!(cells.insert(key, value(n)), reference.insert(key, value(n)));
            }
            assert_eq!(cells.get(key), reference.get(&key));
            assert_eq!(cells.len(), reference.len());
            if n % 97 == 0 {
                let end = addr(key.row() * 8 + 270);
                assert!(
                    cells
                        .range(key, end)
                        .eq(reference.range(key..=end).map(|(&a, c)| (a, c)))
                );
            }
        }
        assert!(cells.iter().eq(reference.iter().map(|(&a, c)| (a, c))));
    }
}
