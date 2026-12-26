//! Imported scalar columns. Each band covers 256 rows. Rank in a presence
//! bitmap maps a row to its packed value. Edits move to the ordinary store.

mod numbers;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use super::{BTREE_ENTRY_OVERHEAD, Cell, CellAddr, CellValue, SheetData};
use numbers::Numbers;

const ROWS: u32 = 256;
// Longer shared text stays in the dictionary, even in a short column.
const MAX_COPIED_TEXT: usize = 256;

/// Workbook-wide shared text. Repeated references borrow the same unstyled cell.
#[derive(Clone, Debug, Default)]
pub struct SharedText(Arc<Vec<Cell>>);

impl SharedText {
    /// Builds a dictionary in source index order, including empty strings.
    #[must_use]
    pub fn new(strings: Vec<String>) -> Self {
        Self(Arc::new(
            strings
                .into_iter()
                .map(|s| Cell::from_value(CellValue::Text(s)))
                .collect(),
        ))
    }

    /// Returns the text at a source index.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&str> {
        self.0.get(index)?.value()?.as_text()
    }

    /// Returns the number of source entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns true for an empty table.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
struct Mask([u64; 4]);

impl Mask {
    fn set(&mut self, row: u32) {
        self.0[(row / 64) as usize] |= 1u64 << (row % 64);
    }

    fn unset(&mut self, row: u32) {
        self.0[(row / 64) as usize] &= !(1u64 << (row % 64));
    }

    fn index(&self, row: u32) -> Option<usize> {
        let word = (row / 64) as usize;
        let bit = 1u64 << (row % 64);
        if self.0[word] & bit == 0 {
            return None;
        }
        Some(self.rank_before(row))
    }

    fn rank_before(&self, row: u32) -> usize {
        let word = (row / 64) as usize;
        let bit = 1u64 << (row % 64);
        let before = self.0[..word].iter().map(|b| b.count_ones()).sum::<u32>();
        (before + (self.0[word] & (bit - 1)).count_ones()) as usize
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Column {
    col: u32,
    numeric: Mask,
    numbers: Numbers,
    style: Option<u32>,
    cached: OnceLock<Box<[Cell]>>,
    strings: Mask,
    ids: Vec<u32>,
}

#[derive(Debug, Default)]
struct PendingColumn {
    column: Column,
    values: Vec<f64>,
}

pub(super) enum Entry<'a> {
    Stored(&'a Cell),
    Number(&'a Column, usize),
}

impl<'a> Entry<'a> {
    pub(super) fn reference(self) -> &'a Cell {
        match self {
            Self::Stored(cell) => cell,
            Self::Number(c, i) => &c.cached.get_or_init(|| {
                let count = c
                    .numeric
                    .0
                    .iter()
                    .map(|b| b.count_ones() as usize)
                    .sum::<usize>();
                (0..count)
                    .map(|i| number(c.numbers.get(i), c.style))
                    .collect()
            })[i],
        }
    }

    pub(super) fn view(self) -> Cow<'a, Cell> {
        match self {
            Self::Stored(cell) => Cow::Borrowed(cell),
            Self::Number(c, i) => Cow::Owned(number(c.numbers.get(i), c.style)),
        }
    }
}

fn number(value: f64, style: Option<u32>) -> Cell {
    let cell = Cell::from_value(CellValue::Number(value));
    if let Some(s) = style {
        cell.with_style_index(s)
    } else {
        cell
    }
}

impl Column {
    fn bits(&self) -> [u64; 4] {
        std::array::from_fn(|i| self.numeric.0[i] | self.strings.0[i])
    }

    fn entry<'a>(&'a self, row: u32, text: Option<&'a SharedText>) -> Option<Entry<'a>> {
        if let Some(i) = self.numeric.index(row) {
            return Some(Entry::Number(self, i));
        }
        let i = self.strings.index(row)?;
        Some(Entry::Stored(&text?.0[self.ids[i] as usize]))
    }

