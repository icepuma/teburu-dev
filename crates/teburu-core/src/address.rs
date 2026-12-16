//! Excel A1 cell, column, row, range, sheet-qualified, and 3D reference types.
//!
//! All addresses are validated against Excel's worksheet grid limits:
//! [`MAX_ROWS`] (1,048,576) rows by [`MAX_COLS`] (16,384) columns. Rows and columns
//! are one-based; zero and out-of-bounds values are rejected with [`AddressError`].
//!
//! # A1 syntax
//!
//! - Column letters are case-insensitive on input and canonicalized to uppercase
//!   (`A` = 1, `Z` = 26, `AA` = 27, ..., `XFD` = 16,384).
//! - `$` marks an absolute column or row (`$A$1`, `$A1`, `A$1`, `A1`).
//! - Ranges support cell rectangles (`A1:B2`), whole columns (`A:C`, `$A:$C`), and
//!   whole rows (`1:3`, `$1:$3`). Bounds must be in ascending order; inverted
//!   ranges such as `B2:A1` are rejected rather than silently reordered.
//! - A sheet qualifier is either a single sheet (`Sheet1!A1`) or a 3D sheet span
//!   (`Sheet1:Sheet3!A1`). Sheet names are validated with Excel's rules (non-empty,
//!   at most 31 characters, no `: \ / ? * [ ]` or control characters, and no
//!   leading/trailing apostrophe).
//! - Sheet names that are not simple identifiers are quoted with single quotes and
//!   embedded apostrophes doubled: `'It''s'!$A$1`. Unquoted sheet tokens that
//!   require quoting (for example `A1!B2` or `Sales 2024!A1`) are rejected on parse
//!   so parse/format is unambiguous. (Over-quoting is always valid Excel syntax, so
//!   canonical formatting quotes conservatively; Unicode names are quoted.)
//!
//! # Examples
//!
//! ```
//! use teburu_core::address::{QualifiedCellRef, RangeRef};
//!
//! let cell = QualifiedCellRef::parse("'It''s'!$A$1").expect("valid reference");
//! assert_eq!(cell.to_string(), "'It''s'!$A$1");
//! assert!(cell.cell().col_absolute() && cell.cell().row_absolute());
//!
//! let range = RangeRef::parse_a1("A1:B2").expect("valid range");
//! assert_eq!(range.cell_count(), 4);
//! ```

use std::fmt;
use std::str::FromStr;

/// Maximum number of rows in an Excel worksheet (1,048,576).
pub const MAX_ROWS: u32 = 1_048_576;

/// Maximum number of columns in an Excel worksheet (16,384, i.e. `XFD`).
pub const MAX_COLS: u32 = 16_384;

/// Maximum length of an Excel sheet name in characters.
pub const MAX_SHEET_NAME_LEN: usize = 31;

/// Errors produced while constructing or parsing addresses and sheet names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressError {
    /// The input string was empty.
    Empty,
    /// A cell reference had invalid A1 syntax.
    InvalidCellReference,
    /// A range reference had invalid syntax or mixed incompatible bounds.
    InvalidRangeReference,
    /// A column-only reference (for example `$A`) was invalid.
    InvalidColumnReference,
    /// A row-only reference (for example `$3`) was invalid.
    InvalidRowReference,
    /// A sheet reference was malformed (missing separator, unterminated quote, etc.).
    InvalidSheetReference,
    /// An unquoted sheet token used characters that require quoting, or resembles a cell address.
    UnquotedSheetName,
    /// A row number was outside `1..=MAX_ROWS`.
    RowOutOfBounds {
        /// The rejected row number (zero means missing/invalid).
        row: u32,
    },
    /// A column number was outside `1..=MAX_COLS`.
    ColumnOutOfBounds {
        /// The rejected column number (zero means missing/invalid).
        col: u32,
    },
    /// A numeric component overflowed while parsing.
    NumericOverflow,
    /// A range's start bound was after its end bound (or rows/columns were mixed).
    InvertedRange,
    /// A sheet name violated Excel's naming rules.
    InvalidSheetName(SheetNameError),
}

