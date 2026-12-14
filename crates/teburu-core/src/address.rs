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
            (Err(error), _) if is_bounds_error(&error) => Err(error),
            (_, Err(error)) if is_bounds_error(&error) => Err(error),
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
mod tests {
    use super::{
        AddressError, CellAddr, CellRef, ColumnRef, MAX_COLS, MAX_ROWS, MAX_SHEET_NAME_LEN,
        QualifiedCellRef, QualifiedRangeRef, RangeRef, RowRef, SheetName, SheetNameError,
        SheetQualifier, column_from_letters, column_to_letters,
    };
    use std::str::FromStr;

    fn addr(a1: &str) -> CellAddr {
        CellAddr::parse_a1(a1).expect("valid test address")
    }

    fn sheet(name: &str) -> SheetName {
        SheetName::new(name).expect("valid test sheet name")
    }

    #[test]
    fn excel_grid_limits_match_excel() {
        assert_eq!(MAX_ROWS, 1_048_576);
        assert_eq!(MAX_COLS, 16_384);
        assert_eq!(MAX_SHEET_NAME_LEN, 31);
        assert_eq!(column_to_letters(MAX_COLS).expect("XFD"), "XFD");
        assert_eq!(addr("XFD1048576").row(), MAX_ROWS);
        assert_eq!(addr("XFD1048576").col(), MAX_COLS);
    }

    #[test]
    fn cell_addr_validates_bounds() {
        assert_eq!(CellAddr::new(1, 1).expect("A1").to_a1(), "A1");
        assert_eq!(
            CellAddr::new(MAX_ROWS, MAX_COLS)
                .expect("bottom-right")
                .to_a1(),
            "XFD1048576"
        );
        assert_eq!(
            CellAddr::new(0, 1),
            Err(AddressError::RowOutOfBounds { row: 0 })
        );
        assert_eq!(
            CellAddr::new(MAX_ROWS + 1, 1),
            Err(AddressError::RowOutOfBounds { row: MAX_ROWS + 1 })
        );
        assert_eq!(
            CellAddr::new(1, 0),
            Err(AddressError::ColumnOutOfBounds { col: 0 })
        );
        assert_eq!(
            CellAddr::new(1, MAX_COLS + 1),
            Err(AddressError::ColumnOutOfBounds { col: MAX_COLS + 1 })
        );
    }

    #[test]
    fn cell_addr_zero_based_round_trip() {
        let a1 = CellAddr::from_zero_based(0, 0).expect("A1");
        assert_eq!(a1, addr("A1"));
        assert_eq!(a1.to_zero_based(), (0, 0));
        let br = CellAddr::from_zero_based(MAX_ROWS - 1, MAX_COLS - 1).expect("XFD1048576");
        assert_eq!(br.to_zero_based(), (MAX_ROWS - 1, MAX_COLS - 1));
        assert_eq!(
            CellAddr::from_zero_based(MAX_ROWS, 0),
            Err(AddressError::RowOutOfBounds { row: MAX_ROWS + 1 })
        );
        assert_eq!(
            CellAddr::from_zero_based(0, MAX_COLS),
            Err(AddressError::ColumnOutOfBounds { col: MAX_COLS + 1 })
        );
        assert_eq!(
            CellAddr::from_zero_based(u32::MAX, u32::MAX),
            Err(AddressError::RowOutOfBounds { row: u32::MAX })
        );
    }

    #[test]
    fn column_letters_known_values() {
        let cases = [
            (1, "A"),
            (2, "B"),
            (26, "Z"),
            (27, "AA"),
            (28, "AB"),
            (52, "AZ"),
            (53, "BA"),
            (702, "ZZ"),
            (703, "AAA"),
            (16384, "XFD"),
        ];
        for (number, letters) in cases {
            assert_eq!(column_to_letters(number).expect("in range"), letters);
            assert_eq!(column_from_letters(letters).expect("valid"), number);
            assert_eq!(
                column_from_letters(&letters.to_ascii_lowercase()).expect("case-insensitive"),
                number
            );
        }
        assert_eq!(
            column_to_letters(0),
            Err(AddressError::ColumnOutOfBounds { col: 0 })
        );
        assert_eq!(
            column_to_letters(MAX_COLS + 1),
            Err(AddressError::ColumnOutOfBounds { col: MAX_COLS + 1 })
        );
        assert_eq!(
            column_from_letters("XFE"),
            Err(AddressError::ColumnOutOfBounds { col: 16_385 })
        );
        assert_eq!(
            column_from_letters(""),
            Err(AddressError::InvalidColumnReference)
        );
        assert_eq!(
            column_from_letters("A1"),
            Err(AddressError::InvalidColumnReference)
        );
        assert_eq!(
            column_from_letters("ZZZZ"),
            Err(AddressError::ColumnOutOfBounds { col: 18_278 })
        );
        assert_eq!(
            column_from_letters("AAAA"),
            Err(AddressError::ColumnOutOfBounds { col: 18_279 })
        );
        assert_eq!(
            column_from_letters("ZZZZZZZZ"),
            Err(AddressError::ColumnOutOfBounds { col: 18_278 })
        );
    }

