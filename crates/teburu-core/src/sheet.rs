//! Sheets, sparse cell storage, cells, and formula metadata.
//!
//! [`SheetData`] stores only non-empty (or styled) cells in a deterministic
//! combination of scalar columns and sorted sparse blocks. Iteration order is therefore
//! stable across platforms and independent of insertion order, and bounding-box
//! tracking is maintained incrementally.
//!
//! [`Cell`] holds either a scalar [`CellValue`] or a [`Formula`] (raw text,
//! [`FormulaKind`] metadata, and an optional cached value). Empty value cells are
//! not stored; inserting a blank cell removes any existing entry.
//!
//! Formula text is preserved verbatim. Parsed ASTs live in `teburu-formula` and
//! are intentionally not stored here.

mod blocks;
mod columns;
mod formula;

pub use formula::{Formula, FormulaKind};

use columns::{Columns, Entry};
pub use columns::{SharedText, SheetDataBuilder};

use blocks::CellBlocks;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use crate::address::{AddressError, CellAddr, CellRef, RangeRef, SheetName, SheetNameError};
use crate::ids::SheetId;
use crate::value::CellValue;

/// Estimated per-entry overhead of a [`BTreeMap`] node (metadata + pointers).
const BTREE_ENTRY_OVERHEAD: usize = 48;

/// Kind of a worksheet-like sheet in a workbook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum SheetKind {
    /// Standard worksheet (`<worksheet>`).
    #[default]
    Worksheet,
    /// Chart sheet (`<chartsheet>`).
    ChartSheet,
    /// Dialog sheet (`<dialogsheet>`).
    DialogSheet,
    /// Excel 4.0 macro sheet (`<macrosheet>`).
    MacroSheet,
}

impl SheetKind {
    /// Returns the stable lowercase identifier for this kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Worksheet => "worksheet",
            Self::ChartSheet => "chart_sheet",
            Self::DialogSheet => "dialog_sheet",
            Self::MacroSheet => "macro_sheet",
        }
    }

    /// Returns whether this kind is a standard calculation worksheet.
    #[must_use]
    pub const fn is_worksheet(self) -> bool {
        matches!(self, Self::Worksheet)
    }
}

impl fmt::Display for SheetKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Visibility state of a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum SheetVisibility {
    /// Visible in the workbook tab bar.
    #[default]
    Visible,
    /// Hidden via the normal Excel hide command.
    Hidden,
    /// Hidden and not shown in the Excel unhide UI (`veryHidden`).
    VeryHidden,
}

impl SheetVisibility {
    /// Returns the stable lowercase identifier for this visibility state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::VeryHidden => "very_hidden",
        }
    }

    /// Returns whether the sheet is visible.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        matches!(self, Self::Visible)
    }
}

impl fmt::Display for SheetVisibility {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Content held by a [`Cell`].
#[derive(Debug, Clone, PartialEq)]
pub enum CellContent {
    /// Scalar value (constant or previously computed value).
    Value(CellValue),
    /// Formula with raw text and metadata (boxed to keep value cells compact).
    Formula(Box<Formula>),
}

impl CellContent {
    /// Returns the value for a value cell or the cached value for a formula cell.
    #[must_use]
    pub const fn cached_value(&self) -> Option<&CellValue> {
        match self {
            Self::Value(value) => Some(value),
            Self::Formula(formula) => formula.cached_value(),
        }
    }

    /// Returns whether this content is a scalar value.
    #[must_use]
    pub const fn is_value(&self) -> bool {
        matches!(self, Self::Value(_))
    }

    /// Returns whether this content is a formula.
    #[must_use]
    pub const fn is_formula(&self) -> bool {
        matches!(self, Self::Formula(_))
    }
}

/// A stored, non-blank cell with optional style and cell-metadata indexes.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    content: CellContent,
    // Group the presence flags to avoid padding each optional u32 separately.
    // Every index, including zero and u32::MAX, is a valid stored value.
    style_index: u32,
    metadata_cm: u32,
    metadata_vm: u32,
    has_style: bool,
    has_cm: bool,
    has_vm: bool,
}