impl fmt::Display for AddressError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("address is empty"),
            Self::InvalidCellReference => formatter.write_str("invalid A1 cell reference"),
            Self::InvalidRangeReference => formatter.write_str("invalid A1 range reference"),
            Self::InvalidColumnReference => formatter.write_str("invalid column reference"),
            Self::InvalidRowReference => formatter.write_str("invalid row reference"),
            Self::InvalidSheetReference => formatter.write_str("invalid sheet reference"),
            Self::UnquotedSheetName => {
                formatter.write_str("sheet name must be quoted in formula syntax")
            }
            Self::RowOutOfBounds { row } => write!(
                formatter,
                "row {row} is out of bounds (valid range 1..={MAX_ROWS})"
            ),
            Self::ColumnOutOfBounds { col } => write!(
                formatter,
                "column {col} is out of bounds (valid range 1..={MAX_COLS})"
            ),
            Self::NumericOverflow => formatter.write_str("numeric component overflows u32"),
            Self::InvertedRange => formatter.write_str("range bounds must be in ascending order"),
            Self::InvalidSheetName(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for AddressError {}

impl From<SheetNameError> for AddressError {
    fn from(error: SheetNameError) -> Self {
        Self::InvalidSheetName(error)
    }
}

/// Errors produced when validating an Excel sheet name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetNameError {
    /// Sheet names cannot be empty.
    Empty,
    /// Sheet names are limited to [`MAX_SHEET_NAME_LEN`] characters.
    TooLong {
        /// Character length of the rejected name.
        length: usize,
    },
    /// Sheet names cannot contain `: \ / ? * [ ]` or control characters.
    ForbiddenCharacter(char),
    /// Sheet names cannot begin or end with an apostrophe.
    LeadingOrTrailingApostrophe,
}

impl fmt::Display for SheetNameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("sheet name cannot be empty"),
            Self::TooLong { length } => write!(
                formatter,
                "sheet name is {length} characters; maximum is {MAX_SHEET_NAME_LEN}"
            ),
            Self::ForbiddenCharacter(ch) => {
                write!(formatter, "sheet name contains forbidden character {ch:?}")
            }
            Self::LeadingOrTrailingApostrophe => {
                formatter.write_str("sheet name cannot start or end with an apostrophe")
            }
        }
    }
}

impl std::error::Error for SheetNameError {}

/// Converts a one-based column number into uppercase Excel column letters.
///
/// # Errors
///
/// Returns [`AddressError::ColumnOutOfBounds`] if `col` is `0` or exceeds [`MAX_COLS`].
pub fn column_to_letters(col: u32) -> Result<String, AddressError> {
    if col == 0 || col > MAX_COLS {
        return Err(AddressError::ColumnOutOfBounds { col });
    }
    let mut letters = [0u8; 8];
    let mut len = 0usize;
    let mut remaining = col;
    while remaining > 0 {
        let digit = (remaining - 1) % 26;
        letters[len] = b'A' + digit as u8;
        len += 1;
        remaining = (remaining - 1) / 26;
    }
    let mut out = String::with_capacity(len);
    for &letter in letters[..len].iter().rev() {
        out.push(char::from(letter));
    }
    Ok(out)
}

/// Parses Excel column letters (case-insensitive) into a one-based column number.
///
/// # Errors
///
/// Returns [`AddressError::InvalidColumnReference`] if `letters` is empty or contains
/// a non-letter, [`AddressError::ColumnOutOfBounds`] if the value exceeds [`MAX_COLS`],
/// or [`AddressError::NumericOverflow`] if the letters represent an overflowing value.
pub fn column_from_letters(letters: &str) -> Result<u32, AddressError> {
    if letters.is_empty() {
        return Err(AddressError::InvalidColumnReference);
    }
    let mut value: u32 = 0;
    for byte in letters.bytes() {
        if !byte.is_ascii_alphabetic() {
            return Err(AddressError::InvalidColumnReference);
        }
        let digit = u32::from(byte.to_ascii_uppercase() - b'A' + 1);
        value = value
            .checked_mul(26)
            .and_then(|current| current.checked_add(digit))
            .ok_or(AddressError::NumericOverflow)?;
        if value > MAX_COLS {
            return Err(AddressError::ColumnOutOfBounds { col: value });
        }
    }
    Ok(value)
}

fn push_column_letters(out: &mut String, col: u32) {
    let mut letters = [0u8; 8];
    let mut len = 0usize;
    let mut remaining = col;
    while remaining > 0 {
        let digit = (remaining - 1) % 26;
        letters[len] = b'A' + digit as u8;
        len += 1;
        remaining = (remaining - 1) / 26;
    }
    for &letter in letters[..len].iter().rev() {
        out.push(char::from(letter));
    }
}

/// Validated one-based cell coordinate `(row, column)` within Excel's grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellAddr {
    row: u32,
    col: u32,
}

impl CellAddr {
    /// Creates a cell address from one-based `row` and `col`.
    ///
    /// Valid ranges are `row in 1..=MAX_ROWS` and `col in 1..=MAX_COLS`.
    pub const fn new(row: u32, col: u32) -> Result<Self, AddressError> {
        if row == 0 || row > MAX_ROWS {
            return Err(AddressError::RowOutOfBounds { row });
        }
        if col == 0 || col > MAX_COLS {
            return Err(AddressError::ColumnOutOfBounds { col });
        }
        Ok(Self { row, col })
    }