    #[test]
    fn every_column_round_trips() {
        for col in 1..=MAX_COLS {
            let letters = column_to_letters(col).expect("valid column");
            assert_eq!(column_from_letters(&letters).expect("round trip"), col);
        }
    }

    #[test]
    fn cell_addr_parse_and_format() {
        assert_eq!(addr("A1").row(), 1);
        assert_eq!(addr("a1").to_a1(), "A1");
        assert_eq!(addr("Z1").col(), 26);
        assert_eq!(addr("AA1").col(), 27);
        assert_eq!(addr("XFD1048576").col(), 16_384);
        assert_eq!(addr("b2").to_a1(), "B2");
        assert_eq!(addr("XFD1048576").to_string(), "XFD1048576");

        for invalid in [
            "", "$A$1", "A", "1", "A0", "A01", "A1048577", "XFE1", "A 1", "A-1",
        ] {
            assert!(
                CellAddr::parse_a1(invalid).is_err(),
                "{invalid:?} should be rejected"
            );
        }
        assert_eq!(
            CellAddr::parse_a1("XFE1"),
            Err(AddressError::ColumnOutOfBounds { col: 16_385 })
        );
        assert_eq!(
            CellAddr::parse_a1("A1048577"),
            Err(AddressError::RowOutOfBounds { row: 1_048_577 })
        );
    }

    #[test]
    fn cell_ref_absolute_flags() {
        let cases = [
            ("A1", false, false),
            ("$A1", true, false),
            ("A$1", false, true),
            ("$A$1", true, true),
            ("a1", false, false),
        ];
        for (text, col_abs, row_abs) in cases {
            let parsed = CellRef::parse_a1(text).expect("valid cell ref");
            assert_eq!(parsed.addr(), addr("A1"));
            assert_eq!(parsed.col_absolute(), col_abs, "col flag for {text}");
            assert_eq!(parsed.row_absolute(), row_abs, "row flag for {text}");
            assert_eq!(parsed.is_absolute(), col_abs && row_abs);
        }

        let base = addr("B3");
        assert_eq!(CellRef::new(base).to_a1(), "B3");
        assert_eq!(CellRef::absolute(base).to_a1(), "$B$3");
        assert_eq!(CellRef::with_absolute(base, true, false).to_a1(), "$B3");
        assert_eq!(CellRef::with_absolute(base, false, true).to_a1(), "B$3");
        assert_eq!(
            CellRef::new(base)
                .with_col_absolute(true)
                .with_row_absolute(true)
                .to_a1(),
            "$B$3"
        );
        assert_eq!(CellRef::from(base), CellRef::new(base));
        assert_eq!(CellRef::parse_a1("$B$3"), Ok(CellRef::absolute(base)));
        assert_eq!(
            CellRef::parse_a1("b$3"),
            Ok(CellRef::with_absolute(base, false, true))
        );

        for invalid in ["", "$", "$$A1", "$A$$1", "A1$", "$1", "A$", "A0", "XFE1"] {
            assert!(
                CellRef::parse_a1(invalid).is_err(),
                "{invalid:?} should be rejected"
            );
        }
    }