impl Cell {
    /// Creates a cell from explicit content.
    #[must_use]
    pub fn new(content: CellContent) -> Self {
        Self {
            content,
            style_index: 0,
            metadata_cm: 0,
            metadata_vm: 0,
            has_style: false,
            has_cm: false,
            has_vm: false,
        }
    }

    /// Creates a scalar value cell.
    #[must_use]
    pub fn from_value(value: CellValue) -> Self {
        Self::new(CellContent::Value(value))
    }

    /// Creates a formula cell.
    #[must_use]
    pub fn from_formula(formula: Formula) -> Self {
        Self::new(CellContent::Formula(Box::new(formula)))
    }

    /// Sets the workbook style index (`s` attribute) on this cell.
    #[must_use]
    pub const fn with_style_index(mut self, style_index: u32) -> Self {
        self.style_index = style_index;
        self.has_style = true;
        self
    }

    /// Sets the metadata index (`cm` attribute) on this cell.
    #[must_use]
    pub const fn with_metadata_cm(mut self, metadata_cm: u32) -> Self {
        self.metadata_cm = metadata_cm;
        self.has_cm = true;
        self
    }

    /// Sets the value metadata index (`vm` attribute) on this cell.
    #[must_use]
    pub const fn with_metadata_vm(mut self, metadata_vm: u32) -> Self {
        self.metadata_vm = metadata_vm;
        self.has_vm = true;
        self
    }

    /// Returns the cell content.
    #[must_use]
    pub const fn content(&self) -> &CellContent {
        &self.content
    }

    /// Returns mutable access to the cell content.
    ///
    /// Callers must keep the cell non-blank (or remove it from [`SheetData`]
    /// when clearing) to preserve storage invariants.
    pub fn content_mut(&mut self) -> &mut CellContent {
        &mut self.content
    }

    /// Consumes the cell and returns its content.
    #[must_use]
    pub fn into_content(self) -> CellContent {
        self.content
    }

    /// Returns the scalar value if this is a value cell.
    #[must_use]
    pub const fn value(&self) -> Option<&CellValue> {
        match &self.content {
            CellContent::Value(value) => Some(value),
            CellContent::Formula(_) => None,
        }
    }

    /// Returns the formula if this is a formula cell.
    #[must_use]
    pub const fn formula(&self) -> Option<&Formula> {
        match &self.content {
            CellContent::Value(_) => None,
            CellContent::Formula(formula) => Some(formula),
        }
    }

    /// Returns mutable access to the formula if this is a formula cell.
    pub fn formula_mut(&mut self) -> Option<&mut Formula> {
        match &mut self.content {
            CellContent::Value(_) => None,
            CellContent::Formula(formula) => Some(formula),
        }
    }

    /// Returns the value or cached formula value.
    #[must_use]
    pub const fn cached_value(&self) -> Option<&CellValue> {
        self.content.cached_value()
    }

    /// Returns the style index, if any.
    #[must_use]
    pub const fn style_index(&self) -> Option<u32> {
        if self.has_style {
            Some(self.style_index)
        } else {
            None
        }
    }

    /// Returns the `cm` metadata index, if any.
    #[must_use]
    pub const fn metadata_cm(&self) -> Option<u32> {
        if self.has_cm {
            Some(self.metadata_cm)
        } else {
            None
        }
    }

    /// Returns the `vm` metadata index, if any.
    #[must_use]
    pub const fn metadata_vm(&self) -> Option<u32> {
        if self.has_vm {
            Some(self.metadata_vm)
        } else {
            None
        }
    }

    /// Returns whether this cell is truly blank and therefore has no stored form.
    ///
    /// A styled blank cell has a non-`None` style/metadata index and is retained.
    #[must_use]
    pub const fn is_blank_storage(&self) -> bool {
        matches!(&self.content, CellContent::Value(CellValue::Empty))
            && !self.has_style
            && !self.has_cm
            && !self.has_vm
    }

    fn heap_bytes(&self) -> usize {
        match &self.content {
            CellContent::Value(CellValue::Text(text)) => text.len(),
            CellContent::Value(_) => 0,
            CellContent::Formula(formula) => {
                size_of::<Formula>().saturating_add(formula.heap_bytes())
            }
        }
    }
}