    fn remove(&mut self, row: u32, text: Option<&SharedText>) -> Option<Cell> {
        if let Some(index) = self.numeric.index(row) {
            self.cached.take();
            self.numeric.unset(row);
            return Some(number(self.numbers.remove(index), self.style));
        }
        let index = self.strings.index(row)?;
        let text = text?;
        self.strings.unset(row);
        Some(text.0[self.ids.remove(index) as usize].clone())
    }

    fn bytes(&self) -> usize {
        (self.ids.capacity() * size_of::<u32>())
            .saturating_add(self.numbers.bytes())
            .saturating_add(self.cached.get().map_or(0, |c| size_of_val(c.as_ref())))
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Columns {
    bands: Option<Arc<BTreeMap<u32, Arc<Vec<Column>>>>>,
    text: Option<SharedText>,
    len: usize,
}

enum BandEntries<'a> {
    Empty,
    Single {
        column: &'a Column,
        text: Option<&'a SharedText>,
        start: u32,
        words: [u64; 4],
        word_idx: usize,
        num_rank: usize,
        str_rank: usize,
    },
    Multi {
        columns: &'a [Column],
        text: Option<&'a SharedText>,
        start: u32,
        row: u32,
        last_row: u32,
        col_idx: usize,
    },
}

impl<'a> BandEntries<'a> {
    fn new(
        columns: &'a [Column],
        text: Option<&'a SharedText>,
        start: u32,
        first_row: u32,
        last_row: u32,
    ) -> Self {
        if columns.is_empty() || first_row > last_row {
            return Self::Empty;
        }
        if let [column] = columns {
            let lo = first_row - start;
            let hi = last_row - start;
            let bits = column.bits();
            let mut words = [0u64; 4];
            for (w, slot) in words.iter_mut().enumerate() {
                let w_lo = w as u32 * 64;
                let w_hi = w_lo + 63;
                if hi < w_lo || lo > w_hi {
                    continue;
                }
                let start_bit = lo.saturating_sub(w_lo);
                let end_bit = (hi - w_lo).min(63);
                let mask = (u64::MAX << start_bit) & (u64::MAX >> (63 - end_bit));
                *slot = bits[w] & mask;
            }
            return Self::Single {
                column,
                text,
                start,
                words,
                word_idx: 0,
                num_rank: column.numeric.rank_before(lo),
                str_rank: column.strings.rank_before(lo),
            };
        }
        Self::Multi {
            columns,
            text,
            start,
            row: first_row,
            last_row,
            col_idx: 0,
        }
    }
}

impl<'a> Iterator for BandEntries<'a> {
    type Item = (CellAddr, Entry<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Empty => None,
            Self::Single {
                column,
                text,
                start,
                words,
                word_idx,
                num_rank,
                str_rank,
            } => {
                while *word_idx < 4 {
                    let word = words[*word_idx];
                    if word == 0 {
                        *word_idx += 1;
                        continue;
                    }
                    let bit_idx = word.trailing_zeros();
                    let bit = 1u64 << bit_idx;
                    words[*word_idx] = word & (word - 1);
                    let offset = *word_idx as u32 * 64 + bit_idx;
                    let in_num = column.numeric.0[*word_idx] & bit != 0;
                    let in_str = column.strings.0[*word_idx] & bit != 0;
                    let entry = if in_num {
                        let idx = *num_rank;
                        *num_rank += 1;
                        if in_str {
                            *str_rank += 1;
                        }
                        Entry::Number(column, idx)
                    } else if in_str {
                        let idx = *str_rank;
                        *str_rank += 1;
                        let text = (*text)?;
                        Entry::Stored(&text.0[column.ids[idx] as usize])
                    } else {
                        continue;
                    };
                    let addr = CellAddr::new(*start + offset, column.col).ok()?;
                    return Some((addr, entry));
                }
                None
            }
            Self::Multi {
                columns,
                text,
                start,
                row,
                last_row,
                col_idx,
            } => {
                while *row <= *last_row {
                    while *col_idx < columns.len() {
                        let column = &columns[*col_idx];
                        *col_idx += 1;
                        if let Some(entry) = column.entry(*row - *start, *text)
                            && let Ok(addr) = CellAddr::new(*row, column.col)
                        {
                            return Some((addr, entry));
                        }
                    }
                    *row += 1;
                    *col_idx = 0;
                }
                None
            }
        }
    }
}

impl Columns {
    pub(super) const fn new() -> Self {
        Self {
            bands: None,
            text: None,
            len: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn get(&self, addr: CellAddr) -> Option<Entry<'_>> {
        let row = addr.row() - 1;
        let band = self.bands.as_ref()?.get(&(row / ROWS))?;
        let column = &band[band.binary_search_by_key(&addr.col(), |c| c.col).ok()?];
        column.entry(row % ROWS, self.text.as_ref())
    }

    pub(super) fn remove(&mut self, addr: CellAddr) -> Option<Cell> {
        let row = addr.row() - 1;
        let band_key = row / ROWS;
        let row_in_band = row % ROWS;
        // Probe read-only first so misses never trigger copy-on-write cloning.
        let i = {
            let band = self.bands.as_ref()?.get(&band_key)?;
            let i = band.binary_search_by_key(&addr.col(), |c| c.col).ok()?;
            band[i].entry(row_in_band, self.text.as_ref())?;
            i
        };
        let bands = Arc::make_mut(self.bands.as_mut()?);
        let band = Arc::make_mut(bands.get_mut(&band_key)?);
        let cell = band[i].remove(row_in_band, self.text.as_ref())?;
        self.len -= 1;
        if band[i].bits() == [0; 4] {
            band.remove(i);
            if band.is_empty() {
                bands.remove(&band_key);
                if bands.is_empty() {
                    self.bands = None;
                }
            }
            if self.len == 0 {
                self.text = None;
            }
        }
        Some(cell)
    }

    // Only scan rows and columns in occupied bands. Keep references lazy for address-only scans.
    pub(super) fn entries(
        &self,
        first_row: u32,
        last_row: u32,
        first_col: u32,
        last_col: u32,
    ) -> impl Iterator<Item = (CellAddr, Entry<'_>)> {
        let empty = first_row > last_row || first_col > last_col;
        let band_start = (first_row.saturating_sub(1)) / ROWS;
        let band_end = (last_row.saturating_sub(1)) / ROWS;
        let bands = (!empty).then_some(self.bands.as_ref()).flatten();
        bands
            .into_iter()
            .flat_map(move |map| map.range(band_start..=band_end))
            .flat_map(move |(&band, columns)| {
                let start = band * ROWS + 1;
                let col_start = columns.partition_point(|c| c.col < first_col);
                let col_end =
                    col_start + columns[col_start..].partition_point(|c| c.col <= last_col);
                let sliced = &columns[col_start..col_end];
                BandEntries::new(
                    sliced,
                    self.text.as_ref(),
                    start,
                    first_row.max(start),
                    last_row.min(start + ROWS - 1),
                )
            })
    }

    pub(super) fn extremes(&self) -> impl Iterator<Item = CellAddr> + '_ {
        self.bands
            .iter()
            .flat_map(|map| map.iter())
            .flat_map(|(&band, columns)| {
                columns.iter().flat_map(move |c| {
                    let base = band * ROWS + 1;
                    let bits = c.bits();
                    let first = bits.iter().position(|&b| b != 0);
                    let last = bits.iter().rposition(|&b| b != 0);
                    [
                        first.map(|i| i as u32 * 64 + bits[i].trailing_zeros()),
                        last.map(|i| i as u32 * 64 + 63 - bits[i].leading_zeros()),
                    ]
                    .into_iter()
                    .flatten()
                    .filter_map(move |offset| CellAddr::new(base + offset, c.col).ok())
                })
            })
    }