    /// Creates a cell address from zero-based `row` and `col` indices.
    ///
    /// Useful when bridging sparse storage indexed from zero.
    pub fn from_zero_based(row: u32, col: u32) -> Result<Self, AddressError> {
        if row >= MAX_ROWS {
            return Err(AddressError::RowOutOfBounds {
                row: row.saturating_add(1),
            });
        }
        if col >= MAX_COLS {
            return Err(AddressError::ColumnOutOfBounds {
                col: col.saturating_add(1),
            });
        }
        Ok(Self {
            row: row + 1,
            col: col + 1,
        })
    }

    /// Returns the one-based row number.
    #[must_use]
    pub const fn row(self) -> u32 {
        self.row
    }

    /// Returns the one-based column number.
    #[must_use]
    pub const fn col(self) -> u32 {
        self.col
    }

    /// Returns zero-based `(row, col)` indices.
    #[must_use]
    pub const fn to_zero_based(self) -> (u32, u32) {
        (self.row - 1, self.col - 1)
    }

    /// Parses a plain A1 coordinate without `$` flags or sheet qualification.
    ///
    /// Column letters are case-insensitive; column letters and row digits are both
    /// required. Leading zeros in the row number are rejected.
    pub fn parse_a1(input: &str) -> Result<Self, AddressError> {
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let bytes = input.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
            index += 1;
        }
        if index == 0 || index == bytes.len() {
            return Err(AddressError::InvalidCellReference);
        }
        let col_part = &input[..index];
        let rest = &input[index..];
        if rest.starts_with('$') || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(AddressError::InvalidCellReference);
        }
        if rest.len() > 1 && rest.starts_with('0') {
            return Err(AddressError::InvalidCellReference);
        }
        let row = rest
            .parse::<u32>()
            .map_err(|_| AddressError::NumericOverflow)?;
        let col = column_from_letters(col_part)?;
        Self::new(row, col)
    }

    /// Formats the address as canonical uppercase A1 (`B2`).
    #[must_use]
    pub fn to_a1(self) -> String {
        let mut out = String::with_capacity(8);
        push_column_letters(&mut out, self.col);
        out.push_str(&self.row.to_string());
        out
    }
}

impl fmt::Display for CellAddr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::with_capacity(8);
        push_column_letters(&mut out, self.col);
        out.push_str(&self.row.to_string());
        formatter.write_str(&out)
    }
}

impl FromStr for CellAddr {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse_a1(input)
    }
}

/// A cell reference with absolute (`$`) column/row flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellRef {
    addr: CellAddr,
    col_absolute: bool,
    row_absolute: bool,
}

impl CellRef {
    /// Creates a relative cell reference (`A1`).
    #[must_use]
    pub const fn new(addr: CellAddr) -> Self {
        Self {
            addr,
            col_absolute: false,
            row_absolute: false,
        }
    }

    /// Creates an absolute cell reference (`$A$1`).
    #[must_use]
    pub const fn absolute(addr: CellAddr) -> Self {
        Self {
            addr,
            col_absolute: true,
            row_absolute: true,
        }
    }

    /// Creates a cell reference with explicit absolute flags.
    #[must_use]
    pub const fn with_absolute(addr: CellAddr, col_absolute: bool, row_absolute: bool) -> Self {
        Self {
            addr,
            col_absolute,
            row_absolute,
        }
    }

    /// Returns the underlying cell coordinates without flags.
    #[must_use]
    pub const fn addr(self) -> CellAddr {
        self.addr
    }

    /// Returns whether the column is marked absolute with `$`.
    #[must_use]
    pub const fn col_absolute(self) -> bool {
        self.col_absolute
    }

    /// Returns whether the row is marked absolute with `$`.
    #[must_use]
    pub const fn row_absolute(self) -> bool {
        self.row_absolute
    }

    /// Returns whether both column and row are absolute (`$A$1`).
    #[must_use]
    pub const fn is_absolute(self) -> bool {
        self.col_absolute && self.row_absolute
    }

    /// Returns a copy with the column absolute flag set to `absolute`.
    #[must_use]
    pub const fn with_col_absolute(mut self, absolute: bool) -> Self {
        self.col_absolute = absolute;
        self
    }

    /// Returns a copy with the row absolute flag set to `absolute`.
    #[must_use]
    pub const fn with_row_absolute(mut self, absolute: bool) -> Self {
        self.row_absolute = absolute;
        self
    }