/// Inclusive rectangular bounding box of stored cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellBounds {
    top_left: CellAddr,
    bottom_right: CellAddr,
}

impl CellBounds {
    /// Creates bounds from the top-left and bottom-right cells.
    ///
    /// # Errors
    ///
    /// Returns [`crate::address::AddressError::InvertedRange`] if `top_left` is
    /// below or to the right of `bottom_right`.
    pub fn new(top_left: CellAddr, bottom_right: CellAddr) -> Result<Self, AddressError> {
        if top_left.row() > bottom_right.row() || top_left.col() > bottom_right.col() {
            return Err(AddressError::InvertedRange);
        }
        Ok(Self {
            top_left,
            bottom_right,
        })
    }

    /// Returns the top-left (minimum row and column) cell.
    #[must_use]
    pub const fn top_left(self) -> CellAddr {
        self.top_left
    }

    /// Returns the bottom-right (maximum row and column) cell.
    #[must_use]
    pub const fn bottom_right(self) -> CellAddr {
        self.bottom_right
    }

    /// Returns the minimum (first) row.
    #[must_use]
    pub const fn min_row(self) -> u32 {
        self.top_left.row()
    }

    /// Returns the minimum (first) column.
    #[must_use]
    pub const fn min_col(self) -> u32 {
        self.top_left.col()
    }

    fn removal_keeps_bounds(self, removed: CellAddr) -> bool {
        removed.row() != self.min_row()
            && removed.row() != self.max_row()
            && removed.col() != self.min_col()
            && removed.col() != self.max_col()
    }

    /// Returns the maximum (last) row.
    #[must_use]
    pub const fn max_row(self) -> u32 {
        self.bottom_right.row()
    }

    /// Returns the maximum (last) column.
    #[must_use]
    pub const fn max_col(self) -> u32 {
        self.bottom_right.col()
    }

    /// Returns the number of rows spanned.
    #[must_use]
    pub const fn row_count(self) -> u32 {
        self.max_row() - self.min_row() + 1
    }

    /// Returns the number of columns spanned.
    #[must_use]
    pub const fn col_count(self) -> u32 {
        self.max_col() - self.min_col() + 1
    }

    /// Returns the number of cells in the bounding rectangle.
    #[must_use]
    pub const fn cell_count(self) -> u64 {
        self.row_count() as u64 * self.col_count() as u64
    }

    /// Returns whether `addr` lies inside the bounds (inclusive).
    #[must_use]
    pub const fn contains(self, addr: CellAddr) -> bool {
        addr.row() >= self.min_row()
            && addr.row() <= self.max_row()
            && addr.col() >= self.min_col()
            && addr.col() <= self.max_col()
    }

    /// Converts the bounds into a relative [`RangeRef`].
    #[must_use]
    pub const fn to_range_ref(self) -> RangeRef {
        RangeRef::Cells {
            start: CellRef::new(self.top_left),
            end: CellRef::new(self.bottom_right),
        }
    }
}

/// Keeps the entries in the columns of `range`. `seek` lists entries from an
/// address up to `last` in row-major order. After several entries in other
/// columns, seek the next candidate instead of reading the rest of a wide row.
fn in_columns<T, I: Iterator<Item = (CellAddr, T)>>(
    range: RangeRef,
    last: CellAddr,
    seek: impl Fn(CellAddr) -> I,
) -> impl Iterator<Item = (CellAddr, T)> {
    const MISSES: usize = 8;
    let (left, right) = (range.top_left().col(), range.bottom_right().col());
    let mut entries = seek(range.top_left());
    let mut misses = 0;
    std::iter::from_fn(move || {
        loop {
            let (addr, entry) = entries.next()?;
            if (left..=right).contains(&addr.col()) {
                misses = 0;
                return Some((addr, entry));
            }
            misses += 1;
            if misses == MISSES {
                misses = 0;
                let row = addr.row() + u32::from(addr.col() > right);
                let start = CellAddr::new(row, left).ok().filter(|a| *a <= last)?;
                entries = seek(start);
            }
        }
    })
}

