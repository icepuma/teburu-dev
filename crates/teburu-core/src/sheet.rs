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

/// Metadata describing how a formula is stored in OOXML.
///
/// Raw formula text is retained separately in [`Formula`]; this enum records the
/// OOXML formula form so import/emission can preserve shared, array, data-table,
/// and dynamic-array metadata without parsing the formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FormulaKind {
    /// Ordinary per-cell formula.
    #[default]
    Normal,
    /// Member of a shared formula group (`t="shared"`).
    Shared {
        /// Shared formula index (`si` attribute), unique within a sheet.
        index: u32,
        /// Master cell of the shared group, if known (usually the cell carrying
        /// the range and master text).
        master: Option<CellAddr>,
        /// Cell range covered by the shared group, if known.
        range: Option<RangeRef>,
    },
    /// Legacy committed array formula (`t="array"`).
    Array {
        /// Range covered by the array formula, if known.
        range: Option<RangeRef>,
    },
    /// What-if data table formula (`t="dataTable"`).
    DataTable {
        /// Range covered by the data table, if known.
        range: Option<RangeRef>,
        /// Whether this is a 2-D data table (`dt2D="1"`).
        two_dimensional: bool,
        /// Whether the input cell is on the row axis (`dtr="1"`).
        row_input: bool,
    },
    /// Dynamic-array formula (`t="dynamic"` / dynamic array spill anchor).
    DynamicArray {
        /// Spill range of the dynamic array, if known.
        range: Option<RangeRef>,
    },
}

impl FormulaKind {
    /// Creates a [`FormulaKind::Shared`] value.
    #[must_use]
    pub const fn shared(index: u32, master: Option<CellAddr>, range: Option<RangeRef>) -> Self {
        Self::Shared {
            index,
            master,
            range,
        }
    }

    /// Creates a [`FormulaKind::Array`] value.
    #[must_use]
    pub const fn array(range: Option<RangeRef>) -> Self {
        Self::Array { range }
    }

    /// Creates a [`FormulaKind::DataTable`] value.
    #[must_use]
    pub const fn data_table(
        range: Option<RangeRef>,
        two_dimensional: bool,
        row_input: bool,
    ) -> Self {
        Self::DataTable {
            range,
            two_dimensional,
            row_input,
        }
    }

    /// Creates a [`FormulaKind::DynamicArray`] value.
    #[must_use]
    pub const fn dynamic_array(range: Option<RangeRef>) -> Self {
        Self::DynamicArray { range }
    }

    /// Returns the stable lowercase name of this formula kind.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Shared { .. } => "shared",
            Self::Array { .. } => "array",
            Self::DataTable { .. } => "data_table",
            Self::DynamicArray { .. } => "dynamic_array",
        }
    }

    /// Returns whether this is an ordinary [`FormulaKind::Normal`] formula.
    #[must_use]
    pub const fn is_normal(self) -> bool {
        matches!(self, Self::Normal)
    }

    /// Returns whether this is a shared formula member/master.
    #[must_use]
    pub const fn is_shared(self) -> bool {
        matches!(self, Self::Shared { .. })
    }

    /// Returns whether this is a legacy array formula.
    #[must_use]
    pub const fn is_array(self) -> bool {
        matches!(self, Self::Array { .. })
    }

    /// Returns whether this is a data-table formula.
    #[must_use]
    pub const fn is_data_table(self) -> bool {
        matches!(self, Self::DataTable { .. })
    }

    /// Returns whether this is a dynamic-array formula.
    #[must_use]
    pub const fn is_dynamic_array(self) -> bool {
        matches!(self, Self::DynamicArray { .. })
    }

    /// Returns the array or spill range associated with this formula kind, if any.
    #[must_use]
    pub const fn range(self) -> Option<RangeRef> {
        match self {
            Self::Normal => None,
            Self::Shared { range, .. }
            | Self::Array { range }
            | Self::DataTable { range, .. }
            | Self::DynamicArray { range } => range,
        }
    }

    /// Returns whether editing a cell carrying this formula kind must fail closed
    /// until dedicated conversion logic exists.
    #[must_use]
    pub const fn is_complex(self) -> bool {
        !self.is_normal()
    }
}

