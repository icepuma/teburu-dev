//! Configurable front-end resource limits.

/// Default maximum formula length in bytes.
///
/// Excel limits a formula to 8192 characters; the front end uses bytes so the
/// bound also protects against oversized UTF-8 inputs.
pub const DEFAULT_MAX_FORMULA_BYTES: usize = 8192;
/// Default maximum length of a single numeric literal token in bytes.
pub const DEFAULT_MAX_NUMBER_LEN: usize = 256;
/// Default maximum length of an identifier or table-name token in bytes.
pub const DEFAULT_MAX_IDENTIFIER_LEN: usize = 1024;
/// Default maximum decoded length of a string literal in bytes.
pub const DEFAULT_MAX_STRING_LEN: usize = 8192;
/// Default maximum expression nesting depth.
///
/// Excel permits at most 64 levels of formula nesting; using the same bound
/// keeps parser recursion safely within fixed thread stacks.
pub const DEFAULT_MAX_NESTING_DEPTH: usize = 64;
/// Default maximum number of AST nodes created for one formula.
pub const DEFAULT_MAX_AST_NODES: usize = 8192;
/// Default maximum number of elements in one array constant.
pub const DEFAULT_MAX_ARRAY_ELEMENTS: usize = 4096;

/// Limits applied by the lexer and parser.
///
/// All limits are deterministic resource bounds: exceeding one returns a
/// [`ParseError`](crate::ParseError) instead of recursing without bound or
/// allocating unbounded ASTs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum formula length in UTF-8 bytes.
    pub max_formula_bytes: usize,
    /// Maximum length of one numeric literal token in bytes.
    pub max_number_len: usize,
    /// Maximum length of one identifier/table-name token in bytes.
    pub max_identifier_len: usize,
    /// Maximum decoded length of one string literal in bytes.
    pub max_string_len: usize,
    /// Maximum recursive expression nesting depth.
    pub max_nesting_depth: usize,
    /// Maximum total number of AST nodes for one formula.
    pub max_ast_nodes: usize,
    /// Maximum total number of elements across all rows of an array constant.
    pub max_array_elements: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_formula_bytes: DEFAULT_MAX_FORMULA_BYTES,
            max_number_len: DEFAULT_MAX_NUMBER_LEN,
            max_identifier_len: DEFAULT_MAX_IDENTIFIER_LEN,
            max_string_len: DEFAULT_MAX_STRING_LEN,
            max_nesting_depth: DEFAULT_MAX_NESTING_DEPTH,
            max_ast_nodes: DEFAULT_MAX_AST_NODES,
            max_array_elements: DEFAULT_MAX_ARRAY_ELEMENTS,
        }
    }
}

impl Limits {
    /// Creates limits with all fields set to the documented defaults.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_formula_bytes: DEFAULT_MAX_FORMULA_BYTES,
            max_number_len: DEFAULT_MAX_NUMBER_LEN,
            max_identifier_len: DEFAULT_MAX_IDENTIFIER_LEN,
            max_string_len: DEFAULT_MAX_STRING_LEN,
            max_nesting_depth: DEFAULT_MAX_NESTING_DEPTH,
            max_ast_nodes: DEFAULT_MAX_AST_NODES,
            max_array_elements: DEFAULT_MAX_ARRAY_ELEMENTS,
        }
    }
}
