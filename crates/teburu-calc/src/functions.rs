//! Function-name classification and host/UDF resolution hooks for binding.
//!
//! The binder must recognize enough function names to produce stable bound IR
//! and dependency markers before the full function registry (M6) exists. This
//! module centralizes the baseline recognition list, prefix-safe canonical
//! naming, volatility/capability classification, and the object-safe
//! [`FunctionResolver`] hook used for host, custom, and VBA UDF symbols.
//!
//! The lists here describe *binding metadata*, not implementations. Unknown
//! functions remain representable as unresolved function symbols with a
//! diagnostic and evaluate to `#NAME?` once the calculation engine exists.

use std::collections::BTreeSet;
use std::sync::Arc;

use teburu_formula::{lookup_function_metadata, strip_function_prefixes};

/// Origin of a resolved function symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FunctionOrigin {
    /// Recognized built-in worksheet function (metadata or baseline list).
    Builtin,
    /// Host-provided/CAPABILITY-gated function registered by the embedding app.
    Host,
    /// VBA user-defined function registered by the VBA layer.
    Vba,
    /// Custom/extension function registered by the caller.
    Custom,
    /// Function name was not recognized; evaluation yields `#NAME?`.
    Unresolved,
}

impl FunctionOrigin {
    /// Returns the stable lowercase identifier for this origin.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Host => "host",
            Self::Vba => "vba",
            Self::Custom => "custom",
            Self::Unresolved => "unresolved",
        }
    }
}

impl std::fmt::Display for FunctionOrigin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Object-safe hook for resolving host, custom, and VBA function names.
///
/// Implementations receive the canonical prefix-stripped base name (for
/// example `MYUDF` for `_xlfn.MYUDF`) and the raw callee spelling. Returning
/// `None` leaves the function unresolved; returning [`FunctionOrigin::Unresolved`]
/// is treated the same as `None`.
pub trait FunctionResolver {
    /// Resolves a function name to its origin, or `None` when unknown.
    fn resolve_function(&self, canonical_name: &str, raw_name: &str) -> Option<FunctionOrigin>;
}

/// Built-in functions that are volatile (recalculated every calculation pass).
pub const VOLATILE_FUNCTIONS: &[&str] = &[
    "CELL",
    "INDIRECT",
    "INFO",
    "NOW",
    "OFFSET",
    "RAND",
    "RANDARRAY",
    "RANDBETWEEN",
    "TODAY",
];

/// Capability-gated functions whose result depends on host/environment services.
pub const CAPABILITY_FUNCTIONS: &[&str] = &[
    "CUBEMEMBER",
    "CUBEMEMBERPROPERTY",
    "CUBERANKEDMEMBER",
    "CUBESET",
    "CUBESETCOUNT",
    "CUBEVALUE",
    "DETECTLANGUAGE",
    "ENTITY",
    "FIELDVALUE",
    "FILTERXML",
    "GETPIVOTDATA",
    "IMAGE",
    "RTD",
    "STOCKHISTORY",
    "TRANSLATE",
    "WEBSERVICE",
];