/// Errors produced when validating [`SheetData`] internal invariants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetDataError {
    /// A cell with blank content and no style/metadata was stored.
    BlankCellStored {
        /// Address of the blank stored cell.
        addr: CellAddr,
    },
    /// The cached bounding box does not match the stored cells.
    BoundsMismatch,
}

impl fmt::Display for SheetDataError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BlankCellStored { addr } => {
                write!(formatter, "blank cell {addr} must not be stored")
            }
            Self::BoundsMismatch => {
                formatter.write_str("sparse sheet bounds do not match stored cells")
            }
        }
    }
}

impl std::error::Error for SheetDataError {}

/// Deterministic sparse storage for the non-empty cells of one sheet.
///
/// Iteration merges imported columns and sparse entries in row-major order.
/// Reading a packed number by reference caches its column block (up to 256 cells).
/// Inserting an unstyled blank removes the entry.
#[derive(Debug, Clone, Default)]
pub struct SheetData {
    columns: Columns,
    cells: CellBlocks,
    hidden_rows: BTreeSet<u32>,
    phonetics: BTreeMap<CellAddr, Arc<str>>,
    bounds: Option<CellBounds>,
}

impl PartialEq for SheetData {
    fn eq(&self, other: &Self) -> bool {
        self.bounds == other.bounds
            && self.len() == other.len()
            && self.hidden_rows == other.hidden_rows
            && self.phonetics == other.phonetics
            && self.iter_compact().eq(other.iter_compact())
    }
}