/// Raw formula text, formula kind metadata, and an optional cached value.
///
/// `raw_text` is stored exactly as supplied (for example without rewriting a
/// leading `=` or function prefixes). Shared-formula members may have empty raw
/// text because OOXML stores their text only on the master cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    raw_text: String,
    kind: FormulaKind,
    cached: Option<CellValue>,
}

impl Formula {
    /// Creates a formula from raw text and kind metadata with no cached value.
    #[must_use]
    pub fn new(raw_text: impl Into<String>, kind: FormulaKind) -> Self {
        Self {
            raw_text: raw_text.into(),
            kind,
            cached: None,
        }
    }

    /// Creates an ordinary ([`FormulaKind::Normal`]) formula.
    #[must_use]
    pub fn normal(raw_text: impl Into<String>) -> Self {
        Self::new(raw_text, FormulaKind::Normal)
    }

    /// Sets or clears the cached value, returning the updated formula.
    #[must_use]
    pub fn with_cached(mut self, cached: Option<CellValue>) -> Self {
        self.cached = cached;
        self
    }

    /// Sets a cached value, returning the updated formula.
    #[must_use]
    pub fn with_cached_value(mut self, cached: CellValue) -> Self {
        self.cached = Some(cached);
        self
    }

    /// Returns the raw formula text exactly as supplied.
    #[must_use]
    pub fn raw_text(&self) -> &str {
        &self.raw_text
    }

    /// Returns the formula kind metadata.
    #[must_use]
    pub const fn kind(&self) -> FormulaKind {
        self.kind
    }

    /// Returns the cached value, if present.
    #[must_use]
    pub const fn cached_value(&self) -> Option<&CellValue> {
        self.cached.as_ref()
    }

    /// Replaces the cached value (for example after calculation).
    pub fn set_cached_value(&mut self, cached: Option<CellValue>) {
        self.cached = cached;
    }

    /// Returns the raw text with a single leading `=` stripped, for parser input.
    #[must_use]
    pub fn formula_body(&self) -> &str {
        self.raw_text.strip_prefix('=').unwrap_or(&self.raw_text)
    }

    /// Returns whether the raw formula text is empty or whitespace-only.
    #[must_use]
    pub fn is_empty_text(&self) -> bool {
        self.raw_text.trim().is_empty()
    }

    fn heap_bytes(&self) -> usize {
        let cached_text_bytes = match &self.cached {
            Some(CellValue::Text(text)) => text.len(),
            _ => 0,
        };
        self.raw_text.len().saturating_add(cached_text_bytes)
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
        self.merge(self.cells.iter(), 1, crate::MAX_ROWS)
            .map(|(a, c)| (a, c.reference()))
    }

    /// Scans in row-major order without populating numeric reference caches.
    /// Numbers are temporary values. Other cells borrow their existing storage.
    pub fn iter_compact(&self) -> impl Iterator<Item = (CellAddr, Cow<'_, Cell>)> {
        self.merge(self.cells.iter(), 1, crate::MAX_ROWS)
            .map(|(a, c)| (a, c.view()))
    }

