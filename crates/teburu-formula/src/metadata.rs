//! Shared function-name metadata: `_xlfn`/`_xlws`/`_xlpm` prefixes, aliases,
//! and future-function markers.
//!
//! The lexer/parser, canonical printer, binder, and future function inventory
//! all consume this module so prefix handling has a single source of truth.
//! Unknown prefixed names remain representable: stripping is only used for
//! metadata lookup and display normalization never drops an unrecognized
//! prefix chain.

/// `_xlfn.` future-function prefix.
pub const XLFN_PREFIX: &str = "_xlfn.";
/// `_xlws.` worksheet-function prefix used together with or instead of
/// `_xlfn.` for dynamic-array worksheet functions.
pub const XLWS_PREFIX: &str = "_xlws.";
/// `_xlpm.` lambda parameter/local-name prefix found in OOXML formulas.
pub const XLPM_PREFIX: &str = "_xlpm.";

/// Recognized formula identifier prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FunctionPrefix {
    /// `_xlfn.` future-function prefix.
    Xlfn,
    /// `_xlws.` worksheet-function prefix.
    Xlws,
    /// `_xlpm.` lambda parameter prefix.
    Xlpm,
}

impl FunctionPrefix {
    /// Returns the canonical lowercase spelling of the prefix, including dot.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Xlfn => XLFN_PREFIX,
            Self::Xlws => XLWS_PREFIX,
            Self::Xlpm => XLPM_PREFIX,
        }
    }
}

/// Metadata record for a worksheet function name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionMetadata {
    /// Canonical uppercase base name without prefixes.
    pub name: &'static str,
    /// Prefix chain required when emitting this function into OOXML formulas.
    /// An empty slice means it is not a post-2007 future function.
    pub future_prefixes: &'static [FunctionPrefix],
    /// Alternative/legacy names that resolve to this same function metadata.
    pub aliases: &'static [&'static str],
}

/// Built-in function-name metadata baseline shared by the front end.
///
/// This is intentionally a representative baseline rather than the complete
/// worksheet function catalog (M6 owns the full inventory snapshot); unknown
/// names and unknown prefixed names remain syntactically representable.
pub static FUNCTION_METADATA: &[FunctionMetadata] = &[
    FunctionMetadata {
        name: "XLOOKUP",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "XMATCH",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "ANCHORARRAY",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "LET",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "LAMBDA",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "MAP",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "REDUCE",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "SCAN",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "BYROW",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "BYCOL",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "MAKEARRAY",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "ISOMITTED",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "CONCAT",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TEXTJOIN",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "IFS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "SWITCH",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "IFNA",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "MAXIFS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "MINIFS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TEXTBEFORE",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TEXTAFTER",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TEXTSPLIT",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "VALUETOTEXT",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "ARRAYTOTEXT",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TAKE",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "DROP",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "CHOOSECOLS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "CHOOSEROWS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "HSTACK",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "VSTACK",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TOROW",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "TOCOL",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "WRAPROWS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "WRAPCOLS",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "EXPAND",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &[],
    },
    FunctionMetadata {
        name: "FILTER",
        future_prefixes: &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws],
        aliases: &[],
    },
    FunctionMetadata {
        name: "SORT",
        future_prefixes: &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws],
        aliases: &[],
    },
    FunctionMetadata {
        name: "SORTBY",
        future_prefixes: &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws],
        aliases: &[],
    },
    FunctionMetadata {
        name: "UNIQUE",
        future_prefixes: &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws],
        aliases: &[],
    },
    FunctionMetadata {
        name: "SEQUENCE",
        future_prefixes: &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws],
        aliases: &[],
    },
    FunctionMetadata {
        name: "RANDARRAY",
        future_prefixes: &[FunctionPrefix::Xlfn, FunctionPrefix::Xlws],
        aliases: &[],
    },
    FunctionMetadata {
        name: "STDEV.P",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["STDEVP"],
    },
    FunctionMetadata {
        name: "STDEV.S",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["STDEV"],
    },
    FunctionMetadata {
        name: "VAR.P",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["VARP"],
    },
    FunctionMetadata {
        name: "VAR.S",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["VAR"],
    },
    FunctionMetadata {
        name: "BETA.INV",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["BETAINV"],
    },
    FunctionMetadata {
        name: "BINOM.DIST",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["BINOMDIST"],
    },
    FunctionMetadata {
        name: "NORM.DIST",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["NORMDIST"],
    },
    FunctionMetadata {
        name: "NORM.INV",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["NORMINV"],
    },
    FunctionMetadata {
        name: "NORM.S.DIST",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["NORMSDIST"],
    },
    FunctionMetadata {
        name: "NORM.S.INV",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["NORMSINV"],
    },
    FunctionMetadata {
        name: "POISSON.DIST",
        future_prefixes: &[FunctionPrefix::Xlfn],
        aliases: &["POISSON"],
    },
];