/// Representative baseline of common worksheet function base names recognized
/// by the binder in addition to [`teburu_formula::FUNCTION_METADATA`].
///
/// The full function catalog is owned by the M6 registry; callers can register
/// additional names through [`crate::BindOptions::with_extra_function`] or a
/// [`FunctionResolver`]. This list is intentionally broad enough for ordinary
/// formulas to bind without false unknown-function diagnostics.
pub const BASELINE_FUNCTIONS: &[&str] = &[
    "ABS",
    "ACOS",
    "ACOT",
    "ACOTH",
    "AGGREGATE",
    "AND",
    "ADDRESS",
    "AREAS",
    "ASIN",
    "ATAN",
    "ATAN2",
    "AVERAGE",
    "AVERAGEIF",
    "AVERAGEIFS",
    "BYCOL",
    "BYROW",
    "CEILING",
    "CELL",
    "CHOOSE",
    "CHOOSECOLS",
    "CHOOSEROWS",
    "COLUMN",
    "COLUMNS",
    "COMBIN",
    "CONCAT",
    "CONCATENATE",
    "CORREL",
    "COS",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "COT",
    "COTH",
    "COVAR",
    "CSC",
    "CSCH",
    "DATE",
    "DATEVALUE",
    "DAY",
    "DAYS",
    "DB",
    "DDB",
    "DEGREES",
    "DETECTLANGUAGE",
    "DROP",
    "EDATE",
    "EOMONTH",
    "ERROR.TYPE",
    "EXACT",
    "EXP",
    "EXPAND",
    "FACT",
    "FALSE",
    "FILTER",
    "FILTERXML",
    "FIND",
    "FLOOR",
    "FORECAST",
    "FORECAST.ETS",
    "FORECAST.ETS.CONFINT",
    "FORECAST.ETS.SEASONALITY",
    "FORECAST.ETS.STAT",
    "FORMATNUMBER",
    "FORMULATEXT",
    "FV",
    "GCD",
    "GETPIVOTDATA",
    "GROUPBY",
    "HLOOKUP",
    "HOUR",
    "HSTACK",
    "HYPERLINK",
    "IF",
    "IFERROR",
    "IFNA",
    "IFS",
    "IMAGE",
    "INDEX",
    "INDIRECT",
    "INFO",
    "INT",
    "INTERCEPT",
    "IPMT",
    "IRR",
    "ISBLANK",
    "ISERR",
    "ISERROR",
    "ISEVEN",
    "ISFORMULA",
    "ISLOGICAL",
    "ISNA",
    "ISNUMBER",
    "ISODD",
    "ISOMITTED",
    "ISREF",
    "ISTEXT",
    "LAMBDA",
    "LARGE",
    "LCM",
    "LEFT",
    "LEN",
    "LET",
    "LINEST",
    "LN",
    "LOG",
    "LOOKUP",
    "LOWER",
    "MAKEARRAY",
    "MAP",
    "MATCH",
    "MAX",
    "MAXIFS",
    "MDETERM",
    "MEDIAN",
    "MID",
    "MIN",
    "MINIFS",
    "MINUTE",
    "MINVERSE",
    "MMULT",
    "MOD",
    "MUNIT",
    "MONTH",
    "MROUND",
    "N",
    "NA",
    "NETWORKDAYS",
    "NOT",
    "NOW",
    "NPER",
    "NPV",
    "NUMBERVALUE",
    "OFFSET",
    "OR",
    "PERCENTILE",
    "PERCENTOF",
    "PERMUT",
    "PHONETIC",
    "PI",
    "PIVOTBY",
    "PMT",
    "POWER",
    "PPMT",
    "PRODUCT",
    "PROPER",
    "PV",
    "QUARTILE",
    "QUOTIENT",
    "RADIANS",
    "RAND",
    "RANDARRAY",
    "RANDBETWEEN",
    "RANK",
    "RANK.AVG",
    "RANK.EQ",
    "RATE",
    "REDUCE",
    "REPLACE",
    "REPT",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "ROW",
    "ROWS",
    "RTD",
    "SCAN",
    "SEARCH",
    "SEC",
    "SECH",
    "SECOND",
    "SEQUENCE",
    "SHEET",
    "SHEETS",
    "SIGN",
    "SIN",
    "SLN",
    "SLOPE",
    "SMALL",
    "SORT",
    "SORTBY",
    "SQRT",
    "STOCKHISTORY",
    "SUBSTITUTE",
    "SUM",
    "SUMIF",
    "SUMIFS",
    "SUMPRODUCT",
    "SUMSQ",
    "SUBTOTAL",
    "SWITCH",
    "SYD",
    "TAN",
    "TAKE",
    "TEXT",
    "TEXTJOIN",
    "TEXTAFTER",
    "TEXTBEFORE",
    "TEXTSPLIT",
    "TIME",
    "TIMEVALUE",
    "TODAY",
    "TOCOL",
    "TOROW",
    "TRANSLATE",
    "TREND",
    "TRIM",
    "TRIMRANGE",
    "TRUE",
    "TRUNC",
    "TYPE",
    "UNIQUE",
    "UPPER",
    "VALUE",
    "VALUETOTEXT",
    "VAR.P",
    "VAR.S",
    "VLOOKUP",
    "VSTACK",
    "WEEKDAY",
    "WEEKNUM",
    "WEBSERVICE",
    "WORKDAY",
    "WRAPCOLS",
    "WRAPROWS",
    "BAHTTEXT",
    "XLOOKUP",
    "XMATCH",
    "XOR",
    "YEAR",
];

/// Returns the prefix-stripped canonical function base name in uppercase.
///
/// Alias resolution deliberately happens in [`crate::registry::FunctionRegistry`]
/// (and not here) so legacy compatibility names such as `NORMDIST`, `STDEVP`,
/// and `TDIST` with distinct workbook arities/semantics remain registerable
/// alongside their modern replacements.
#[must_use]
pub fn canonical_function_name(raw_name: &str) -> String {
    strip_function_prefixes(raw_name).to_ascii_uppercase()
}

