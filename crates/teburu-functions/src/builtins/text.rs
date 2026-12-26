//! Text functions (pilot set plus the M6 text wave).
//!
//! `PHONETIC` reads the upper-left cell's stored reading, including uncovered
//! base text. A multi-area reference returns `#N/A`. Without a guide it uses
//! shared scalar text coercion. No host language service infers pronunciation.
//!
//! String positions and lengths are counted in Unicode scalar values (`char`s)
//! rather than UTF-16 code units; case-insensitive comparisons use Unicode
//! lowercase mapping. These choices are documented best-effort behavior and are
//! tracked as unverified Excel parity for surrogate/Unicode edge cases.
//!
//! `CHAR`/`CODE` use a Windows-1252 table for bytes `0x80..=0x9F` (the Excel
//! compatibility ANSI code page) and return `#VALUE!` outside `1..=255`.
//! `UNICHAR`/`UNICODE` operate on Unicode scalar values.
//!
//! The `REGEX*` functions use the bounded in-house engine in
//! [`teburu_calc::regex`] (see `docs/adr/0023-regex-engine-fit.md`). The legacy
//! `*B` byte functions use a deterministic width policy: ASCII code points
//! count as one byte and all other Unicode scalar values count as two bytes,
//! with byte ranges aligned to whole characters (no invalid UTF-8 slices).
//! `ASC` narrows ASCII, ideographic space and Japanese katakana. `DBCS` and
//! `JIS` widen the same repertoire, combining valid voice marks. All three
//! apply shared locale-aware text coercion per cell and propagate errors.
//! The mapping is Unicode based and does not consult system code pages.

mod bytes;
mod capabilities;
mod delimiters;
mod locale;
mod numbers;
mod patterns;
mod strings;

use bytes::{
    byte_bound_text, fn_findb, fn_leftb, fn_lenb, fn_midb, fn_replaceb, fn_rightb, fn_searchb,
};
use capabilities::{fn_detectlanguage, fn_formatnumber, fn_translate};
use delimiters::{
    fn_arraytotext, fn_textafter, fn_textbefore, fn_textsplit, fn_valuetotext, read_separator,
};
use locale::{fn_asc, fn_bahttext, fn_dbcs, fn_phonetic};
use numbers::{fn_dollar, fn_fixed, fn_numbervalue, fn_text};
use patterns::{fn_regexextract, fn_regexreplace, fn_regextest};
#[cfg(test)]
use strings::wildcard_prefix_matches;
use strings::{
    fn_char, fn_clean, fn_code, fn_concat, fn_exact, fn_find, fn_left, fn_len, fn_lower, fn_mid,
    fn_proper, fn_replace, fn_rept, fn_right, fn_search, fn_substitute, fn_t, fn_textjoin, fn_trim,
    fn_unichar, fn_unicode, fn_upper, fn_value, pattern_tokens, wildcard_find_index,
};

use teburu_core::value::ExcelError;

use teburu_calc::coerce::{
    Locale, coerce_to_number, coerce_to_text, format_number_general, parse_number_text,
    parse_number_text_with_separators,
};
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::format::{format_number_code, format_value_code};
use teburu_calc::regex::{Regex, RegexError};
use teburu_calc::registry::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry,
    RegistryError,
};
use teburu_calc::value::Value;