    #[test]
    fn column_and_row_refs_parse_and_format() {
        assert_eq!(ColumnRef::parse("A").expect("A").col(), 1);
        assert!(!ColumnRef::parse("A").expect("A").absolute());
        assert_eq!(ColumnRef::parse("$A").expect("$A").to_excel(), "$A");
        assert_eq!(
            ColumnRef::with_absolute(3, true).expect("C").to_string(),
            "$C"
        );
        assert_eq!(
            ColumnRef::new(0),
            Err(AddressError::ColumnOutOfBounds { col: 0 })
        );
        assert_eq!(
            ColumnRef::parse("$"),
            Err(AddressError::InvalidColumnReference)
        );
        assert_eq!(
            ColumnRef::parse("A1"),
            Err(AddressError::InvalidColumnReference)
        );

        assert_eq!(RowRef::parse("3").expect("3").row(), 3);
        assert!(!RowRef::parse("3").expect("3").absolute());
        assert_eq!(RowRef::parse("$3").expect("$3").to_excel(), "$3");
        assert_eq!(
            RowRef::with_absolute(MAX_ROWS, true).expect("max").row(),
            MAX_ROWS
        );
        assert_eq!(RowRef::new(0), Err(AddressError::RowOutOfBounds { row: 0 }));
        assert_eq!(
            RowRef::new(MAX_ROWS + 1),
            Err(AddressError::RowOutOfBounds { row: MAX_ROWS + 1 })
        );
        assert_eq!(RowRef::parse("$"), Err(AddressError::InvalidRowReference));
        assert_eq!(RowRef::parse("01"), Err(AddressError::InvalidRowReference));
        assert_eq!(RowRef::parse("A1"), Err(AddressError::InvalidRowReference));
    }

    #[test]
    fn range_ref_cells_parse_format_and_bounds() {
        let range = RangeRef::parse_a1("A1:B2").expect("range");
        assert_eq!(range.top_left(), addr("A1"));
        assert_eq!(range.bottom_right(), addr("B2"));
        assert_eq!(range.row_count(), 2);
        assert_eq!(range.col_count(), 2);
        assert_eq!(range.cell_count(), 4);
        assert_eq!(range.to_string(), "A1:B2");
        assert!(!range.is_whole_columns());
        assert!(!range.is_whole_rows());
        assert!(range.contains(addr("A1")));
        assert!(range.contains(addr("B2")));
        assert!(!range.contains(addr("C2")));

        let absolute = RangeRef::parse_a1("$A$1:$B$2").expect("absolute range");
        assert_eq!(absolute.to_string(), "$A$1:$B$2");
        assert_eq!(
            absolute,
            RangeRef::cells(CellRef::absolute(addr("A1")), CellRef::absolute(addr("B2")))
                .expect("valid range")
        );

        let single = RangeRef::parse_a1("C3").expect("single");
        assert_eq!(single.to_string(), "C3");
        assert_eq!(single.top_left(), addr("C3"));
        assert_eq!(single.row_count(), 1);
        assert_eq!(single.col_count(), 1);
        assert_eq!(single.cell_count(), 1);
        assert_eq!(
            RangeRef::parse_a1("C3:C3").expect("explicit single"),
            single
        );
        assert_eq!(single.to_string(), "C3");

        let mixed_flags = RangeRef::parse_a1("$A1:B$2").expect("mixed flags");
        assert_eq!(mixed_flags.to_string(), "$A1:B$2");
        assert_eq!(
            RangeRef::parse_a1("a1:b2").expect("lowercase").to_string(),
            "A1:B2"
        );

        assert_eq!(
            RangeRef::parse_a1("B2:A1"),
            Err(AddressError::InvertedRange)
        );
        assert_eq!(
            RangeRef::parse_a1("A2:A1"),
            Err(AddressError::InvertedRange)
        );
        assert_eq!(RangeRef::parse_a1("C:A"), Err(AddressError::InvertedRange));
        assert_eq!(RangeRef::parse_a1("3:1"), Err(AddressError::InvertedRange));
        assert_eq!(RangeRef::parse_a1(""), Err(AddressError::Empty));
        assert_eq!(
            RangeRef::parse_a1("A1:"),
            Err(AddressError::InvalidRangeReference)
        );
        assert_eq!(
            RangeRef::parse_a1("A1:B2:C3"),
            Err(AddressError::InvalidRangeReference)
        );
        assert_eq!(
            RangeRef::parse_a1("A1:B"),
            Err(AddressError::InvalidRangeReference)
        );
        assert_eq!(
            RangeRef::parse_a1("1:A"),
            Err(AddressError::InvalidRangeReference)
        );
        assert_eq!(
            RangeRef::parse_a1("A1:XFE2"),
            Err(AddressError::ColumnOutOfBounds { col: 16_385 })
        );
        assert_eq!(
            RangeRef::parse_a1("A1:A1048577"),
            Err(AddressError::RowOutOfBounds { row: 1_048_577 })
        );
    }

