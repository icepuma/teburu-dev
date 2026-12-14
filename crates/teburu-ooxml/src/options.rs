//! Emission and cached-value options for lossless document emission.

/// Policy for cached formula values written by [`crate::emit_document`].
///
/// Teburu does not fabricate calculation results while emitting. All modes
/// preserve untouched cells and all untouched package parts byte-for-byte; the
/// modes only control what happens inside *changed or newly inserted formula
/// cells*. SpreadsheetML schema constraints and XML escaping are always
/// enforced; unsupported formula forms (shared/array/data-table/dynamic-array)
/// fail closed before any bytes are emitted.
///
/// # Modes
///
/// - [`CachedValueMode::PreserveCached`] (default, safest): untouched formula
///   cells keep their original cached `<v>` bytes. When a committed edit
///   changes a formula cell's raw formula text, the stale `<v>` is removed and
///   no cached value is written (the cell is recalculated by Excel). If only
///   the formula's in-memory cached value changed while the raw formula text
///   is identical to the imported baseline, the original cell XML and its
///   cached `<v>` are preserved unchanged.
/// - [`CachedValueMode::WriteComputed`]: when a changed formula carries
///   [`teburu_core::Formula::cached_value`], that value is encoded as the
///   cached `<v>` with the matching cell type (`n`, `str`, `b`, or `e`). When
///   no cached value is present, `<v>` is removed. This mode is the explicit
///   opt-in for writing calculation results computed elsewhere; callers are
///   responsible for their correctness (F2 confidence is not verified against
///   desktop Excel here).
/// - [`CachedValueMode::MarkRecalc`]: every changed formula cell is written
///   with `<f>` only (no `<v>`), even when the raw formula text matches the
///   baseline or [`teburu_core::Formula::cached_value`] is present. Untouched
///   cells still keep their original cached bytes.
///
/// Value edits are authored constants, not formula caches, and are always
/// written directly in every mode. All calc-affecting edits mark the workbook
/// for recalculation via a lossless `calcPr` patch and safely remove any
/// `calcChain.xml` part, relationship, and content-type override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum CachedValueMode {
    /// Preserve original caches where valid; drop stale caches on changed
    /// formulas and never fabricate new ones (default).
    #[default]
    PreserveCached,
    /// Write caller-supplied [`teburu_core::Formula::cached_value`] results for
    /// changed formulas.
    WriteComputed,
    /// Drop cached `<v>` values for every changed formula and rely on Excel
    /// recalculation.
    MarkRecalc,
}

impl CachedValueMode {
    /// Returns the stable lowercase identifier for this mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PreserveCached => "preserve_cached",
            Self::WriteComputed => "write_computed",
            Self::MarkRecalc => "mark_recalc",
        }
    }
}

impl std::fmt::Display for CachedValueMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Options controlling [`crate::emit_document`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EmitOptions {
    /// Cached formula-value handling for changed formula cells.
    pub cached_values: CachedValueMode,
}

impl EmitOptions {
    /// Creates options with the safest defaults ([`CachedValueMode::PreserveCached`]).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the cached-value mode (builder style).
    #[must_use]
    pub const fn with_cached_values(mut self, mode: CachedValueMode) -> Self {
        self.cached_values = mode;
        self
    }
}