impl SheetData {
    /// Creates an empty sheet store.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cells: CellBlocks::new(),
            columns: Columns::new(),
            hidden_rows: BTreeSet::new(),
            phonetics: BTreeMap::new(),
            bounds: None,
        }
    }

    /// Records explicit row visibility independently of the populated cell bounds.
    pub fn set_row_hidden(&mut self, row: crate::address::RowRef, hidden: bool) {
        if hidden {
            self.hidden_rows.insert(row.row());
        } else {
            self.hidden_rows.remove(&row.row());
        }
    }

    /// Returns the worksheet hidden flag. It does not identify the filter that hid a row.
    #[must_use]
    pub fn is_row_hidden(&self, row: u32) -> bool {
        self.hidden_rows.contains(&row)
    }

    /// Associates a pronunciation with a stored text cell. Returns false for other cells.
    #[must_use]
    pub fn set_phonetic(&mut self, addr: CellAddr, guide: Arc<str>) -> bool {
        if !matches!(
            self.get(addr).and_then(Cell::value),
            Some(CellValue::Text(_))
        ) {
            return false;
        }
        self.phonetics.insert(addr, guide);
        true
    }

    /// Returns the stored reading, including base text outside guide spans.
    #[must_use]
    pub fn phonetic(&self, addr: CellAddr) -> Option<&str> {
        self.phonetics.get(&addr).map(AsRef::as_ref)
    }

    pub(crate) fn phonetic_arc(&self, addr: CellAddr) -> Option<Arc<str>> {
        self.phonetics.get(&addr).cloned()
    }

    /// Returns the number of stored (non-blank) cells.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len() + self.columns.len()
    }

    /// Returns whether no cells are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.len() + self.columns.len() == 0
    }

    /// Returns whether a cell is stored at `addr`.
    #[must_use]
    pub fn contains_key(&self, addr: CellAddr) -> bool {
        self.cells.get(addr).is_some() || self.columns.get(addr).is_some()
    }

    /// Returns the cell stored at `addr`, if any.
    #[must_use]
    pub fn get(&self, addr: CellAddr) -> Option<&Cell> {
        self.cells
            .get(addr)
            .or_else(|| self.columns.get(addr).map(Entry::reference))
    }

    /// Reads a cell without populating the numeric reference cache.
    #[must_use]
    pub fn get_compact(&self, addr: CellAddr) -> Option<Cow<'_, Cell>> {
        self.cells
            .get(addr)
            .map(Cow::Borrowed)
            .or_else(|| self.columns.get(addr).map(Entry::view))
    }

    /// Inserts or replaces a cell, returning the previous cell.
    ///
    /// Inserting a blank cell (empty value with no style/metadata indexes) is
    /// equivalent to removing any existing entry at `addr`.
    pub fn insert(&mut self, addr: CellAddr, cell: Cell) -> Option<Cell> {
        if cell.is_blank_storage() {
            return self.remove(addr);
        }
        let previous = self
            .cells
            .insert(addr, cell)
            .or_else(|| self.columns.remove(addr));
        if previous.is_some() {
            self.phonetics.remove(&addr);
        } else {
            self.expand_bounds(addr);
        }
        previous
    }

    /// Sets a scalar value cell, removing the cell when `value` is
    /// [`CellValue::Empty`], and returns the previous cell.
    pub fn set_value(&mut self, addr: CellAddr, value: CellValue) -> Option<Cell> {
        if value.is_empty() {
            return self.remove(addr);
        }
        self.insert(addr, Cell::from_value(value))
    }

    /// Removes and returns the cell at `addr`.
    pub fn remove(&mut self, addr: CellAddr) -> Option<Cell> {
        let removed = self
            .cells
            .remove(addr)
            .or_else(|| self.columns.remove(addr))?;
        self.phonetics.remove(&addr);
        let removed_on_boundary = self
            .bounds
            .is_some_and(|bounds| !bounds.removal_keeps_bounds(addr));
        if removed_on_boundary {
            self.bounds = self.compute_bounds();
        }
        Some(removed)
    }

    /// Removes all stored cells.
    pub fn clear(&mut self) {
        self.cells = CellBlocks::new();
        self.columns = Columns::new();
        self.phonetics.clear();
        self.bounds = None;
    }

    /// Returns the inclusive bounding box of stored cells, if any.
    #[must_use]
    pub const fn bounds(&self) -> Option<CellBounds> {
        self.bounds
    }

    /// Returns the used range as a [`RangeRef`], if the sheet has stored cells.
    #[must_use]
    pub fn used_range(&self) -> Option<RangeRef> {
        self.bounds.map(CellBounds::to_range_ref)
    }

    /// Iterates stored cells in deterministic row-major order.
    pub fn iter(&self) -> impl Iterator<Item = (CellAddr, &Cell)> + '_ {
        Self::merge(
            self.cells.iter(),
            self.columns.entries(1, crate::MAX_ROWS, 1, crate::MAX_COLS),
        )
        .map(|(a, c)| (a, c.reference()))
    }

    /// Scans in row-major order without populating numeric reference caches.
    /// Numbers are temporary values. Other cells borrow their existing storage.
    pub fn iter_compact(&self) -> impl Iterator<Item = (CellAddr, Cow<'_, Cell>)> {
        Self::merge(
            self.cells.iter(),
            self.columns.entries(1, crate::MAX_ROWS, 1, crate::MAX_COLS),
        )
        .map(|(a, c)| (a, c.view()))
    }

    fn merge<'a>(
        sparse: impl Iterator<Item = (CellAddr, &'a Cell)> + 'a,
        packed: impl Iterator<Item = (CellAddr, Entry<'a>)> + 'a,
    ) -> impl Iterator<Item = (CellAddr, Entry<'a>)> + 'a {
        let mut sparse = sparse.map(|(a, c)| (a, Entry::Stored(c))).peekable();
        let mut packed = packed.peekable();
        std::iter::from_fn(move || {
            if let Some((addr, _)) = packed.peek()
                && sparse.peek().is_none_or(|(a, _)| a > addr)
            {
                return packed.next();
            }
            sparse.next()
        })
    }

    pub(crate) fn formula_candidates(&self) -> impl Iterator<Item = (CellAddr, &Cell)> {
        self.cells.iter()
    }

    /// Iterates stored addresses in deterministic row-major order.
    pub fn keys(&self) -> impl Iterator<Item = CellAddr> + '_ {
        Self::merge(
            self.cells.iter(),
            self.columns.entries(1, crate::MAX_ROWS, 1, crate::MAX_COLS),
        )
        .map(|(a, _)| a)
    }

    /// Iterates stored cells in deterministic row-major order.
    pub fn values(&self) -> impl Iterator<Item = &Cell> + '_ {
        self.iter().map(|(_, cell)| cell)
    }

    /// Iterates stored cells that fall inside `range`, in deterministic
    /// row-major order.
    pub fn iter_range(&self, range: RangeRef) -> impl Iterator<Item = (CellAddr, &Cell)> + '_ {
        self.range_entries(range)
            .map(|(addr, entry)| (addr, entry.reference()))
    }

    /// Scans stored cells in a range in row-major order without caching numbers.
    pub fn iter_range_compact(
        &self,
        range: RangeRef,
    ) -> impl Iterator<Item = (CellAddr, Cow<'_, Cell>)> {
        self.range_entries(range)
            .map(|(addr, entry)| (addr, entry.view()))
    }

    /// Iterates stored addresses in a range in row-major order.
    pub fn keys_range(&self, range: RangeRef) -> impl Iterator<Item = CellAddr> + '_ {
        self.range_entries(range).map(|(addr, _)| addr)
    }

    fn range_entries(&self, range: RangeRef) -> impl Iterator<Item = (CellAddr, Entry<'_>)> {
        let top_left = range.top_left();
        // A manually constructed inverted range contains no cells. Keep the
        // tree bounds ordered and let the range filter exclude the endpoint.
        let bottom_right = range.bottom_right().max(top_left);
        let sparse = in_columns(range, bottom_right, move |start| {
            self.cells.range(start, bottom_right)
        });
        // Look up each address if it saves decoding at least 15 other columns.
        let wide = self.bounds.is_some_and(|used| {
            used.col_count() / 16 > bottom_right.col().saturating_sub(top_left.col())
        });
        let (first, last) = (top_left.row(), bottom_right.row());
        let (left, right) = (top_left.col(), bottom_right.col());
        let seek = wide.then(|| self.packed_cells(range, first, last));
        let scan = (!wide).then(|| {
            self.columns
                .entries(first, last, left, right)
                .filter(move |(addr, _)| range.contains(*addr))
        });
        let packed = seek.into_iter().flatten().chain(scan.into_iter().flatten());
        Self::merge(sparse, packed)
    }

    /// Reads the packed cells of a narrow range by address, in occupied rows only.
    fn packed_cells(
        &self,
        range: RangeRef,
        first: u32,
        last: u32,
    ) -> impl Iterator<Item = (CellAddr, Entry<'_>)> {
        let (left, right) = (range.top_left().col(), range.bottom_right().col());
        let mut from = first;
        std::iter::from_fn(move || {
            if from > last {
                return None;
            }
            let row = self
                .columns
                .entries(from, last, left, right)
                .next()?
                .0
                .row();
            from = row + 1;
            Some(row)
        })
        .flat_map(move |row| {
            (left..=right).filter_map(move |col| {
                let addr = CellAddr::new(row, col).ok()?;
                Some((addr, self.columns.get(addr)?))
            })
        })
    }

    /// Returns an estimate of heap memory used by the stashed cells.
    ///
    /// Includes numeric reference caches and the full shared dictionary for
    /// each sheet using it. Summing sheets can count shared bytes more than once.
    #[must_use]
    pub fn memory_estimate_bytes(&self) -> usize {
        let base = size_of::<Self>().saturating_add(self.cells.storage_bytes());
        let base = base.saturating_add(
            self.hidden_rows
                .len()
                .saturating_mul(size_of::<u32>() + BTREE_ENTRY_OVERHEAD),
        );
        let base = self.phonetics.values().fold(base, |bytes, guide| {
            bytes
                .saturating_add(size_of::<(CellAddr, Arc<str>)>() + BTREE_ENTRY_OVERHEAD)
                .saturating_add(guide.len())
        });
        self.cells.iter().fold(
            base.saturating_add(self.columns.bytes()),
            |total, (_, cell)| total.saturating_add(cell.heap_bytes()),
        )
    }

    /// Validates internal storage invariants (no blank entries, bounds match).
    ///
    /// # Errors
    ///
    /// Returns [`SheetDataError`] if an invariant is violated.
    pub fn validate(&self) -> Result<(), SheetDataError> {
        for (addr, cell) in self.cells.iter() {
            if cell.is_blank_storage() {
                return Err(SheetDataError::BlankCellStored { addr });
            }
        }
        let expected = self.compute_bounds();
        if expected != self.bounds {
            return Err(SheetDataError::BoundsMismatch);
        }
        Ok(())
    }

    fn expand_bounds(&mut self, addr: CellAddr) {
        self.bounds = Some(match self.bounds {
            Some(bounds) => CellBounds {
                top_left: CellAddr::new(
                    bounds.min_row().min(addr.row()),
                    bounds.min_col().min(addr.col()),
                )
                .unwrap_or(bounds.top_left),
                bottom_right: CellAddr::new(
                    bounds.max_row().max(addr.row()),
                    bounds.max_col().max(addr.col()),
                )
                .unwrap_or(bounds.bottom_right),
            },
            None => CellBounds {
                top_left: addr,
                bottom_right: addr,
            },
        });
    }

    fn compute_bounds(&self) -> Option<CellBounds> {
        let mut min_row = u32::MAX;
        let mut min_col = u32::MAX;
        let mut max_row = 0u32;
        let mut max_col = 0u32;
        let mut any = false;
        for addr in self
            .cells
            .iter()
            .map(|(a, _)| a)
            .chain(self.columns.extremes())
        {
            any = true;
            min_row = min_row.min(addr.row());
            min_col = min_col.min(addr.col());
            max_row = max_row.max(addr.row());
            max_col = max_col.max(addr.col());
        }
        if !any {
            return None;
        }
        let top_left = CellAddr::new(min_row, min_col).ok()?;
        let bottom_right = CellAddr::new(max_row, max_col).ok()?;
        Some(CellBounds {
            top_left,
            bottom_right,
        })
    }
}