    #[test]
    fn range_ref_whole_columns_and_rows() {
        let cols = RangeRef::parse_a1("A:C").expect("whole columns");
        assert!(cols.is_whole_columns());
        assert!(!cols.is_whole_rows());
        assert_eq!(cols.to_string(), "A:C");
        assert_eq!(cols.top_left(), addr("A1"));
        assert_eq!(cols.bottom_right(), addr("C1048576"));
        assert_eq!(cols.row_count(), MAX_ROWS);
        assert_eq!(cols.col_count(), 3);
        assert_eq!(cols.cell_count(), 3 * u64::from(MAX_ROWS));
        assert!(cols.contains(addr("B500")));
        assert!(!cols.contains(addr("D1")));

        let abs_cols = RangeRef::parse_a1("$A:$C").expect("absolute columns");
        assert_eq!(abs_cols.to_string(), "$A:$C");
        assert_eq!(
            abs_cols,
            RangeRef::whole_columns(
                ColumnRef::with_absolute(1, true).expect("A"),
                ColumnRef::with_absolute(3, true).expect("C")
            )
            .expect("valid")
        );

        let rows = RangeRef::parse_a1("1:3").expect("whole rows");
        assert!(rows.is_whole_rows());
        assert!(!rows.is_whole_columns());
        assert_eq!(rows.to_string(), "1:3");
        assert_eq!(rows.top_left(), addr("A1"));
        assert_eq!(rows.bottom_right(), addr("XFD3"));
        assert_eq!(rows.row_count(), 3);
        assert_eq!(rows.col_count(), MAX_COLS);
        assert_eq!(rows.cell_count(), 3 * u64::from(MAX_COLS));
        assert!(rows.contains(addr("XFD2")));
        assert!(!rows.contains(addr("A4")));

        let abs_rows = RangeRef::parse_a1("$1:$3").expect("absolute rows");
        assert_eq!(abs_rows.to_string(), "$1:$3");
        assert_eq!(
            abs_rows,
            RangeRef::whole_rows(
                RowRef::with_absolute(1, true).expect("1"),
                RowRef::with_absolute(3, true).expect("3")
            )
            .expect("valid")
        );

        assert_eq!(
            RangeRef::parse_a1("A:A").expect("single col").to_string(),
            "A:A"
        );
        assert_eq!(
            RangeRef::parse_a1("1:1").expect("single row").to_string(),
            "1:1"
        );
        assert_eq!(
            RangeRef::parse_a1("XFD:XFD").expect("last col").col_count(),
            1
        );
        assert_eq!(
            RangeRef::parse_a1("XFE:XFE"),
            Err(AddressError::ColumnOutOfBounds { col: 16_385 })
        );
        assert_eq!(
            RangeRef::parse_a1("1:1048577"),
            Err(AddressError::RowOutOfBounds { row: 1_048_577 })
        );

        let from_addrs = RangeRef::from_addrs(addr("B2"), addr("C4")).expect("valid range");
        assert!(from_addrs.contains(addr("C4")));
        assert_eq!(
            RangeRef::from_addrs(addr("C4"), addr("B2")),
            Err(AddressError::InvertedRange)
        );
        assert_eq!(
            RangeRef::whole_columns(ColumnRef::new(3).expect("C"), ColumnRef::new(1).expect("A")),
            Err(AddressError::InvertedRange)
        );
        assert_eq!(
            RangeRef::whole_rows(RowRef::new(3).expect("3"), RowRef::new(1).expect("1")),
            Err(AddressError::InvertedRange)
        );
    }

    #[test]
    fn sheet_name_validation_follows_excel_rules() {
        let max_length_name = "a".repeat(MAX_SHEET_NAME_LEN);
        for valid in [
            "Sheet1",
            "It's",
            "Sales 2024",
            "Hi!",
            "A_B.C",
            "_private",
            max_length_name.as_str(),
        ] {
            assert!(SheetName::new(valid).is_ok(), "{valid:?} should be valid");
        }
        assert_eq!(SheetName::new(""), Err(SheetNameError::Empty));
        assert_eq!(
            SheetName::new("a".repeat(MAX_SHEET_NAME_LEN + 1)),
            Err(SheetNameError::TooLong {
                length: MAX_SHEET_NAME_LEN + 1
            })
        );
        for ch in [':', '\\', '/', '?', '*', '[', ']', '\n', '\t'] {
            let name = format!("bad{ch}name");
            assert_eq!(
                SheetName::new(name),
                Err(SheetNameError::ForbiddenCharacter(ch))
            );
        }
        assert_eq!(
            SheetName::new("'leading"),
            Err(SheetNameError::LeadingOrTrailingApostrophe)
        );
        assert_eq!(
            SheetName::new("trailing'"),
            Err(SheetNameError::LeadingOrTrailingApostrophe)
        );
    }