    pub(super) fn bytes(&self) -> usize {
        let mut bytes = 0usize;
        if let Some(text) = &self.text {
            bytes = text.0.capacity() * size_of::<Cell>();
            for cell in text.0.iter() {
                bytes = bytes.saturating_add(cell.heap_bytes());
            }
        }
        if let Some(map) = self.bands.as_ref() {
            for band in map.values() {
                bytes = bytes
                    .saturating_add(
                        BTREE_ENTRY_OVERHEAD
                            + size_of::<(u32, Arc<Vec<Column>>)>()
                            + size_of::<Vec<Column>>(),
                    )
                    .saturating_add(band.capacity() * size_of::<Column>());
                for c in band.iter() {
                    bytes = bytes.saturating_add(c.bytes());
                }
            }
        }
        bytes
    }
}

/// Single-pass builder for strictly increasing row-major worksheet data.
/// Only the current band needs a mutable column index.
#[derive(Debug)]
pub struct SheetDataBuilder {
    data: SheetData,
    text: SharedText,
    last: Option<CellAddr>,
    active: Vec<Option<Box<PendingColumn>>>,
    used: Vec<usize>,
}

impl SheetDataBuilder {
    /// Starts an empty worksheet with a shared dictionary.
    #[must_use]
    pub fn new(text: SharedText) -> Self {
        Self {
            data: SheetData::new(),
            text,
            last: None,
            active: Vec::new(),
            used: Vec::new(),
        }
    }