    fn merge<'a>(
        &'a self,
        sparse: impl Iterator<Item = (CellAddr, &'a Cell)> + 'a,
        first: u32,
        last: u32,
    ) -> impl Iterator<Item = (CellAddr, Entry<'a>)> + 'a {
        let mut sparse = sparse.map(|(a, c)| (a, Entry::Stored(c))).peekable();
        let mut packed = self.columns.entries(first, last).peekable();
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
        self.merge(self.cells.iter(), 1, crate::MAX_ROWS)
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
        self.merge(
            self.cells.range(top_left, bottom_right),
            top_left.row(),
            bottom_right.row(),
        )
        .filter(move |(addr, _)| range.contains(*addr))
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
mod tests {
    use super::{
        Cell, CellBounds, CellContent, Formula, FormulaKind, Sheet, SheetData, SheetDataError,
        SheetKind, SheetVisibility,
    };
    use crate::address::{AddressError, CellAddr, RangeRef, SheetName};
    use crate::ids::SheetId;
    use crate::value::CellValue;

    fn addr(a1: &str) -> CellAddr {
        CellAddr::parse_a1(a1).expect("valid test address")
    }

    #[test]
    fn empty_sheet_data_has_no_bounds_and_is_empty() {
        let data = SheetData::new();
        assert!(data.is_empty());
        assert_eq!(data.len(), 0);
        assert_eq!(data.bounds(), None);
        assert_eq!(data.used_range(), None);
        assert_eq!(data.iter().count(), 0);
        assert_eq!(data.validate(), Ok(()));
        assert!(data.memory_estimate_bytes() >= size_of::<SheetData>());
    }

    #[test]
    fn insert_get_remove_and_len_behave() {
        let mut data = SheetData::new();
        let cell = Cell::from_value(CellValue::number(42.0).expect("finite"));
        assert!(data.insert(addr("B2"), cell.clone()).is_none());
        assert_eq!(data.len(), 1);
        assert_eq!(data.get(addr("B2")), Some(&cell));
        assert!(data.contains_key(addr("B2")));

        let replacement = Cell::from_value(CellValue::text("new"));
        let old = data.insert(addr("B2"), replacement.clone());
        assert_eq!(old, Some(cell));
        assert_eq!(data.get(addr("B2")), Some(&replacement));

        let removed = data.remove(addr("B2"));
        assert_eq!(removed, Some(replacement));
        assert!(data.is_empty());
        assert_eq!(data.bounds(), None);
        assert_eq!(data.validate(), Ok(()));
    }

    #[test]
    fn inserting_blank_cell_removes_entry() {
        let mut data = SheetData::new();
        data.insert(addr("A1"), Cell::from_value(CellValue::text("x")));
        let old = data.insert(addr("A1"), Cell::from_value(CellValue::Empty));
        assert_eq!(old, Some(Cell::from_value(CellValue::text("x"))));
        assert!(data.is_empty());
    }

    #[test]
    fn styled_blank_cell_is_retained() {
        let mut data = SheetData::new();
        let styled = Cell::from_value(CellValue::Empty).with_style_index(7);
        data.insert(addr("C3"), styled.clone());
        assert_eq!(data.len(), 1);
        assert_eq!(data.get(addr("C3")), Some(&styled));
        assert_eq!(data.validate(), Ok(()));
    }

    #[test]
    fn set_value_empty_clears_cell() {
        let mut data = SheetData::new();
        data.set_value(addr("A1"), CellValue::boolean(true));
        assert_eq!(data.len(), 1);
        let old = data.set_value(addr("A1"), CellValue::Empty);
        assert!(old.is_some());
        assert!(data.is_empty());
    }

    #[test]
    fn iteration_is_row_major_independent_of_insertion_order() {
        let mut data = SheetData::new();
        for a1 in ["C3", "A2", "B1", "A1", "B2"] {
            data.set_value(addr(a1), CellValue::text(a1));
        }
        let order: Vec<String> = data.iter().map(|(a, _)| a.to_a1()).collect();
        assert_eq!(order, ["A1", "B1", "A2", "B2", "C3"]);
        let keys: Vec<String> = data.keys().map(CellAddr::to_a1).collect();
        assert_eq!(keys, order);
        assert_eq!(data.values().count(), 5);
    }

    #[test]
    fn bounds_track_widest_and_tallest_cells() {
        let mut data = SheetData::new();
        data.set_value(addr("C5"), CellValue::text("c5"));
        data.set_value(addr("A10"), CellValue::text("a10"));
        data.set_value(addr("J2"), CellValue::text("j2"));
        let bounds = data.bounds().expect("bounds");
        assert_eq!(bounds.min_row(), 2);
        assert_eq!(bounds.max_row(), 10);
        assert_eq!(bounds.min_col(), 1);
        assert_eq!(bounds.max_col(), 10);
        assert_eq!(bounds.top_left(), addr("A2"));
        assert_eq!(bounds.bottom_right(), addr("J10"));
        assert_eq!(bounds.row_count(), 9);
        assert_eq!(bounds.col_count(), 10);
        assert_eq!(bounds.cell_count(), 90);
        assert!(bounds.contains(addr("E6")));
        assert!(!bounds.contains(addr("K2")));
        let range = data.used_range().expect("used range");
        assert_eq!(range.to_string(), "A2:J10");
        assert_eq!(data.validate(), Ok(()));
    }

    #[test]
    fn remove_boundary_recomputes_bounds() {
        let mut data = SheetData::new();
        data.set_value(addr("B2"), CellValue::text("b2"));
        data.set_value(addr("D4"), CellValue::text("d4"));
        data.set_value(addr("C3"), CellValue::text("c3"));
        data.remove(addr("D4"));
        let bounds = data.bounds().expect("bounds");
        assert_eq!(bounds.top_left(), addr("B2"));
        assert_eq!(bounds.bottom_right(), addr("C3"));
        data.remove(addr("B2"));
        let bounds = data.bounds().expect("bounds");
        assert_eq!(bounds.top_left(), addr("C3"));
        assert_eq!(bounds.bottom_right(), addr("C3"));
        data.remove(addr("C3"));
        assert_eq!(data.bounds(), None);
        assert_eq!(data.validate(), Ok(()));
    }

    #[test]
    fn huge_sparse_dimensions_stay_compact() {
        let mut data = SheetData::new();
        data.set_value(addr("XFD1048576"), CellValue::text("bottom-right"));
        data.set_value(addr("A1"), CellValue::text("top-left"));
        assert_eq!(data.len(), 2);
        let bounds = data.bounds().expect("bounds");
        assert_eq!(
            bounds.cell_count(),
            u64::from(crate::address::MAX_ROWS) * u64::from(crate::address::MAX_COLS)
        );
        let range = data.used_range().expect("used range");
        assert_eq!(range.to_string(), "A1:XFD1048576");
        assert!(data.memory_estimate_bytes() < 4096);
        assert_eq!(data.validate(), Ok(()));
    }

    #[test]
    fn range_iteration_filters_rows_and_columns() {
        let mut data = SheetData::new();
        for a1 in ["A1", "B2", "C2", "B3", "D4"] {
            data.set_value(addr(a1), CellValue::text(a1));
        }
        let range = RangeRef::parse_a1("B2:C3").expect("range");
        let inside: Vec<String> = data.iter_range(range).map(|(a, _)| a.to_a1()).collect();
        assert_eq!(inside, ["B2", "C2", "B3"]);
    }

    #[test]
    fn memory_estimate_counts_text_payloads() {
        let mut data = SheetData::new();
        let empty_estimate = data.memory_estimate_bytes();
        data.set_value(addr("A1"), CellValue::text("x".repeat(100)));
        let after = data.memory_estimate_bytes();
        assert!(after >= empty_estimate + 100);
        let shared = Formula::new("SUM(A1:A2)", FormulaKind::shared(1, None, None));
        data.insert(addr("B1"), Cell::from_formula(shared));
        assert!(data.memory_estimate_bytes() > after);
    }

    #[test]
    fn clear_removes_everything_and_resets_bounds() {
        let mut data = SheetData::new();
        data.set_value(addr("A1"), CellValue::text("a"));
        data.set_value(addr("Z9"), CellValue::text("z"));
        data.clear();
        assert!(data.is_empty());
        assert_eq!(data.bounds(), None);
        assert_eq!(data.validate(), Ok(()));
    }

    #[test]
    fn formula_preserves_raw_text_kind_and_cached_value() {
        let cached = CellValue::number(3.5).expect("finite");
        let formula = Formula::normal("=A1+1").with_cached_value(cached.clone());
        assert_eq!(formula.raw_text(), "=A1+1");
        assert_eq!(formula.formula_body(), "A1+1");
        assert_eq!(formula.kind(), FormulaKind::Normal);
        assert_eq!(formula.cached_value(), Some(&cached));
        assert!(!formula.is_empty_text());

        let mut formula = Formula::new("", FormulaKind::Normal);
        assert!(formula.is_empty_text());
        formula.set_cached_value(Some(CellValue::text("cached")));
        assert_eq!(formula.cached_value(), Some(&CellValue::text("cached")));
        formula.set_cached_value(None);
        assert_eq!(formula.cached_value(), None);
        assert_eq!(Formula::normal("A1").formula_body(), "A1");
    }

    #[test]
    fn shared_array_data_table_and_dynamic_kinds_preserve_metadata() {
        let master = addr("A1");
        let range = RangeRef::parse_a1("A1:A3").expect("range");
        let shared = FormulaKind::shared(4, Some(master), Some(range));
        assert_eq!(shared.name(), "shared");
        assert!(shared.is_shared());
        assert!(shared.is_complex());
        assert_eq!(shared.range(), Some(range));
        assert_eq!(
            shared,
            FormulaKind::Shared {
                index: 4,
                master: Some(master),
                range: Some(range)
            }
        );

        let array = FormulaKind::array(Some(RangeRef::parse_a1("B1:C2").expect("range")));
        assert!(array.is_array());
        assert_eq!(array.name(), "array");

        let data_table = FormulaKind::data_table(Some(range), true, true);
        assert!(data_table.is_data_table());
        assert_eq!(data_table.name(), "data_table");
        assert_eq!(
            data_table,
            FormulaKind::DataTable {
                range: Some(range),
                two_dimensional: true,
                row_input: true
            }
        );

        let dynamic = FormulaKind::dynamic_array(Some(RangeRef::parse_a1("D1:D5").expect("range")));
        assert!(dynamic.is_dynamic_array());
        assert_eq!(dynamic.name(), "dynamic_array");
        assert!(FormulaKind::Normal.is_normal());
        assert!(!FormulaKind::Normal.is_complex());
        assert_eq!(FormulaKind::Normal.name(), "normal");
        assert_eq!(FormulaKind::Normal.range(), None);
    }

    #[test]
    fn cell_index_storage_fits_in_sixteen_bytes_beyond_content() {
        assert!(size_of::<Cell>() <= size_of::<CellContent>() + 16);
    }

    #[test]
    fn optional_indexes_preserve_zero_maximum_and_absence_independently() {
        for style in [None, Some(0), Some(u32::MAX)] {
            for cm in [None, Some(0), Some(u32::MAX)] {
                for vm in [None, Some(0), Some(u32::MAX)] {
                    let mut cell = Cell::from_value(CellValue::Empty);
                    if let Some(value) = style {
                        cell = cell.with_style_index(value);
                    }
                    if let Some(value) = cm {
                        cell = cell.with_metadata_cm(value);
                    }
                    if let Some(value) = vm {
                        cell = cell.with_metadata_vm(value);
                    }
                    assert_eq!(
                        (cell.style_index(), cell.metadata_cm(), cell.metadata_vm()),
                        (style, cm, vm)
                    );
                    assert_eq!(
                        cell.is_blank_storage(),
                        style.is_none() && cm.is_none() && vm.is_none()
                    );
                }
            }
        }
    }

    #[test]
    fn cell_content_accessors_and_metadata_flags() {
        let value_cell =
            Cell::from_value(CellValue::number(1.0).expect("finite")).with_style_index(2);
        assert!(value_cell.content().is_value());
        assert!(!value_cell.content().is_formula());
        assert_eq!(
            value_cell.value(),
            Some(&CellValue::number(1.0).expect("finite"))
        );
        assert_eq!(value_cell.formula(), None);
        assert_eq!(value_cell.style_index(), Some(2));
        assert_eq!(value_cell.metadata_cm(), None);
        assert_eq!(value_cell.metadata_vm(), None);

        let formula =
            Formula::normal("SUM(1,2)").with_cached_value(CellValue::number(3.0).expect("finite"));
        let mut formula_cell = Cell::from_formula(formula)
            .with_style_index(5)
            .with_metadata_cm(6)
            .with_metadata_vm(7);
        assert!(formula_cell.content().is_formula());
        assert_eq!(formula_cell.value(), None);
        assert!(formula_cell.formula().is_some());
        assert_eq!(
            formula_cell.cached_value(),
            Some(&CellValue::number(3.0).expect("finite"))
        );
        assert_eq!(formula_cell.style_index(), Some(5));
        assert_eq!(formula_cell.metadata_cm(), Some(6));
        assert_eq!(formula_cell.metadata_vm(), Some(7));
        assert!(!formula_cell.is_blank_storage());

        formula_cell
            .formula_mut()
            .expect("formula cell")
            .set_cached_value(Some(CellValue::number(9.0).expect("finite")));
        assert_eq!(
            formula_cell.cached_value(),
            Some(&CellValue::number(9.0).expect("finite"))
        );

        let content = CellContent::Value(CellValue::boolean(true));
        assert_eq!(content.cached_value(), Some(&CellValue::boolean(true)));
        let cell = Cell::new(CellContent::Value(CellValue::Empty));
        assert!(cell.is_blank_storage());
        assert!(cell.into_content().is_value());
    }

    #[test]
    fn cell_bounds_validation_and_conversion() {
        let bounds = CellBounds::new(addr("B2"), addr("D5")).expect("bounds");
        assert_eq!(bounds.min_row(), 2);
        assert_eq!(bounds.max_row(), 5);
        assert_eq!(bounds.min_col(), 2);
        assert_eq!(bounds.max_col(), 4);
        assert_eq!(bounds.to_range_ref().to_string(), "B2:D5");
        assert_eq!(
            CellBounds::new(addr("D5"), addr("B2")),
            Err(AddressError::InvertedRange)
        );
    }

    #[test]
    fn sheet_constructors_and_builders() {
        let id = SheetId::derive(&[b"sheet"]);
        let name = SheetName::new("Data").expect("name");
        let mut sheet = Sheet::new(id.clone(), name, SheetKind::Worksheet);
        assert_eq!(sheet.id(), &id);
        assert_eq!(sheet.name().as_str(), "Data");
        assert_eq!(sheet.kind(), SheetKind::Worksheet);
        assert_eq!(sheet.visibility(), SheetVisibility::Visible);
        assert_eq!(sheet.cell_count(), 0);

        sheet.set_visibility(SheetVisibility::VeryHidden);
        assert_eq!(sheet.visibility(), SheetVisibility::VeryHidden);
        assert_eq!(sheet.visibility().as_str(), "very_hidden");
        assert!(!sheet.visibility().is_visible());

        let chart = Sheet::from_name(id.clone(), "Chart1", SheetKind::ChartSheet)
            .expect("chart sheet")
            .with_visibility(SheetVisibility::Hidden)
            .with_data(SheetData::new());
        assert_eq!(chart.kind(), SheetKind::ChartSheet);
        assert_eq!(chart.kind().as_str(), "chart_sheet");
        assert_eq!(chart.visibility(), SheetVisibility::Hidden);
        assert_eq!(SheetKind::DialogSheet.as_str(), "dialog_sheet");
        assert_eq!(SheetKind::MacroSheet.as_str(), "macro_sheet");

        assert!(Sheet::from_name(id, "Bad/Name", SheetKind::Worksheet).is_err());
    }

    #[test]
    fn sheet_kind_and_visibility_display_stable_strings() {
        assert_eq!(SheetKind::default(), SheetKind::Worksheet);
        assert_eq!(SheetKind::Worksheet.to_string(), "worksheet");
        assert_eq!(SheetVisibility::default(), SheetVisibility::Visible);
        assert!(SheetVisibility::Visible.is_visible());
        assert_eq!(SheetVisibility::Hidden.to_string(), "hidden");
        assert!(!SheetVisibility::VeryHidden.is_visible());
    }

    #[test]
    fn sheet_data_validate_rejects_manual_blank_corruption() {
        let mut data = SheetData::new();
        data.set_value(addr("A1"), CellValue::text("x"));
        data.cells
            .insert(addr("B2"), Cell::from_value(CellValue::Empty));
        assert_eq!(
            data.validate(),
            Err(SheetDataError::BlankCellStored { addr: addr("B2") })
        );
        assert!(
            SheetDataError::BoundsMismatch
                .to_string()
                .contains("bounds")
        );
    }
}