/// Returns the raw base name with recognized `_xlfn`/`_xlws`/`_xlpm` prefixes
/// stripped, preserving spelling.
#[must_use]
pub fn function_base_preserving_case(raw_name: &str) -> &str {
    strip_function_prefixes(raw_name)
}

/// Returns whether `name` is a recognized built-in function for binding.
#[must_use]
pub fn is_known_builtin_function(name: &str) -> bool {
    let canonical = canonical_function_name(name);
    lookup_function_metadata(&canonical).is_some() || is_in_sorted(BASELINE_FUNCTIONS, &canonical)
}

/// Returns whether `name` is a dynamic reference-producing function.
#[must_use]
pub fn is_dynamic_function(name: &str) -> bool {
    matches!(
        canonical_function_name(name).as_str(),
        "INDIRECT" | "OFFSET"
    )
}

/// Returns whether `name` is a volatile function.
#[must_use]
pub fn is_volatile_function(name: &str) -> bool {
    let canonical = canonical_function_name(name);
    is_in_sorted(VOLATILE_FUNCTIONS, &canonical)
}

/// Returns whether `name` requires a host capability when evaluated.
#[must_use]
pub fn is_capability_function(name: &str) -> bool {
    let canonical = canonical_function_name(name);
    canonical.starts_with("CUBE") || is_in_sorted(CAPABILITY_FUNCTIONS, &canonical)
}

/// Returns whether `formula` contains a call to any function in `names`.
///
/// This is a deterministic, literal-skipping scanner used by `SUBTOTAL` and
/// `AGGREGATE` nested-aggregation suppression. It ignores double-quoted string
/// literals and single-quoted sheet names, strips recognized `_xlfn.`/`_xlws.`
/// prefix chains, and requires an opening parenthesis after the identifier.
/// It does not parse full formula grammar; ambiguous/nested expressions that
/// cannot be detected remain documented parity limitations.
#[must_use]
pub fn formula_mentions_function(formula: &str, names: &[&str]) -> bool {
    let chars: Vec<char> = formula.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            index += 1;
            while index < chars.len() {
                if chars[index] == '"' {
                    if chars.get(index + 1) == Some(&'"') {
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                index += 1;
            }
            continue;
        }
        if ch == '\'' {
            index += 1;
            while index < chars.len() {
                if chars[index] == '\'' {
                    if chars.get(index + 1) == Some(&'\'') {
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                index += 1;
            }
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric()
                    || matches!(chars[index], '.' | '_' | '\\'))
            {
                index += 1;
            }
            let mut lookahead = index;
            while lookahead < chars.len() && chars[lookahead].is_whitespace() {
                lookahead += 1;
            }
            if chars.get(lookahead) == Some(&'(') {
                let token: String = chars[start..index]
                    .iter()
                    .collect::<String>()
                    .to_ascii_uppercase();
                let mut base = token.as_str();
                loop {
                    if let Some(rest) = base.strip_prefix("_XLFN.") {
                        base = rest;
                    } else if let Some(rest) = base.strip_prefix("_XLWS.") {
                        base = rest;
                    } else {
                        break;
                    }
                }
                if names.iter().any(|name| base.eq_ignore_ascii_case(name)) {
                    return true;
                }
            }
            continue;
        }
        index += 1;
    }
    false
}

fn is_in_sorted(sorted: &[&str], value: &str) -> bool {
    sorted.contains(&value)
}

/// Resolves a function symbol against built-ins, registered extra names, and
/// the optional resolver hook.
#[must_use]
pub fn resolve_function_symbol(
    raw_name: &str,
    extra_functions: &BTreeSet<String>,
    resolver: Option<&Arc<dyn FunctionResolver>>,
) -> FunctionOrigin {
    let canonical = canonical_function_name(raw_name);
    if is_known_builtin_function(&canonical) {
        return FunctionOrigin::Builtin;
    }
    if extra_functions.contains(&canonical) {
        return FunctionOrigin::Custom;
    }
    if let Some(resolver) = resolver
        && let Some(origin) = resolver.resolve_function(&canonical, raw_name)
        && origin != FunctionOrigin::Unresolved
    {
        return origin;
    }
    FunctionOrigin::Unresolved
}