    #[test]
    fn sheet_name_quoting_and_escaping() {
        let cases = [
            ("Sheet1", false, "Sheet1"),
            ("_hidden", false, "_hidden"),
            ("Sheet.1", false, "Sheet.1"),
            ("Sheet 1", true, "'Sheet 1'"),
            ("It's", true, "'It''s'"),
            ("A1", true, "'A1'"),
            ("TRUE", true, "'TRUE'"),
            ("false", true, "'false'"),
            ("Hi!", true, "'Hi!'"),
            ("Données", true, "'Données'"),
            ("2024", true, "'2024'"),
            ("1Sheet", true, "'1Sheet'"),
        ];
        for (raw, quoted, token) in cases {
            let name = sheet(raw);
            assert_eq!(name.needs_quoting(), quoted, "needs_quoting for {raw:?}");
            assert_eq!(name.formula_token(), token, "formula_token for {raw:?}");
            assert_eq!(name.to_string(), raw);
            assert_eq!(name.as_str(), raw);
            assert_eq!(name.clone().into_string(), raw);
        }
    }

    #[test]
    fn sheet_qualifier_parse_and_display() {
        let (single, rest) = SheetQualifier::parse_prefix("Sheet1!A1").expect("single prefix");
        assert_eq!(single, SheetQualifier::single(sheet("Sheet1")));
        assert!(!single.is_3d());
        assert_eq!(single.start_sheet().as_str(), "Sheet1");
        assert!(single.end_sheet().is_none());
        assert_eq!(rest, "A1");
        assert_eq!(single.to_string(), "Sheet1");

        let (escaped, rest) = SheetQualifier::parse_prefix("'It''s'!$A$1").expect("quoted prefix");
        assert_eq!(escaped.to_string(), "'It''s'");
        assert_eq!(escaped.start_sheet().as_str(), "It's");
        assert_eq!(rest, "$A$1");

        let (three_d, rest) = SheetQualifier::parse_prefix("Sheet1:Sheet3!A1").expect("3d prefix");
        assert_eq!(
            three_d,
            SheetQualifier::range_3d(sheet("Sheet1"), sheet("Sheet3"))
        );
        assert!(three_d.is_3d());
        assert_eq!(three_d.start_sheet().as_str(), "Sheet1");
        assert_eq!(three_d.end_sheet().map(SheetName::as_str), Some("Sheet3"));
        assert_eq!(three_d.to_string(), "Sheet1:Sheet3");
        assert_eq!(rest, "A1");

        let (quoted_3d, rest) =
            SheetQualifier::parse_prefix("'Jan 1':'Jan 3'!B2").expect("quoted 3d");
        assert_eq!(quoted_3d.to_string(), "'Jan 1':'Jan 3'");
        assert_eq!(rest, "B2");

        let (bang_name, rest) = SheetQualifier::parse_prefix("'Hi!'!A1").expect("bang sheet");
        assert_eq!(bang_name.start_sheet().as_str(), "Hi!");
        assert_eq!(rest, "A1");

        for invalid in [
            "",
            "Sheet1",
            "Sheet1:",
            "'unterminated!A1",
            "My Sheet!A1",
            "A1!B2",
        ] {
            assert!(
                SheetQualifier::parse_prefix(invalid).is_err(),
                "{invalid:?} should fail"
            );
        }
        assert_eq!(
            SheetQualifier::parse_prefix("'bad[name'!A1"),
            Err(AddressError::InvalidSheetName(
                SheetNameError::ForbiddenCharacter('[')
            ))
        );
    }