fn starts_with_ignore_ascii_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn take_one_prefix(name: &str) -> Option<(FunctionPrefix, usize)> {
    let candidates = [
        (FunctionPrefix::Xlfn, XLFN_PREFIX),
        (FunctionPrefix::Xlws, XLWS_PREFIX),
        (FunctionPrefix::Xlpm, XLPM_PREFIX),
    ];
    for (kind, spelling) in candidates {
        if starts_with_ignore_ascii_case(name, spelling) {
            return Some((kind, spelling.len()));
        }
    }
    None
}

/// Splits all leading recognized prefixes from `name`.
///
/// Returns the prefix chain in source order and the remaining base name slice.
/// Unknown prefixes are not stripped.
#[must_use]
pub fn parse_function_prefixes(name: &str) -> (Vec<FunctionPrefix>, &str) {
    let mut prefixes = Vec::new();
    let mut rest = name;
    while let Some((prefix, len)) = take_one_prefix(rest) {
        prefixes.push(prefix);
        rest = &rest[len..];
    }
    (prefixes, rest)
}

/// Returns the leading recognized prefix chain slice of `name` (possibly
/// empty), preserving the original spelling.
#[must_use]
pub fn function_prefix_chain(name: &str) -> &str {
    let (_, base) = parse_function_prefixes(name);
    &name[..name.len() - base.len()]
}

/// Strips all leading recognized prefixes and returns the base-name slice.
#[must_use]
pub fn strip_function_prefixes(name: &str) -> &str {
    parse_function_prefixes(name).1
}

/// Formats a prefix chain using canonical lowercase spellings.
#[must_use]
pub fn format_function_prefixes(prefixes: &[FunctionPrefix]) -> String {
    let mut out = String::new();
    for prefix in prefixes {
        out.push_str(prefix.as_str());
    }
    out
}

/// Adds a prefix chain in front of a base name.
#[must_use]
pub fn add_function_prefixes(base: &str, prefixes: &[FunctionPrefix]) -> String {
    let mut out = format_function_prefixes(prefixes);
    out.push_str(base);
    out
}

/// Looks up metadata for a function name, ignoring recognized prefixes and
/// matching canonical names and aliases ASCII-case-insensitively.
#[must_use]
pub fn lookup_function_metadata(name: &str) -> Option<&'static FunctionMetadata> {
    let base = strip_function_prefixes(name);
    FUNCTION_METADATA.iter().find(|meta| {
        meta.name.eq_ignore_ascii_case(base)
            || meta
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(base))
    })
}

/// Resolves a function base name or alias to the canonical metadata name.
///
/// Unknown names are uppercased with ASCII case folding so lookup remains
/// deterministic.
#[must_use]
pub fn canonical_function_base(name: &str) -> String {
    let base = strip_function_prefixes(name);
    if let Some(meta) = lookup_function_metadata(base) {
        meta.name.to_string()
    } else {
        base.to_ascii_uppercase()
    }
}

/// Resolves a legacy/alternate function name alias to its canonical name.
#[must_use]
pub fn resolve_function_alias(name: &str) -> Option<&'static str> {
    let base = strip_function_prefixes(name);
    FUNCTION_METADATA
        .iter()
        .find(|meta| {
            meta.aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(base))
        })
        .map(|meta| meta.name)
}

/// Returns `true` if metadata marks `name` as a future function requiring an
/// `_xlfn`/`_xlws` prefix in stored OOXML formulas.
///
/// Legacy aliases that resolve to a modern function's metadata do not gain a
/// future prefix unless the canonical function name itself is used.
#[must_use]
pub fn is_future_function(name: &str) -> bool {
    let base = strip_function_prefixes(name);
    lookup_function_metadata(base).is_some_and(|meta| {
        !meta.future_prefixes.is_empty() && meta.name.eq_ignore_ascii_case(base)
    })
}

/// Normalizes an identifier used as a function/callable callee.
///
/// * `_xlpm.` local/parameter callable names keep their base spelling and
///   recognized prefix chain is canonicalized lowercase.
/// * Other names have their base ASCII-uppercased.
/// * A known future function without an explicit prefix receives its required
///   prefix chain from metadata. An explicit recognized prefix chain is
///   preserved (canonicalized) so `_xlfn.X`/`_xlws.X` spellings round-trip.
/// * Unknown prefixed names keep their prefix chain and remain representable.
#[must_use]
pub fn normalize_function_name(raw: &str) -> String {
    let (prefixes, base) = parse_function_prefixes(raw);
    if prefixes.contains(&FunctionPrefix::Xlpm) {
        let mut out = format_function_prefixes(&prefixes);
        out.push_str(base);
        return out;
    }
    let base_upper = base.to_ascii_uppercase();
    let output_prefixes = if prefixes.is_empty() {
        lookup_function_metadata(base)
            .filter(|meta| meta.name.eq_ignore_ascii_case(base))
            .map(|meta| meta.future_prefixes.to_vec())
            .unwrap_or_default()
    } else {
        prefixes
    };
    add_function_prefixes(&base_upper, &output_prefixes)
}

/// Returns the canonical display name used by the printer for function calls.
///
/// This is currently identical to [`normalize_function_name`] and is exposed
/// separately so the printer and parser share the same metadata path.
#[must_use]
pub fn function_display_name(raw: &str) -> String {
    normalize_function_name(raw)
}