    /// Parses an A1 cell reference including optional `$` flags.
    pub fn parse_a1(input: &str) -> Result<Self, AddressError> {
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let bytes = input.as_bytes();
        let mut index = 0usize;

        let col_absolute = if bytes.get(index) == Some(&b'$') {
            index += 1;
            true
        } else {
            false
        };
        let col_start = index;
        while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
            index += 1;
        }
        if index == col_start || index == bytes.len() {
            return Err(AddressError::InvalidCellReference);
        }
        let col = column_from_letters(&input[col_start..index])?;

        let row_absolute = if bytes.get(index) == Some(&b'$') {
            index += 1;
            true
        } else {
            false
        };
        let row_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == row_start || index != bytes.len() {
            return Err(AddressError::InvalidCellReference);
        }
        let row_part = &input[row_start..index];
        if row_part.len() > 1 && row_part.starts_with('0') {
            return Err(AddressError::InvalidCellReference);
        }
        let row = row_part
            .parse::<u32>()
            .map_err(|_| AddressError::NumericOverflow)?;
        let addr = CellAddr::new(row, col)?;
        Ok(Self {
            addr,
            col_absolute,
            row_absolute,
        })
    }

    /// Formats the reference canonically, including `$` flags.
    #[must_use]
    pub fn to_a1(self) -> String {
        let mut out = String::with_capacity(9);
        if self.col_absolute {
            out.push('$');
        }
        push_column_letters(&mut out, self.addr.col());
        if self.row_absolute {
            out.push('$');
        }
        out.push_str(&self.addr.row().to_string());
        out
    }
}

impl fmt::Display for CellRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::with_capacity(9);
        if self.col_absolute {
            out.push('$');
        }
        push_column_letters(&mut out, self.addr.col());
        if self.row_absolute {
            out.push('$');
        }
        out.push_str(&self.addr.row().to_string());
        formatter.write_str(&out)
    }
}

impl FromStr for CellRef {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse_a1(input)
    }
}

impl From<CellAddr> for CellRef {
    fn from(addr: CellAddr) -> Self {
        Self::new(addr)
    }
}

/// A column-only reference such as `$A` or `C`, used in whole-column ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColumnRef {
    col: u32,
    absolute: bool,
}

impl ColumnRef {
    /// Creates a relative column reference (`A`).
    pub const fn new(col: u32) -> Result<Self, AddressError> {
        Self::with_absolute(col, false)
    }

    /// Creates a column reference with an explicit absolute flag (`$A`).
    pub const fn with_absolute(col: u32, absolute: bool) -> Result<Self, AddressError> {
        if col == 0 || col > MAX_COLS {
            return Err(AddressError::ColumnOutOfBounds { col });
        }
        Ok(Self { col, absolute })
    }

    /// Returns the one-based column number.
    #[must_use]
    pub const fn col(self) -> u32 {
        self.col
    }

    /// Returns whether the column is absolute (`$A`).
    #[must_use]
    pub const fn absolute(self) -> bool {
        self.absolute
    }

    /// Parses an optional `$` followed by column letters.
    pub fn parse(input: &str) -> Result<Self, AddressError> {
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let (absolute, letters) = match input.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, input),
        };
        if letters.is_empty() || !letters.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return Err(AddressError::InvalidColumnReference);
        }
        let col = column_from_letters(letters)?;
        Ok(Self { col, absolute })
    }

    /// Formats the column reference canonically (`$A` or `A`).
    #[must_use]
    pub fn to_excel(self) -> String {
        let mut out = String::with_capacity(4);
        if self.absolute {
            out.push('$');
        }
        push_column_letters(&mut out, self.col);
        out
    }
}

impl fmt::Display for ColumnRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::with_capacity(4);
        if self.absolute {
            out.push('$');
        }
        push_column_letters(&mut out, self.col);
        formatter.write_str(&out)
    }
}

impl FromStr for ColumnRef {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// A row-only reference such as `$3` or `7`, used in whole-row ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowRef {
    row: u32,
    absolute: bool,
}

impl RowRef {
    /// Creates a relative row reference (`3`).
    pub const fn new(row: u32) -> Result<Self, AddressError> {
        Self::with_absolute(row, false)
    }

    /// Creates a row reference with an explicit absolute flag (`$3`).
    pub const fn with_absolute(row: u32, absolute: bool) -> Result<Self, AddressError> {
        if row == 0 || row > MAX_ROWS {
            return Err(AddressError::RowOutOfBounds { row });
        }
        Ok(Self { row, absolute })
    }

    /// Returns the one-based row number.
    #[must_use]
    pub const fn row(self) -> u32 {
        self.row
    }

