//! Span-carrying formula AST types.
//!
//! The AST is owned and recursive, with a [`Span`] attached to every
//! [`Expr`] node. Node equality (`PartialEq`) deliberately compares structure
//! and ignores spans, so parse → print → parse round-trip tests can compare
//! trees directly. Spans remain available on each node for diagnostics.

use std::fmt;

use crate::span::Span;
use crate::structured::StructuredReference;

/// Maximum inclusive column index in Excel worksheets (`XFD` = 16384).
pub const MAX_COLUMN: u32 = 16_384;
/// Maximum inclusive row index in Excel worksheets.
pub const MAX_ROW: u32 = 1_048_576;

/// Excel error literal appearing directly in a formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorLiteral {
    /// `#DIV/0!`
    Div0,
    /// `#N/A`
    NA,
    /// `#VALUE!`
    Value,
    /// `#REF!`
    Ref,
    /// `#NAME?`
    Name,
    /// `#NUM!`
    Num,
    /// `#NULL!`
    Null,
    /// `#SPILL!`
    Spill,
    /// `#CALC!`
    Calc,
    /// `#CONNECT!`
    Connect,
    /// `#BLOCKED!`
    Blocked,
    /// `#FIELD!`
    Field,
    /// `#UNKNOWN!`
    Unknown,
    /// `#BUSY!`
    Busy,
    /// `#GETTING_DATA`
    GettingData,
    /// `#EXTERNAL!`
    External,
    /// `#PYTHON!`
    Python,
}

/// All canonical error literal spellings in longest-first matching order.
///
/// The lexer uses this table for case-insensitive, longest-prefix matching.
pub const ERROR_LITERALS: &[(&str, ErrorLiteral)] = &[
    ("#GETTING_DATA", ErrorLiteral::GettingData),
    ("#DIV/0!", ErrorLiteral::Div0),
    ("#BLOCKED!", ErrorLiteral::Blocked),
    ("#CONNECT!", ErrorLiteral::Connect),
    ("#UNKNOWN!", ErrorLiteral::Unknown),
    ("#VALUE!", ErrorLiteral::Value),
    ("#SPILL!", ErrorLiteral::Spill),
    ("#FIELD!", ErrorLiteral::Field),
    ("#NAME?", ErrorLiteral::Name),
    ("#CALC!", ErrorLiteral::Calc),
    ("#BUSY!", ErrorLiteral::Busy),
    ("#NULL!", ErrorLiteral::Null),
    ("#REF!", ErrorLiteral::Ref),
    ("#NUM!", ErrorLiteral::Num),
    ("#N/A", ErrorLiteral::NA),
    ("#EXTERNAL!", ErrorLiteral::External),
    ("#PYTHON!", ErrorLiteral::Python),
];

impl ErrorLiteral {
    /// Returns the canonical Excel spelling of this error literal.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Div0 => "#DIV/0!",
            Self::NA => "#N/A",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::Null => "#NULL!",
            Self::Spill => "#SPILL!",
            Self::Calc => "#CALC!",
            Self::Connect => "#CONNECT!",
            Self::Blocked => "#BLOCKED!",
            Self::Field => "#FIELD!",
            Self::Unknown => "#UNKNOWN!",
            Self::Busy => "#BUSY!",
            Self::GettingData => "#GETTING_DATA",
            Self::External => "#EXTERNAL!",
            Self::Python => "#PYTHON!",
        }
    }

    /// Parses a canonical or case-variant error literal exactly.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        ERROR_LITERALS
            .iter()
            .find(|(spelling, _)| spelling.eq_ignore_ascii_case(text))
            .map(|(_, literal)| *literal)
    }
}

impl fmt::Display for ErrorLiteral {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A 3D sheet range in a reference qualifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetRange {
    /// A single sheet, e.g. `Sheet1`.
    Single(String),
    /// A 3D range from `first` through `last`, e.g. `Sheet1:Sheet3`.
    Range {
        /// First sheet in the 3D range.
        first: String,
        /// Last sheet in the 3D range.
        last: String,
    },
}

/// Qualifier attached to a cell, column, row, or defined-name reference.
///
/// The workbook name is stored without its enclosing `[` `]` characters, and
/// sheet names are stored decoded (single-quote escapes removed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceQualifier {
    /// External workbook or link name, e.g. `Book.xlsx` or `1`.
    pub workbook: Option<String>,
    /// Sheet or 3D sheet range within the workbook.
    pub sheets: SheetRange,
}