    /// Returns the count including unfinished columns.
    #[must_use]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns true if there are no cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Records explicit row visibility.
    pub fn set_row_hidden(&mut self, row: crate::RowRef, hidden: bool) {
        self.data.set_row_hidden(row, hidden);
    }

    fn advance(&mut self, addr: CellAddr) -> bool {
        if let Some(last) = self.last {
            if addr <= last {
                return false;
            }
            if (addr.row() - 1) / ROWS != (last.row() - 1) / ROWS {
                self.flush(last);
            }
        }
        self.last = Some(addr);
        self.data.expand_bounds(addr);
        true
    }

    fn column(&mut self, addr: CellAddr) -> &mut PendingColumn {
        let col = addr.col() as usize;
        if col >= self.active.len() {
            self.active.resize_with(col + 1, || None);
        }
        self.active[col].get_or_insert_with(|| {
            self.used.push(col);
            Box::new(PendingColumn {
                column: Column {
                    col: addr.col(),
                    ..Column::default()
                },
                values: Vec::new(),
            })
        })
    }

    /// Appends a number. Returns false for an out-of-order address or non-finite value.
    #[must_use]
    pub fn push_number(&mut self, addr: CellAddr, value: f64, style: Option<u32>) -> bool {
        if !value.is_finite() || !self.advance(addr) {
            return false;
        }
        let PendingColumn { column, values } = self.column(addr);
        if values.is_empty() {
            column.style = style;
        }
        if style == column.style {
            values.push(value);
            column.numeric.set((addr.row() - 1) % ROWS);
            self.data.columns.len += 1;
        } else {
            self.data.cells.insert(addr, number(value, style));
        }
        true
    }

    /// Appends unstyled shared text. Returns false for an invalid index or address order.
    #[must_use]
    pub fn push_shared(&mut self, addr: CellAddr, id: u32, guide: Option<Arc<str>>) -> bool {
        if id as usize >= self.text.len() || !self.advance(addr) {
            return false;
        }
        let column = &mut self.column(addr).column;
        column.ids.push(id);
        column.strings.set((addr.row() - 1) % ROWS);
        self.data.columns.len += 1;
        if let Some(guide) = guide {
            self.data.phonetics.insert(addr, guide);
        }
        true
    }

    /// Appends an ordinary cell. Returns false for a blank, invalid guide or address order.
    #[must_use]
    pub fn push(&mut self, addr: CellAddr, cell: Cell, guide: Option<Arc<str>>) -> bool {
        if cell.is_blank_storage()
            || (guide.is_some() && !matches!(cell.value(), Some(CellValue::Text(_))))
            || !self.advance(addr)
        {
            return false;
        }
        self.data.cells.insert(addr, cell);
        if let Some(guide) = guide {
            self.data.phonetics.insert(addr, guide);
        }
        true
    }