/// A worksheet, chart sheet, dialog sheet, or macro sheet in a workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    id: SheetId,
    name: SheetName,
    kind: SheetKind,
    visibility: SheetVisibility,
    data: SheetData,
}

impl Sheet {
    /// Creates a sheet with the given id, validated name, and kind.
    #[must_use]
    pub fn new(id: SheetId, name: SheetName, kind: SheetKind) -> Self {
        Self {
            id,
            name,
            kind,
            visibility: SheetVisibility::Visible,
            data: SheetData::new(),
        }
    }

    /// Creates a sheet by validating `name` as an Excel sheet name.
    ///
    /// # Errors
    ///
    /// Returns [`SheetNameError`] when `name` violates Excel sheet-name rules.
    pub fn from_name(
        id: SheetId,
        name: impl Into<String>,
        kind: SheetKind,
    ) -> Result<Self, SheetNameError> {
        let name = SheetName::new(name)?;
        Ok(Self::new(id, name, kind))
    }

    /// Sets the sheet visibility.
    #[must_use]
    pub const fn with_visibility(mut self, visibility: SheetVisibility) -> Self {
        self.visibility = visibility;
        self
    }

    /// Replaces the sheet's sparse cell data.
    #[must_use]
    pub fn with_data(mut self, data: SheetData) -> Self {
        self.data = data;
        self
    }