    /// Returns whether the row is absolute (`$3`).
    #[must_use]
    pub const fn absolute(self) -> bool {
        self.absolute
    }

    /// Parses an optional `$` followed by row digits.
    pub fn parse(input: &str) -> Result<Self, AddressError> {
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let (absolute, digits) = match input.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, input),
        };
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(AddressError::InvalidRowReference);
        }
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(AddressError::InvalidRowReference);
        }
        let row = digits
            .parse::<u32>()
            .map_err(|_| AddressError::NumericOverflow)?;
        Self::with_absolute(row, absolute)
    }

    /// Formats the row reference canonically (`$3` or `3`).
    #[must_use]
    pub fn to_excel(self) -> String {
        if self.absolute {
            format!("${}", self.row)
        } else {
            self.row.to_string()
        }
    }
}

impl fmt::Display for RowRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.absolute {
            write!(formatter, "${}", self.row)
        } else {
            write!(formatter, "{}", self.row)
        }
    }
}

impl FromStr for RowRef {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// A1 range reference: cell rectangle, whole columns, or whole rows.
///
/// Bounds are stored in ascending order (top-left to bottom-right, left-to-right
/// columns, top-to-bottom rows). Single-cell ranges canonicalize to a single cell
/// token (`A1`) when both bounds and absolute flags match; otherwise they format
/// with a colon (`A1:B2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RangeRef {
    /// Rectangular cell range with explicit corner flags, e.g. `A1:B2` or `$A$1:$B$2`.
    Cells {
        /// Top-left cell reference.
        start: CellRef,
        /// Bottom-right cell reference.
        end: CellRef,
    },
    /// Whole-column range, e.g. `A:C` or `$A:$C`.
    WholeColumns {
        /// Left column reference.
        start: ColumnRef,
        /// Right column reference.
        end: ColumnRef,
    },
    /// Whole-row range, e.g. `1:3` or `$1:$3`.
    WholeRows {
        /// Top row reference.
        start: RowRef,
        /// Bottom row reference.
        end: RowRef,
    },
}

impl RangeRef {
    /// Creates a single-cell range from a [`CellRef`].
    #[must_use]
    pub const fn single(cell: CellRef) -> Self {
        Self::Cells {
            start: cell,
            end: cell,
        }
    }

    /// Creates a rectangular cell range, requiring ascending bounds.
    pub fn cells(start: CellRef, end: CellRef) -> Result<Self, AddressError> {
        if start.addr().row() > end.addr().row() || start.addr().col() > end.addr().col() {
            return Err(AddressError::InvertedRange);
        }
        Ok(Self::Cells { start, end })
    }

    /// Creates a relative rectangular cell range from two coordinates.
    pub fn from_addrs(start: CellAddr, end: CellAddr) -> Result<Self, AddressError> {
        Self::cells(CellRef::new(start), CellRef::new(end))
    }

    /// Creates a whole-column range, requiring ascending column bounds.
    pub fn whole_columns(start: ColumnRef, end: ColumnRef) -> Result<Self, AddressError> {
        if start.col() > end.col() {
            return Err(AddressError::InvertedRange);
        }
        Ok(Self::WholeColumns { start, end })
    }

    /// Creates a whole-row range, requiring ascending row bounds.
    pub fn whole_rows(start: RowRef, end: RowRef) -> Result<Self, AddressError> {
        if start.row() > end.row() {
            return Err(AddressError::InvertedRange);
        }
        Ok(Self::WholeRows { start, end })
    }

    /// Parses a range in A1 syntax (`A1`, `A1:B2`, `A:C`, `1:3`, with optional `$`).
    pub fn parse_a1(input: &str) -> Result<Self, AddressError> {
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let Some((left, right)) = input.split_once(':') else {
            let cell = CellRef::parse_a1(input)?;
            return Ok(Self::single(cell));
        };
        if left.is_empty() || right.is_empty() || right.contains(':') {
            return Err(AddressError::InvalidRangeReference);
        }

        if is_row_token(left) && is_row_token(right) {
            return Self::whole_rows(RowRef::parse(left)?, RowRef::parse(right)?);
        }
        if is_column_token(left) && is_column_token(right) {
            return Self::whole_columns(ColumnRef::parse(left)?, ColumnRef::parse(right)?);
        }

        let left_cell = CellRef::parse_a1(left);
        let right_cell = CellRef::parse_a1(right);
        match (left_cell, right_cell) {
            (Ok(start), Ok(end)) => Self::cells(start, end),
            (Err(error), _) | (_, Err(error)) if is_bounds_error(&error) => Err(error),
            _ => Err(AddressError::InvalidRangeReference),
        }
    }