    fn flush(&mut self, last: CellAddr) {
        let band = (last.row() - 1) / ROWS;
        self.used.sort_unstable();
        let mut columns = Vec::new();
        for col in self.used.drain(..) {
            let Some(pending) = self.active[col].take() else {
                continue;
            };
            let PendingColumn { mut column, values } = *pending;
            let count = column.ids.len() + values.len();
            let long_text = column.ids.iter().any(|&id| {
                self.text
                    .get(id as usize)
                    .is_some_and(|text| text.len() > MAX_COPIED_TEXT)
            });
            if count < 8 && !long_text {
                column.numbers = Numbers::Raw(values);
                // A separate bitmap and vectors would cost more than sparse entries.
                for (i, &bits) in column.bits().iter().enumerate() {
                    let mut word = bits;
                    while word != 0 {
                        let row = i as u32 * 64 + word.trailing_zeros();
                        if let Ok(addr) = CellAddr::new(band * ROWS + row + 1, column.col)
                            && let Some(entry) = column.entry(row, Some(&self.text))
                        {
                            self.data.cells.insert(addr, entry.view().into_owned());
                            self.data.columns.len -= 1;
                        }
                        word &= word - 1;
                    }
                }
            } else {
                column.numbers = Numbers::encode(values);
                column.ids.shrink_to_fit();
                if !column.ids.is_empty() && self.data.columns.text.is_none() {
                    self.data.columns.text = Some(self.text.clone());
                }
                columns.push(column);
            }
        }
        if !columns.is_empty() {
            columns.shrink_to_fit();
            let bands = Arc::make_mut(self.data.columns.bands.get_or_insert_with(Default::default));
            bands.insert(band, Arc::new(columns));
        }
    }

    /// Seals the last band and returns an editable worksheet.
    #[must_use]
    pub fn finish(mut self) -> SheetData {
        if let Some(last) = self.last {
            self.flush(last);
        }
        self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_COLS, MAX_ROWS, RangeRef};

    fn addr(row: u32, col: u32) -> CellAddr {
        CellAddr::new(row, col).expect("test address")
    }