impl ReferenceQualifier {
    /// Creates a single-sheet qualifier with no external workbook.
    #[must_use]
    pub fn sheet(name: impl Into<String>) -> Self {
        Self {
            workbook: None,
            sheets: SheetRange::Single(name.into()),
        }
    }
}

/// An A1 cell reference with optional qualifier and absolute flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRef {
    /// Optional sheet/workbook qualifier.
    pub qualifier: Option<ReferenceQualifier>,
    /// 1-based column index (`1..=16384`).
    pub col: u32,
    /// 1-based row index (`1..=1048576`).
    pub row: u32,
    /// Whether the column is absolute (`$A1`).
    pub col_abs: bool,
    /// Whether the row is absolute (`A$1`).
    pub row_abs: bool,
}

impl CellRef {
    /// Creates an unqualified cell reference.
    #[must_use]
    pub const fn new(col: u32, row: u32, col_abs: bool, row_abs: bool) -> Self {
        Self {
            qualifier: None,
            col,
            row,
            col_abs,
            row_abs,
        }
    }
}

/// A whole-column reference such as `A` or `$C`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnRef {
    /// Optional sheet/workbook qualifier.
    pub qualifier: Option<ReferenceQualifier>,
    /// 1-based column index.
    pub col: u32,
    /// Whether the column is absolute (`$A`).
    pub abs: bool,
}

/// A whole-row reference such as `1` or `$3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowRef {
    /// Optional sheet/workbook qualifier.
    pub qualifier: Option<ReferenceQualifier>,
    /// 1-based row index.
    pub row: u32,
    /// Whether the row is absolute (`$1`).
    pub abs: bool,
}

/// A defined name or function name identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// Optional sheet/workbook qualifier (sheet-scoped defined names).
    pub qualifier: Option<ReferenceQualifier>,
    /// Identifier text, preserved as written (function-call names are
    /// normalized via function metadata by the parser).
    pub text: String,
}

/// Unary prefix operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// Prefix `+`.
    Plus,
    /// Prefix `-`.
    Minus,
}

impl UnaryOp {
    /// Returns the operator symbol.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plus => "+",
            Self::Minus => "-",
        }
    }
}

/// Binary operators supported by Excel formula syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    /// Arithmetic addition `+`.
    Add,
    /// Arithmetic subtraction `-`.
    Sub,
    /// Arithmetic multiplication `*`.
    Mul,
    /// Arithmetic division `/`.
    Div,
    /// Arithmetic exponentiation `^`.
    Pow,
    /// Text concatenation `&`.
    Concat,
    /// Equality comparison `=`.
    Eq,
    /// Inequality comparison `<>`.
    Ne,
    /// Less-than comparison `<`.
    Lt,
    /// Greater-than comparison `>`.
    Gt,
    /// Less-than-or-equal comparison `<=`.
    Le,
    /// Greater-than-or-equal comparison `>=`.
    Ge,
    /// Reference range operator `:`.
    Range,
    /// Reference intersection operator (significant whitespace).
    Intersect,
    /// Reference union operator `,` inside parentheses.
    Union,
}

impl BinaryOp {
    /// Returns the canonical operator spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Pow => "^",
            Self::Concat => "&",
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Lt => "<",
            Self::Gt => ">",
            Self::Le => "<=",
            Self::Ge => ">=",
            Self::Range => ":",
            Self::Intersect => " ",
            Self::Union => ",",
        }
    }
}

/// An array constant such as `{1,2;3,4}`.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrayConstant {
    /// Rows of constant elements. Every row has the same non-zero length.
    pub rows: Vec<Vec<Expr>>,
}

/// A formula expression node with its source span.
#[derive(Debug)]
pub struct Expr {
    /// Node kind and payload.
    pub kind: ExprKind,
    /// Source byte span for diagnostics.
    pub span: Span,
}

// Deriving this would use one stack frame per operator of a long chain.
impl Clone for Expr {
    fn clone(&self) -> Self {
        // The derived code is faster for the common expression without a chain.
        let is_chain = matches!(
            &self.kind,
            ExprKind::Binary { left: operand, .. } | ExprKind::Percent(operand)
                if matches!(operand.kind, ExprKind::Binary { .. } | ExprKind::Percent(_))
        );
        if !is_chain {
            return Self::new(self.kind.clone(), self.span);
        }
        let Ok(cloned) = self.map_operands(|operand| {
            Ok::<_, std::convert::Infallible>(Self::new(operand.kind.clone(), operand.span))
        });
        cloned
    }
}