    /// Returns the top-left (minimum row, minimum column) cell coordinate of the bounds.
    #[must_use]
    pub const fn top_left(self) -> CellAddr {
        match self {
            Self::Cells { start, .. } => start.addr(),
            Self::WholeColumns { start, .. } => CellAddr {
                row: 1,
                col: start.col(),
            },
            Self::WholeRows { start, .. } => CellAddr {
                row: start.row(),
                col: 1,
            },
        }
    }

    /// Returns the bottom-right (maximum row, maximum column) cell coordinate of the bounds.
    #[must_use]
    pub const fn bottom_right(self) -> CellAddr {
        match self {
            Self::Cells { end, .. } => end.addr(),
            Self::WholeColumns { end, .. } => CellAddr {
                row: MAX_ROWS,
                col: end.col(),
            },
            Self::WholeRows { end, .. } => CellAddr {
                row: end.row(),
                col: MAX_COLS,
            },
        }
    }

    /// Returns whether this range spans whole columns (`A:C`).
    #[must_use]
    pub const fn is_whole_columns(self) -> bool {
        matches!(self, Self::WholeColumns { .. })
    }

    /// Returns whether this range spans whole rows (`1:3`).
    #[must_use]
    pub const fn is_whole_rows(self) -> bool {
        matches!(self, Self::WholeRows { .. })
    }

    /// Returns the number of rows covered by this range.
    #[must_use]
    pub const fn row_count(self) -> u32 {
        self.bottom_right().row() - self.top_left().row() + 1
    }

    /// Returns the number of columns covered by this range.
    #[must_use]
    pub const fn col_count(self) -> u32 {
        self.bottom_right().col() - self.top_left().col() + 1
    }

    /// Returns the number of cells covered by this range as a `u64`.
    ///
    /// Whole-column and whole-row ranges expand to the full worksheet bounds.
    #[must_use]
    pub const fn cell_count(self) -> u64 {
        self.row_count() as u64 * self.col_count() as u64
    }

    /// Returns whether `addr` lies inside this range (inclusive of both bounds).
    #[must_use]
    pub const fn contains(self, addr: CellAddr) -> bool {
        let top = self.top_left();
        let bottom = self.bottom_right();
        addr.row() >= top.row()
            && addr.row() <= bottom.row()
            && addr.col() >= top.col()
            && addr.col() <= bottom.col()
    }
}

fn strip_optional_dollar(token: &str) -> &str {
    token.strip_prefix('$').unwrap_or(token)
}

fn is_row_token(token: &str) -> bool {
    let digits = strip_optional_dollar(token);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_column_token(token: &str) -> bool {
    let letters = strip_optional_dollar(token);
    !letters.is_empty() && letters.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn is_bounds_error(error: &AddressError) -> bool {
    matches!(
        error,
        AddressError::RowOutOfBounds { .. }
            | AddressError::ColumnOutOfBounds { .. }
            | AddressError::NumericOverflow
    )
}

impl fmt::Display for RangeRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cells { start, end } => {
                if start == end {
                    write!(formatter, "{start}")
                } else {
                    write!(formatter, "{start}:{end}")
                }
            }
            Self::WholeColumns { start, end } => write!(formatter, "{start}:{end}"),
            Self::WholeRows { start, end } => write!(formatter, "{start}:{end}"),
        }
    }
}

impl FromStr for RangeRef {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse_a1(input)
    }
}

/// A validated Excel sheet name.
///
/// `Display` prints the raw sheet name. Use [`Self::formula_token`] to obtain the
/// properly quoted and escaped token used in formula/reference syntax.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SheetName(String);

impl SheetName {
    /// Validates and creates a sheet name according to Excel's naming rules.
    pub fn new(name: impl Into<String>) -> Result<Self, SheetNameError> {
        let name = name.into();
        if name.is_empty() {
            return Err(SheetNameError::Empty);
        }
        let length = name.chars().count();
        if length > MAX_SHEET_NAME_LEN {
            return Err(SheetNameError::TooLong { length });
        }
        if name.starts_with('\'') || name.ends_with('\'') {
            return Err(SheetNameError::LeadingOrTrailingApostrophe);
        }
        for ch in name.chars() {
            let forbidden =
                matches!(ch, ':' | '\\' | '/' | '?' | '*' | '[' | ']') || ch.is_control();
            if forbidden {
                return Err(SheetNameError::ForbiddenCharacter(ch));
            }
        }
        Ok(Self(name))
    }