    #[test]
    fn mixed_columns_match_sparse_storage_before_and_after_edits() {
        let text = SharedText::new(vec!["same".into(), String::new()]);
        let mut builder = SheetDataBuilder::new(text.clone());
        let mut sparse = SheetData::new();
        for r in (1..=513).chain(MAX_ROWS - 9..=MAX_ROWS) {
            let a = addr(r, 1);
            if r % 3 == 0 {
                let id = r % 2;
                assert!(builder.push_shared(a, id, None));
                sparse.set_value(a, CellValue::text(text.get(id as usize).unwrap()));
            } else if r % 7 != 0 {
                let style = if r % 17 == 0 { Some(0) } else { Some(u32::MAX) };
                let n = f64::from(r);
                assert!(builder.push_number(a, n, style));
                sparse.insert(a, number(n, style));
            }
            let b = addr(r, 2);
            assert!(builder.push_shared(b, 0, Some(Arc::from("guide"))));
            sparse.set_value(b, CellValue::text("same"));
            assert!(sparse.set_phonetic(b, Arc::from("guide")));
            let c = addr(r, 3);
            let cell = Cell::from_formula(crate::Formula::normal("A1")).with_metadata_cm(0);
            assert!(builder.push(c, cell.clone(), None));
            sparse.insert(c, cell);
        }
        let edge = addr(MAX_ROWS, MAX_COLS);
        assert!(builder.push_number(edge, 1.0, None));
        sparse.set_value(edge, CellValue::Number(1.0));
        let mut data = builder.finish();
        let initial = data.memory_estimate_bytes();
        data.validate().unwrap();
        assert_eq!(data, sparse);
        assert!(data.keys().eq(sparse.keys()));
        assert!(data.contains_key(addr(1, 1)));
        assert_eq!(data.memory_estimate_bytes(), initial);
        assert!(std::ptr::eq(
            data.get(addr(1, 2)).unwrap(),
            data.get(addr(2, 2)).unwrap()
        ));
        let inverted = RangeRef::Cells {
            start: crate::CellRef::new(addr(300, 2)),
            end: crate::CellRef::new(addr(60, 1)),
        };
        assert_eq!(data.keys_range(inverted).count(), 0);
        let mixed = RangeRef::parse_a1("A60:B300").unwrap();
        assert!(
            data.keys_range(mixed)
                .eq(sparse.iter_range(mixed).map(|(a, _)| a))
        );
        for ((addr, cell), (expected_addr, expected)) in
            data.iter_range_compact(mixed).zip(sparse.iter_range(mixed))
        {
            assert_eq!(addr, expected_addr);
            assert_eq!(cell.as_ref(), expected);
            assert_eq!(data.get_compact(addr).as_deref(), Some(expected));
        }
        assert!(data.get_compact(addr(7, 1)).is_none());
        let range = RangeRef::parse_a1("B60:C300").unwrap();
        assert!(data.iter_range(range).eq(sparse.iter_range(range)));
        assert_eq!(data.memory_estimate_bytes(), initial);
        assert!(data.iter().eq(sparse.iter()));
        assert!(data.memory_estimate_bytes() > initial);
        let before = data.clone();
        for r in (1..=256).chain([511, 513, MAX_ROWS]) {
            for col in 1..=3 {
                let a = addr(r, col);
                assert_eq!(data.remove(a), sparse.remove(a));
                assert_eq!(data.bounds(), sparse.bounds());
            }
        }
        for r in 245..=325 {
            let a = addr(r, 2);
            assert_eq!(
                data.insert(a, number(2., None)),
                sparse.insert(a, number(2., None))
            );
            assert_eq!(data.phonetic(a), None);
        }
        assert_eq!(data.remove(edge), sparse.remove(edge));
        assert_eq!(data, sparse);
        assert!(data.iter().eq(sparse.iter()));
        data.validate().unwrap();
        data.clear();
        assert!(data.is_empty());
        assert_eq!(before.phonetic(addr(1, 2)), Some("guide"));
    }

    #[test]
    fn dictionary_and_constant_reads_survive_edits_and_cache_invalidation() {
        let mut builder = SheetDataBuilder::new(SharedText::default());
        for row in 1..=256 {
            let value = if row % 2 == 0 { -0.0 } else { 0.1 };
            assert!(builder.push_number(addr(row, 1), value, Some(0)));
            assert!(builder.push_number(addr(row, 2), 3.5, None));
        }
        let mut data = builder.finish();
        let original = data.clone();
        assert_eq!(data.get(addr(256, 1)).unwrap().style_index(), Some(0));
        assert_eq!(data.get(addr(256, 2)), Some(&number(3.5, None)));
        for col in 1..=2 {
            assert_eq!(
                data.remove(addr(127, col)).as_ref(),
                original.get(addr(127, col))
            );
            assert_eq!(
                data.set_value(addr(128, col), CellValue::Number(12.))
                    .as_ref(),
                original.get(addr(128, col))
            );
        }
        for row in [126, 130, 256] {
            let cell = data.get(addr(row, 1)).unwrap();
            assert_eq!(
                cell.value().unwrap().as_number().unwrap().to_bits(),
                (-0.0f64).to_bits()
            );
            assert_eq!(data.get(addr(row, 2)), Some(&number(3.5, None)));
        }
        assert_eq!(data.get(addr(129, 1)), Some(&number(0.1, Some(0))));
        assert_eq!(data.iter_compact().count(), 510);
        data.validate().unwrap();
    }

