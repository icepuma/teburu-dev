//! Sheet names and sheet-qualified cell and range references.

use super::{
    AddressError, CellAddr, CellRef, FromStr, MAX_SHEET_NAME_LEN, RangeRef, SheetNameError, fmt,
};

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