use super::capability_helpers::{CapabilityLookup, argument_key_from_values, lookup_capability};
use super::{meta, register_native};
use teburu_calc::helpers::{
    arg_bool_or, arg_number, arg_number_or, arg_raw, arg_text, arg_value, is_missing_slot,
    lift_unary_with_fuel, number_value, trunc_i64, value_to_array,
};

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let cat = FunctionCategory::Text;
    register_native(
        registry,
        meta("LEN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LEN",
        fn_len,
    )?;
    register_native(
        registry,
        meta("LEFT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LEFT",
        fn_left,
    )?;
    register_native(
        registry,
        meta("RIGHT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "RIGHT",
        fn_right,
    )?;
    register_native(registry, meta("MID", 3, Some(3), cat), "MID", fn_mid)?;
    register_native(registry, meta("FIND", 2, Some(3), cat), "FIND", fn_find)?;
    register_native(
        registry,
        meta("SEARCH", 2, Some(3), cat),
        "SEARCH",
        fn_search,
    )?;
    register_native(
        registry,
        meta("SUBSTITUTE", 3, Some(4), cat),
        "SUBSTITUTE",
        fn_substitute,
    )?;
    register_native(
        registry,
        meta("REPLACE", 4, Some(4), cat),
        "REPLACE",
        fn_replace,
    )?;
    register_native(
        registry,
        meta("TRIM", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TRIM",
        fn_trim,
    )?;
    register_native(
        registry,
        meta("LOWER", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LOWER",
        fn_lower,
    )?;
    register_native(
        registry,
        meta("UPPER", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "UPPER",
        fn_upper,
    )?;
    register_native(
        registry,
        meta("PROPER", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "PROPER",
        fn_proper,
    )?;
    register_native(
        registry,
        meta("CONCAT", 1, None, cat)
            .with_aliases(["CONCATENATE"])
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "CONCAT",
        fn_concat,
    )?;
    register_native(
        registry,
        meta("TEXTJOIN", 3, None, cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "TEXTJOIN",
        fn_textjoin,
    )?;
    register_native(
        registry,
        meta("VALUE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "VALUE",
        fn_value,
    )?;
    register_native(registry, meta("EXACT", 2, Some(2), cat), "EXACT", fn_exact)?;
    register_native(
        registry,
        meta("CHAR", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CHAR",
        fn_char,
    )?;
    register_native(
        registry,
        meta("CODE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CODE",
        fn_code,
    )?;
    register_native(
        registry,
        meta("CLEAN", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "CLEAN",
        fn_clean,
    )?;
    register_native(
        registry,
        meta("REPT", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "REPT",
        fn_rept,
    )?;
    register_native(
        registry,
        meta("T", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "T",
        fn_t,
    )?;
    register_native(
        registry,
        meta("UNICHAR", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "UNICHAR",
        fn_unichar,
    )?;
    register_native(
        registry,
        meta("UNICODE", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "UNICODE",
        fn_unicode,
    )?;
    register_native(
        registry,
        meta("TEXT", 2, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "TEXT",
        fn_text,
    )?;
    register_native(
        registry,
        meta("DOLLAR", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DOLLAR",
        fn_dollar,
    )?;
    register_native(
        registry,
        meta("FIXED", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "FIXED",
        fn_fixed,
    )?;
    register_native(
        registry,
        meta("NUMBERVALUE", 1, Some(3), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "NUMBERVALUE",
        fn_numbervalue,
    )?;
    register_native(
        registry,
        meta("TEXTSPLIT", 2, Some(6), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "TEXTSPLIT",
        fn_textsplit,
    )?;
    register_native(
        registry,
        meta("TEXTBEFORE", 2, Some(6), cat),
        "TEXTBEFORE",
        fn_textbefore,
    )?;
    register_native(
        registry,
        meta("TEXTAFTER", 2, Some(6), cat),
        "TEXTAFTER",
        fn_textafter,
    )?;
    register_native(
        registry,
        meta("VALUETOTEXT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::Scalar),
        "VALUETOTEXT",
        fn_valuetotext,
    )?;
    register_native(
        registry,
        meta("ARRAYTOTEXT", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ArrayAware),
        "ARRAYTOTEXT",
        fn_arraytotext,
    )?;
    register_native(
        registry,
        meta("REGEXTEST", 2, Some(3), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::Scalar),
        "REGEXTEST",
        fn_regextest,
    )?;
    register_native(
        registry,
        meta("REGEXEXTRACT", 2, Some(4), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "REGEXEXTRACT",
        fn_regexextract,
    )?;
    register_native(
        registry,
        meta("REGEXREPLACE", 3, Some(5), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::Scalar),
        "REGEXREPLACE",
        fn_regexreplace,
    )?;
    register_native(
        registry,
        meta("FINDB", 2, Some(3), cat).with_array_behavior(ArrayBehavior::Scalar),
        "FINDB",
        fn_findb,
    )?;
    register_native(
        registry,
        meta("SEARCHB", 2, Some(3), cat).with_array_behavior(ArrayBehavior::Scalar),
        "SEARCHB",
        fn_searchb,
    )?;
    register_native(
        registry,
        meta("LEFTB", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LEFTB",
        fn_leftb,
    )?;
    register_native(
        registry,
        meta("RIGHTB", 1, Some(2), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "RIGHTB",
        fn_rightb,
    )?;
    register_native(
        registry,
        meta("LENB", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "LENB",
        fn_lenb,
    )?;
    register_native(registry, meta("MIDB", 3, Some(3), cat), "MIDB", fn_midb)?;
    register_native(
        registry,
        meta("REPLACEB", 4, Some(4), cat),
        "REPLACEB",
        fn_replaceb,
    )?;
    register_native(
        registry,
        meta("ASC", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ASC",
        fn_asc,
    )?;
    register_native(
        registry,
        meta("DBCS", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "DBCS",
        fn_dbcs,
    )?;
    register_native(
        registry,
        meta("JIS", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "JIS",
        fn_dbcs,
    )?;
    register_native(
        registry,
        meta("BAHTTEXT", 1, Some(1), cat).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "BAHTTEXT",
        fn_bahttext,
    )?;
    register_native(
        registry,
        meta("PHONETIC", 1, Some(1), cat).with_arg_mode(ArgMode::Reference),
        "PHONETIC",
        fn_phonetic,
    )?;
    register_native(
        registry,
        meta("FORMATNUMBER", 1, Some(2), cat)
            .with_prefix("_xlfn.")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "FORMATNUMBER",
        fn_formatnumber,
    )?;
    register_native(
        registry,
        meta("DETECTLANGUAGE", 1, Some(1), cat)
            .with_prefix("_xlfn.")
            .with_capability("ai")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "DETECTLANGUAGE",
        fn_detectlanguage,
    )?;
    register_native(
        registry,
        meta("TRANSLATE", 1, Some(3), cat)
            .with_capability("transform")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "TRANSLATE",
        fn_translate,
    )?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum PatternToken {
    AnySequence,
    AnyChar,
    Literal(char),
}

#[cfg(test)]
mod tests;