    #[test]
    fn short_columns_share_long_text() {
        let long = "x".repeat(1 << 20);
        let mut builder = SheetDataBuilder::new(SharedText::new(vec![long.clone(), "ab".into()]));
        for row in 1..=7 {
            assert!(builder.push_shared(addr(row, 1), 0, None));
            assert!(builder.push_number(addr(row, 2), 1., None));
            assert!(builder.push_shared(addr(row, 3), 1, None));
        }
        let mut data = builder.finish();
        assert!(data.memory_estimate_bytes() < 2 << 20);
        for row in 1..=7 {
            let text = data.get(addr(row, 1)).and_then(Cell::value);
            assert_eq!(text, Some(&CellValue::text(long.as_str())));
        }
        assert_eq!(data.iter().count(), 21);
        assert!(data.remove(addr(3, 1)).is_some());
        data.validate().unwrap();
    }

    #[test]
    fn builder_rejects_bad_input_without_advancing() {
        let mut builder = SheetDataBuilder::new(SharedText::default());
        let a = addr(8, 3);
        assert!(!builder.push_shared(a, 0, None));
        assert!(!builder.push_number(a, f64::INFINITY, None));
        assert!(builder.is_empty());
        assert!(builder.push_number(a, 42., None));
        assert!(!builder.push_number(a, 43., None));
        assert!(!builder.push_number(addr(1, 1), 44., None));
        assert_eq!(builder.len(), 1);
        assert_eq!(builder.finish().get(a), Some(&number(42., None)));
    }

    #[test]
    fn narrow_column_and_inverted_ranges_match_sparse_storage() {
        let mut builder = SheetDataBuilder::new(SharedText::default());
        let mut sparse = SheetData::new();
        for row in 1..=520 {
            for col in [1u32, 3, 6, 9, 12] {
                let a = addr(row, col);
                let value = f64::from(row * 100 + col);
                assert!(builder.push_number(a, value, None));
                sparse.set_value(a, CellValue::Number(value));
            }
        }
        let data = builder.finish();
        for spec in ["A1:A520", "F10:F500", "C250:F260", "L1:L520", "G1:H520"] {
            let range = RangeRef::parse_a1(spec).expect("range");
            let packed_rows: Vec<_> = data
                .iter_range_compact(range)
                .map(|(a, c)| (a, c.into_owned()))
                .collect();
            let sparse_rows: Vec<_> = sparse
                .iter_range(range)
                .map(|(a, c)| (a, c.clone()))
                .collect();
            assert_eq!(packed_rows, sparse_rows, "mismatch for {spec}");
            assert!(data.keys_range(range).eq(sparse.keys_range(range)));
        }
        // Inverted column bounds with ordered rows must be empty without panicking.
        let inverted_cols = RangeRef::Cells {
            start: crate::CellRef::new(addr(10, 9)),
            end: crate::CellRef::new(addr(20, 3)),
        };
        assert_eq!(data.iter_range_compact(inverted_cols).count(), 0);
        assert_eq!(data.columns.entries(10, 20, 9, 3).count(), 0);
    }

    #[test]
    fn cow_miss_remove_preserves_outer_arc_and_edit_shares_untouched_bands() {
        let mut builder = SheetDataBuilder::new(SharedText::default());
        for row in 1..=512 {
            assert!(builder.push_number(addr(row, 1), f64::from(row), None));
        }
        let original = builder.finish();
        let mut cloned = original.clone();
        // Misses on empty cells must not detach the outer bands Arc.
        assert_eq!(cloned.remove(addr(1, 5)), None);
        assert_eq!(cloned.insert(addr(1, 5), number(99.0, None)), None);
        assert!(Arc::ptr_eq(
            original.columns.bands.as_ref().expect("orig bands"),
            cloned.columns.bands.as_ref().expect("cloned bands")
        ));
        // Editing a cell in band 0 detaches band 0 only; band 1 stays shared.
        assert_eq!(cloned.remove(addr(10, 1)), Some(number(10.0, None)));
        let orig_bands = original.columns.bands.as_ref().expect("orig bands");
        let edit_bands = cloned.columns.bands.as_ref().expect("edit bands");
        assert!(!Arc::ptr_eq(orig_bands, edit_bands));
        assert!(!Arc::ptr_eq(&orig_bands[&0], &edit_bands[&0]));
        assert!(Arc::ptr_eq(&orig_bands[&1], &edit_bands[&1]));
    }
}