    /// Returns the raw sheet name without formula quoting.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes the sheet name and returns the raw string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    /// Returns whether canonical formula formatting must single-quote this name.
    #[must_use]
    pub fn needs_quoting(&self) -> bool {
        !is_simple_unquoted_sheet_name(&self.0)
            || CellAddr::parse_a1(&self.0).is_ok()
            || self.0.eq_ignore_ascii_case("TRUE")
            || self.0.eq_ignore_ascii_case("FALSE")
    }

    /// Formats the sheet name for formula syntax, quoting and escaping when required.
    ///
    /// Apostrophes inside a quoted name are doubled: `It's` becomes `'It''s'`.
    #[must_use]
    pub fn formula_token(&self) -> String {
        if !self.needs_quoting() {
            return self.0.clone();
        }
        let mut out = String::with_capacity(self.0.len() + 2);
        out.push('\'');
        for ch in self.0.chars() {
            out.push(ch);
            if ch == '\'' {
                out.push('\'');
            }
        }
        out.push('\'');
        out
    }
}

impl fmt::Display for SheetName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn is_simple_unquoted_sheet_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

/// A single sheet qualifier or a 3D sheet span (`Sheet1:Sheet3`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SheetQualifier {
    /// Reference to one sheet (`Sheet1` or `'It''s'`).
    Single(SheetName),
    /// 3D reference spanning an inclusive range of sheets (`Sheet1:Sheet3`).
    Range3D {
        /// First sheet in the span.
        start: SheetName,
        /// Last sheet in the span.
        end: SheetName,
    },
}

impl SheetQualifier {
    /// Creates a single-sheet qualifier.
    #[must_use]
    pub fn single(sheet: SheetName) -> Self {
        Self::Single(sheet)
    }

    /// Creates a 3D qualifier spanning `start..=end`.
    #[must_use]
    pub fn range_3d(start: SheetName, end: SheetName) -> Self {
        Self::Range3D { start, end }
    }

    /// Returns the first (or only) sheet name.
    #[must_use]
    pub fn start_sheet(&self) -> &SheetName {
        match self {
            Self::Single(sheet) => sheet,
            Self::Range3D { start, .. } => start,
        }
    }

    /// Returns the ending sheet name for a 3D qualifier, or `None` for a single sheet.
    #[must_use]
    pub fn end_sheet(&self) -> Option<&SheetName> {
        match self {
            Self::Single(_) => None,
            Self::Range3D { end, .. } => Some(end),
        }
    }

    /// Returns whether this is a 3D sheet span.
    #[must_use]
    pub const fn is_3d(&self) -> bool {
        matches!(self, Self::Range3D { .. })
    }

    /// Parses a sheet qualifier prefix and returns it with the remaining reference text.
    ///
    /// The returned remainder begins immediately after the `!` separator and is not
    /// yet validated as a cell or range reference.
    pub fn parse_prefix(input: &str) -> Result<(Self, &str), AddressError> {
        if input.is_empty() {
            return Err(AddressError::Empty);
        }
        let (first, rest) = parse_sheet_token(input)?;
        if let Some(after_bang) = rest.strip_prefix('!') {
            return Ok((Self::Single(first), after_bang));
        }
        if let Some(after_colon) = rest.strip_prefix(':') {
            let (second, rest) = parse_sheet_token(after_colon)?;
            let Some(after_bang) = rest.strip_prefix('!') else {
                return Err(AddressError::InvalidSheetReference);
            };
            return Ok((
                Self::Range3D {
                    start: first,
                    end: second,
                },
                after_bang,
            ));
        }
        Err(AddressError::InvalidSheetReference)
    }
}

impl fmt::Display for SheetQualifier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Single(sheet) => formatter.write_str(&sheet.formula_token()),
            Self::Range3D { start, end } => {
                write!(
                    formatter,
                    "{}:{}",
                    start.formula_token(),
                    end.formula_token()
                )
            }
        }
    }
}

fn parse_sheet_token(input: &str) -> Result<(SheetName, &str), AddressError> {
    if let Some(rest) = input.strip_prefix('\'') {
        let mut raw = String::new();
        let mut iter = rest.char_indices().peekable();
        let mut closed_end = None;
        while let Some((index, ch)) = iter.next() {
            if ch == '\'' {
                if matches!(iter.peek(), Some(&(_, '\''))) {
                    iter.next();
                    raw.push('\'');
                } else {
                    closed_end = Some(index + ch.len_utf8());
                    break;
                }
            } else {
                raw.push(ch);
            }
        }
        let Some(end) = closed_end else {
            return Err(AddressError::InvalidSheetReference);
        };
        let sheet = SheetName::new(raw).map_err(AddressError::InvalidSheetName)?;
        Ok((sheet, &rest[end..]))
    } else {
        let end = input.find(['!', ':']).unwrap_or(input.len());
        let token = &input[..end];
        if token.is_empty() {
            return Err(AddressError::InvalidSheetReference);
        }
        if !is_simple_unquoted_sheet_name(token) {
            return Err(AddressError::UnquotedSheetName);
        }
        let sheet = SheetName::new(token).map_err(AddressError::InvalidSheetName)?;
        if sheet.needs_quoting() {
            return Err(AddressError::UnquotedSheetName);
        }
        Ok((sheet, &input[end..]))
    }
}