    #[test]
    fn qualified_cell_ref_parse_format_round_trip() {
        let cases = [
            ("Sheet1!A1", "Sheet1!A1"),
            ("Sheet1!$A$1", "Sheet1!$A$1"),
            ("'It''s'!$A$1", "'It''s'!$A$1"),
            ("'A1'!B2", "'A1'!B2"),
            ("'Sales 2024'!C3", "'Sales 2024'!C3"),
            ("'Hi!'!D4", "'Hi!'!D4"),
            ("Sheet_1!a1", "Sheet_1!A1"),
            ("Sheet.1!$b3", "Sheet.1!$B3"),
            ("Sheet1:Sheet3!A1", "Sheet1:Sheet3!A1"),
            ("'Jan 1':'Jan 3'!$A$1", "'Jan 1':'Jan 3'!$A$1"),
        ];
        for (input, canonical) in cases {
            let parsed = QualifiedCellRef::parse(input).expect("valid qualified cell");
            assert_eq!(parsed.to_string(), canonical, "format {input}");
            assert_eq!(
                QualifiedCellRef::parse(&parsed.to_string()).expect("round trip"),
                parsed
            );
            assert_eq!(QualifiedCellRef::from_str(input).expect("FromStr"), parsed);
        }

        let sheet1 = sheet("Sheet1");
        let manual = QualifiedCellRef::new(sheet1.clone(), CellRef::absolute(addr("A1")));
        assert_eq!(manual.to_string(), "Sheet1!$A$1");
        let three_d = QualifiedCellRef::three_d(sheet1, sheet("Sheet3"), CellRef::new(addr("B2")));
        assert_eq!(three_d.to_string(), "Sheet1:Sheet3!B2");
        assert_eq!(three_d.sheet().start_sheet().as_str(), "Sheet1");
        assert_eq!(three_d.cell(), CellRef::new(addr("B2")));
        let explicit = QualifiedCellRef::with_qualifier(
            SheetQualifier::single(sheet("Data")),
            CellRef::new(addr("A1")),
        );
        assert_eq!(explicit.to_string(), "Data!A1");

        for invalid in [
            "Sheet1!",
            "!A1",
            "Sheet1!A0",
            "Sheet1!XFE1",
            "Sheet1!A1:B2",
            "My Sheet!A1",
            "A1!B2",
            "'It's'!A1",
            "Sheet1!$A$",
            "Sheet1:A1",
        ] {
            assert!(
                QualifiedCellRef::parse(invalid).is_err(),
                "{invalid:?} should fail"
            );
        }
        assert_eq!(
            QualifiedCellRef::parse("A1!B2"),
            Err(AddressError::UnquotedSheetName)
        );
    }

    #[test]
    fn qualified_range_ref_parse_format_round_trip() {
        let cases = [
            ("Sheet1!A1:B2", "Sheet1!A1:B2"),
            ("Sheet1!$A$1:$B$2", "Sheet1!$A$1:$B$2"),
            ("'It''s'!$A$1:$B$2", "'It''s'!$A$1:$B$2"),
            ("'Sales 2024'!A1", "'Sales 2024'!A1"),
            ("Sheet2!A:C", "Sheet2!A:C"),
            ("Sheet2!$A:$C", "Sheet2!$A:$C"),
            ("'Data 2024'!1:3", "'Data 2024'!1:3"),
            ("'Data 2024'!$1:$3", "'Data 2024'!$1:$3"),
            ("Sheet1:Sheet3!A1:B2", "Sheet1:Sheet3!A1:B2"),
            ("'Jan 1':'Jan 3'!A1", "'Jan 1':'Jan 3'!A1"),
            ("Sheet1!a1:b2", "Sheet1!A1:B2"),
        ];
        for (input, canonical) in cases {
            let parsed = QualifiedRangeRef::parse(input).expect("valid qualified range");
            assert_eq!(parsed.to_string(), canonical, "format {input}");
            assert_eq!(
                QualifiedRangeRef::parse(&parsed.to_string()).expect("round trip"),
                parsed
            );
            assert_eq!(QualifiedRangeRef::from_str(input).expect("FromStr"), parsed);
        }

        let manual =
            QualifiedRangeRef::new(sheet("Sheet1"), RangeRef::parse_a1("A1:B2").expect("range"));
        assert_eq!(manual.range().to_string(), "A1:B2");
        assert_eq!(manual.sheet().start_sheet().as_str(), "Sheet1");
        let three_d = QualifiedRangeRef::three_d(
            sheet("Jan 1"),
            sheet("Jan 3"),
            RangeRef::parse_a1("$A$1:$A$5").expect("range"),
        );
        assert_eq!(three_d.to_string(), "'Jan 1':'Jan 3'!$A$1:$A$5");

        for invalid in [
            "Sheet1!",
            "!A1:B2",
            "Sheet1!B2:A1",
            "Sheet1!A1:B2:C3",
            "My Sheet!A1:B2",
            "Sheet1!XFE1:XFE2",
        ] {
            assert!(
                QualifiedRangeRef::parse(invalid).is_err(),
                "{invalid:?} should fail"
            );
        }
    }