    /// Returns the stable sheet id.
    #[must_use]
    pub const fn id(&self) -> &SheetId {
        &self.id
    }

    /// Returns the validated sheet name.
    #[must_use]
    pub const fn name(&self) -> &SheetName {
        &self.name
    }

    /// Returns the sheet kind.
    #[must_use]
    pub const fn kind(&self) -> SheetKind {
        self.kind
    }

    /// Returns the sheet visibility.
    #[must_use]
    pub const fn visibility(&self) -> SheetVisibility {
        self.visibility
    }

    /// Sets the sheet visibility.
    pub const fn set_visibility(&mut self, visibility: SheetVisibility) {
        self.visibility = visibility;
    }

    /// Returns the sparse cell store.
    #[must_use]
    pub const fn data(&self) -> &SheetData {
        &self.data
    }

    /// Returns mutable access to the sparse cell store.
    pub fn data_mut(&mut self) -> &mut SheetData {
        &mut self.data
    }

    /// Returns the cell at `addr`, if stored.
    #[must_use]
    pub fn cell(&self, addr: CellAddr) -> Option<&Cell> {
        self.data.get(addr)
    }

    /// Returns the number of stored cells.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.data.len()
    }
}

#[cfg(test)]
mod range_tests;
#[cfg(test)]
mod tests;
