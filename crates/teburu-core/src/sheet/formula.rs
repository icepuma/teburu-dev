//! Cell formula metadata and cached values.

use super::{CellAddr, CellValue, RangeRef};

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

    pub(super) fn heap_bytes(&self) -> usize {
        let cached_text_bytes = match &self.cached {
            Some(CellValue::Text(text)) => text.len(),
            _ => 0,
        };
        self.raw_text.len().saturating_add(cached_text_bytes)
    }
}