/// A sheet-qualified cell reference, optionally spanning multiple sheets (`Sheet1:Sheet3!A1`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QualifiedCellRef {
    sheet: SheetQualifier,
    cell: CellRef,
}

impl QualifiedCellRef {
    /// Creates a reference qualified by a single sheet.
    #[must_use]
    pub fn new(sheet: SheetName, cell: CellRef) -> Self {
        Self {
            sheet: SheetQualifier::Single(sheet),
            cell,
        }
    }

    /// Creates a 3D reference spanning `start..=end` with the given cell.
    #[must_use]
    pub fn three_d(start: SheetName, end: SheetName, cell: CellRef) -> Self {
        Self {
            sheet: SheetQualifier::Range3D { start, end },
            cell,
        }
    }

    /// Creates a reference with an explicit [`SheetQualifier`].
    #[must_use]
    pub fn with_qualifier(sheet: SheetQualifier, cell: CellRef) -> Self {
        Self { sheet, cell }
    }

    /// Returns the sheet qualifier.
    #[must_use]
    pub fn sheet(&self) -> &SheetQualifier {
        &self.sheet
    }

    /// Returns the cell reference without the sheet qualifier.
    #[must_use]
    pub fn cell(&self) -> CellRef {
        self.cell
    }

    /// Parses a sheet-qualified cell reference such as `'It''s'!$A$1` or `Sheet1:Sheet3!B2`.
    pub fn parse(input: &str) -> Result<Self, AddressError> {
        let (sheet, rest) = SheetQualifier::parse_prefix(input)?;
        if rest.is_empty() {
            return Err(AddressError::InvalidSheetReference);
        }
        let cell = CellRef::parse_a1(rest)?;
        Ok(Self { sheet, cell })
    }

    /// Parses a sheet-qualified cell reference; same as [`Self::parse`].
    pub fn parse_a1(input: &str) -> Result<Self, AddressError> {
        Self::parse(input)
    }
}

impl fmt::Display for QualifiedCellRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}!{}", self.sheet, self.cell)
    }
}

impl FromStr for QualifiedCellRef {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// A sheet-qualified range reference, optionally spanning multiple sheets.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QualifiedRangeRef {
    sheet: SheetQualifier,
    range: RangeRef,
}

impl QualifiedRangeRef {
    /// Creates a range reference qualified by a single sheet.
    #[must_use]
    pub fn new(sheet: SheetName, range: RangeRef) -> Self {
        Self {
            sheet: SheetQualifier::Single(sheet),
            range,
        }
    }

    /// Creates a 3D range reference spanning `start..=end` with the given range.
    #[must_use]
    pub fn three_d(start: SheetName, end: SheetName, range: RangeRef) -> Self {
        Self {
            sheet: SheetQualifier::Range3D { start, end },
            range,
        }
    }

    /// Creates a range reference with an explicit [`SheetQualifier`].
    #[must_use]
    pub fn with_qualifier(sheet: SheetQualifier, range: RangeRef) -> Self {
        Self { sheet, range }
    }

    /// Returns the sheet qualifier.
    #[must_use]
    pub fn sheet(&self) -> &SheetQualifier {
        &self.sheet
    }

    /// Returns the range without the sheet qualifier.
    #[must_use]
    pub fn range(&self) -> RangeRef {
        self.range
    }

    /// Parses a sheet-qualified range reference such as `Sheet1!A1:B2` or `Sheet1!A:C`.
    pub fn parse(input: &str) -> Result<Self, AddressError> {
        let (sheet, rest) = SheetQualifier::parse_prefix(input)?;
        if rest.is_empty() {
            return Err(AddressError::InvalidSheetReference);
        }
        let range = RangeRef::parse_a1(rest)?;
        Ok(Self { sheet, range })
    }

    /// Parses a sheet-qualified range reference; same as [`Self::parse`].
    pub fn parse_a1(input: &str) -> Result<Self, AddressError> {
        Self::parse(input)
    }
}

impl fmt::Display for QualifiedRangeRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}!{}", self.sheet, self.range)
    }
}

impl FromStr for QualifiedRangeRef {
    type Err = AddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

#[cfg(test)]
mod tests;