    #[test]
    fn property_round_trips_for_generated_references() {
        // Deterministic pseudo-random generation of addresses, flags, and ranges.
        let mut seed: u64 = 0x1234_5678_9abc_def0;
        let mut next = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 16) as u32
        };
        let names = [
            sheet("Sheet1"),
            sheet("Sales 2024"),
            sheet("It's"),
            sheet("A1"),
            sheet("Données"),
        ];
        for index in 0..200u32 {
            let row1 = 1 + next() % MAX_ROWS;
            let row2 = 1 + next() % MAX_ROWS;
            let col1 = 1 + next() % MAX_COLS;
            let col2 = 1 + next() % MAX_COLS;
            let start = CellAddr::new(row1.min(row2), col1.min(col2)).expect("in bounds");
            let end = CellAddr::new(row1.max(row2), col1.max(col2)).expect("in bounds");
            let col_abs1 = next() % 2 == 0;
            let row_abs1 = next() % 2 == 0;
            let col_abs2 = next() % 2 == 0;
            let row_abs2 = next() % 2 == 0;
            let cell_start = CellRef::with_absolute(start, col_abs1, row_abs1);
            let cell_end = CellRef::with_absolute(end, col_abs2, row_abs2);
            let range = RangeRef::cells(cell_start, cell_end).expect("ascending");
            let text = range.to_string();
            assert_eq!(
                RangeRef::parse_a1(&text).expect("parse range"),
                range,
                "text {text}"
            );

            let name = names[(index as usize) % names.len()].clone();
            let qualified = QualifiedRangeRef::new(name.clone(), range);
            let qualified_text = qualified.to_string();
            assert_eq!(
                QualifiedRangeRef::parse(&qualified_text).expect("parse qualified"),
                qualified,
                "text {qualified_text}"
            );

            let cell = QualifiedCellRef::new(name, cell_start);
            let cell_text = cell.to_string();
            assert_eq!(
                QualifiedCellRef::parse(&cell_text).expect("parse qualified cell"),
                cell,
                "text {cell_text}"
            );

            // Whole rows/columns too.
            let row_lo = 1 + next() % MAX_ROWS;
            let row_hi = row_lo + next() % (MAX_ROWS - row_lo + 1);
            let rows = RangeRef::whole_rows(
                RowRef::with_absolute(row_lo, next() % 2 == 0).expect("row"),
                RowRef::with_absolute(row_hi, next() % 2 == 0).expect("row"),
            )
            .expect("ordered rows");
            let rows_text = rows.to_string();
            assert_eq!(RangeRef::parse_a1(&rows_text).expect("rows"), rows);

            let col_lo = 1 + next() % MAX_COLS;
            let col_hi = col_lo + next() % (MAX_COLS - col_lo + 1);
            let cols = RangeRef::whole_columns(
                ColumnRef::with_absolute(col_lo, next() % 2 == 0).expect("col"),
                ColumnRef::with_absolute(col_hi, next() % 2 == 0).expect("col"),
            )
            .expect("ordered cols");
            let cols_text = cols.to_string();
            assert_eq!(RangeRef::parse_a1(&cols_text).expect("cols"), cols);
        }
    }

    #[test]
    fn error_display_is_informative() {
        assert!(
            AddressError::RowOutOfBounds { row: 0 }
                .to_string()
                .contains("1..=1048576")
        );
        assert!(
            AddressError::ColumnOutOfBounds { col: 0 }
                .to_string()
                .contains("1..=16384")
        );
        assert!(
            AddressError::InvertedRange
                .to_string()
                .contains("ascending")
        );
        assert!(
            SheetNameError::TooLong { length: 40 }
                .to_string()
                .contains("31")
        );
        assert!(
            SheetNameError::ForbiddenCharacter('[')
                .to_string()
                .contains('[')
        );
        assert!(
            AddressError::from(SheetNameError::Empty)
                .to_string()
                .contains("empty")
        );
    }
}