impl Expr {
    /// Rebuilds an operator chain with `map` applied to its operands. Chains such
    /// as `A1+A2+...` nest on the left, so that side is followed in a loop.
    /// Any other expression is itself the only operand.
    pub(crate) fn map_operands<E>(
        &self,
        mut map: impl FnMut(&Self) -> Result<Self, E>,
    ) -> Result<Self, E> {
        let mut chain = Vec::with_capacity(8);
        let mut current = self;
        while let ExprKind::Binary { left: operand, .. } | ExprKind::Percent(operand) =
            &current.kind
        {
            chain.push(current);
            current = operand;
        }
        let mut result = map(current)?;
        for node in chain.into_iter().rev() {
            let left = Box::new(result);
            let kind = if let ExprKind::Binary { op, right, .. } = &node.kind {
                ExprKind::Binary {
                    op: *op,
                    left,
                    right: Box::new(map(right)?),
                }
            } else {
                ExprKind::Percent(left)
            };
            result = Self::new(kind, node.span);
        }
        Ok(result)
    }

    /// Creates an expression node.
    #[must_use]
    pub const fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }

    /// Returns the source span of this node.
    #[must_use]
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Returns `true` if both expressions have the same structure, ignoring
    /// spans.
    #[must_use]
    pub fn structurally_eq(&self, other: &Self) -> bool {
        self.kind == other.kind
    }
}

impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
    }
}

/// Payload of an [`Expr`] node.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    /// Finite numeric literal.
    Number(f64),
    /// String literal (decoded; `""` has already been unescaped to `"`).
    Text(String),
    /// Boolean literal.
    Boolean(bool),
    /// Error literal.
    Error(ErrorLiteral),
    /// A1 cell reference.
    CellRef(CellRef),
    /// Whole-column reference (formed in range context).
    ColumnRef(ColumnRef),
    /// Whole-row reference (formed in range context).
    RowRef(RowRef),
    /// Defined name or unqualified/qualified identifier.
    Name(Name),
    /// Structured table reference.
    StructuredRef(StructuredReference),
    /// Unary prefix `+` or `-`.
    Unary {
        /// Unary operator.
        op: UnaryOp,
        /// Operand expression.
        operand: Box<Expr>,
    },
    /// Binary operator application.
    Binary {
        /// Binary operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// Postfix percent operator `%`.
    Percent(Box<Expr>),
    /// Function call or callable-expression invocation.
    Call {
        /// Callee expression; usually an unqualified [`ExprKind::Name`] or a
        /// nested call such as `LAMBDA(...)(2)`.
        callee: Box<Expr>,
        /// Arguments in source order; omitted arguments are represented by
        /// [`ExprKind::Missing`] nodes.
        args: Vec<Expr>,
    },
    /// Array constant.
    Array(ArrayConstant),
    /// Omitted/empty argument placeholder.
    Missing,
    /// Postfix spill reference operator `#`.
    Spill(Box<Expr>),
    /// Prefix implicit intersection operator `@`.
    ImplicitIntersection(Box<Expr>),
}

/// A parsed formula: retained raw text plus its canonical AST.
#[derive(Debug, Clone)]
pub struct Formula {
    raw: String,
    root: Expr,
}

impl Formula {
    /// Creates a formula from retained raw text and a root expression.
    #[must_use]
    pub fn new(raw: impl Into<String>, root: Expr) -> Self {
        Self {
            raw: raw.into(),
            root,
        }
    }

    /// Returns the original formula text exactly as passed to the parser,
    /// including any leading `=` or whitespace.
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Returns the root expression.
    #[must_use]
    pub const fn expr(&self) -> &Expr {
        &self.root
    }

    /// Alias for [`Formula::expr`].
    #[must_use]
    pub const fn root(&self) -> &Expr {
        &self.root
    }

    /// Consumes the formula and returns its root expression.
    #[must_use]
    pub fn into_expr(self) -> Expr {
        self.root
    }

    /// Returns the source span of the root expression.
    #[must_use]
    pub const fn span(&self) -> Span {
        self.root.span
    }

    /// Returns the canonical formula text (without a leading `=`).
    #[must_use]
    pub fn canonical(&self) -> String {
        self.root.to_string()
    }
}

impl PartialEq for Formula {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
    }
}

impl fmt::Display for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.root.fmt(f)
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::printer::print_expr(self))
    }
}
