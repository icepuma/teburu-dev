//! VBA runtime-library slice (conversion, strings, formatting, math,
//! financial, date/time, and misc functions).
//!
//! # Semantics and documented limitations
//!
//! - **Locale**: formatting and date parsing are deterministic and
//!   locale-invariant (`en-US`-style decimal point, comma grouping, currency
//!   symbol `$`, English month/weekday names). `HostServices::locale` is
//!   exposed for future locale-aware formatting but does not change results in
//!   this slice.
//! - **Strings**: character functions (`Len`, `Left`, `Right`, `Mid`,
//!   `InStr`, `Asc`, `Chr`, `AscW`, `ChrW`) operate on Unicode scalar values /
//!   UTF-16 units per VBA naming. `*B` variants operate deterministically on
//!   UTF-8 bytes rather than a system ANSI code page; byte slicing that splits
//!   a multi-byte code point substitutes U+FFFD instead of panicking. `StrConv`
//!   supports upper/lower/proper case; Unicode conversion flags 64/128 are
//!   no-ops because strings are already Unicode; other modes return error 5.
//! - **`Format`**: supports named formats (`General Number`, `Fixed`,
//!   `Standard`, `Percent`, `Currency`, `Yes/No`, `True/False`, `On/Off`,
//!   date/time named formats), numeric placeholder patterns using `0`, `#`,
//!   `.`, `,`, and `%` with up to four `;`-separated sections, and date/time
//!   tokens `y`/`yy`/`yyyy`, `m`/`mm`/`mmm`/`mmmm`, `d`/`dd`/`ddd`/`dddd`,
//!   `h`/`hh`, `n`/`nn`, `s`/`ss`, `AM/PM`, `A/P`, quoted literals, and
//!   backslash escapes. Scientific/`?`/`@`/conditional/alignment patterns
//!   return typed `vba.runtime.unsupported_format` diagnostics rather than
//!   silently producing wrong results. `FormatNumber`/`FormatPercent`/
//!   `FormatCurrency` default to 2 fraction digits, grouping, leading zero,
//!   parentheses-off, `$` currency, and `%`; `FormatDateTime` formats 0..4 are
//!   deterministic English forms.
//! - **Financial**: `DDB`, `FV`, `IPmt`, `IRR`, `MIRR`, `NPer`, `NPV`, `Pmt`,
//!   `PPmt`, `PV`, `Rate`, `SLN`, and `SYD` use standard closed-form formulas
//!   with deterministic Newton/bisection solvers (bounded iterations). Domain
//!   failures or non-convergence return catchable VBA error 5; division by
//!   zero returns error 11; non-finite overflow returns error 6. `DDB` accepts
//!   integer periods.
//! - **Dates**: VBA `Date` uses OLE Automation day counts (epoch 1899-12-30,
//!   pure Gregorian, civil range 0100-01-01..9999-12-31) and is independent of
//!   workbook 1900/1904 date systems. `DateSerial` normalizes month/day
//!   overflow and applies the two-digit year rule (`0..29 -> 2000..2029`,
//!   `30..99 -> 1930..1999`). `DateValue`/`CDate` parse ISO-like
//!   `yyyy-mm-dd`, US-like `m/d/yyyy`, and English month-name forms plus
//!   `h:mm[:ss] AM/PM` times. `TimeSerial` normalizes to a day fraction.
//!   Week-based `DateDiff`/`DatePart`/`WeekdayName` rules use deterministic
//!   `firstdayofweek`/`firstweekofyear` approximations; unverified parity with
//!   every regional VBA variant is documented in the crate docs.
//! - **Clock/RNG**: `Date`/`Time`/`Now`/`Timer` require a host clock response;
//!   missing clock returns `vba.capability.clock_unavailable`. `Rnd` uses the
//!   deterministic in-house SplitMix64 generator (not Excel's historical
//!   algorithm); `Randomize` seeds from the numeric argument or the host seed.
//! - **Capabilities**: `MsgBox` emits a [`VbaMessage`] and returns `vbOK` only
//!   when the host accepts it; `InputBox` asks the host and maps `Pending` to
//!   [`RuntimeError::Suspended`]; `Environ` reads only the host map. File
//!   functions/statements require the follow-up VFS bridge and return
//!   `vba.capability.file_unavailable`. OS-specific calls return sandbox
//!   denials.
//!
//! Host clock, RNG seed, environment map, message sink, and input provider
//! flow through [`crate::host::HostServices`]; unavailable capabilities return
//! typed `vba.capability.*` diagnostics, never ambient values or blocking UI.

mod conversion;
mod date_format;
mod dates;
mod finance;
mod formatting;
mod intrinsics;
mod math;
mod numeric_format;
mod strings;

use conversion::{
    bool_result, bound_function, code_page_for, convert_value, decode_codepage, encode_codepage,
    format_radix, val_parse,
};
use date_format::{
    format_datetime_pattern, format_named_date, is_date_format, value_to_date_serial,
};
use dates::{
    date_add, date_component_fn, date_diff, date_part, date_serial_fn, date_value_fn,
    host_now_serial, month_name_fn, time_serial_fn, time_value_fn, weekday_fn, weekday_name_fn,
};
use finance::{
    fin_number, financial_ddb, financial_fv, financial_ipmt_ppmt, financial_irr, financial_mirr,
    financial_nper, financial_npv, financial_pmt_fn, financial_pv, financial_rate, financial_sln,
    financial_syd,
};
use formatting::{
    expand_format_brackets, format_datetime_variant, format_function, format_number_variant,
    is_named_date_format, split_format_sections, unsupported_format,
};
pub(crate) use intrinsics::{
    builtin_function_names, intrinsic_constant, is_builtin_function, is_builtin_name,
    is_builtin_type,
};
use math::{math_abs, math_int_fix, math_round, math_unary};
use numeric_format::{format_named_numeric, format_numeric_pattern, group_digits_with};
use strings::{
    proper_case, string_filter, string_instr, string_instrrev, string_join, string_left_right,
    string_mid, string_replace, string_split, string_strcomp,
};

use std::cell::RefCell;
use std::rc::Rc;

use crate::datetime;
use crate::host::{VbaInputRequest, VbaMessage};
use crate::interpreter::{Interpreter, RuntimeError};
use crate::lexer::Span;
use crate::value::{Decimal, ObjectRef, Value, ValueError, VbaArray, VbaType, error_number};

/// Sorted canonical names of runtime builtin functions handled by this crate.
///
/// Kept in sync with [`dispatch_builtin`] and validated against the checked-in
/// coverage inventory by [`crate::coverage`].
pub(crate) const BUILTIN_FUNCTION_NAMES: &[&str] = &[
    "abs",
    "appactivate",
    "array",
    "asc",
    "ascb",
    "ascw",
    "atan",
    "beep",
    "callbyname",
    "cbool",
    "cbyte",
    "ccur",
    "cdate",
    "cdbl",
    "cdec",
    "chdir",
    "chdrive",
    "choose",
    "chr",
    "chrb",
    "chrw",
    "cint",
    "clipboard",
    "clng",
    "clnglng",
    "clngptr",
    "command",
    "cos",
    "createobject",
    "csng",
    "cstr",
    "curdir",
    "cvar",
    "cvdate",
    "cverr",
    "date",
    "dateadd",
    "datediff",
    "datepart",
    "dateserial",
    "datevalue",
    "day",
    "ddb",
    "deletesetting",
    "dir",
    "doevents",
    "environ",
    "eof",
    "erl",
    "error",
    "exp",
    "fileattr",
    "filecopy",
    "filedatetime",
    "filelen",
    "filter",
    "fix",
    "format",
    "formatcurrency",
    "formatdatetime",
    "formatnumber",
    "formatpercent",
    "freefile",
    "fv",
    "getallsettings",
    "getattr",
    "getobject",
    "getsetting",
    "hex",
    "hour",
    "iif",
    "imestatus",
    "input",
    "inputbox",
    "instr",
    "instrb",
    "instrrev",
    "int",
    "ipmt",
    "irr",
    "isarray",
    "isdate",
    "isempty",
    "iserror",
    "ismissing",
    "isnull",
    "isnumeric",
    "isobject",
    "join",
    "kill",
    "lbound",
    "lcase",
    "left",
    "leftb",
    "len",
    "lenb",
    "loc",
    "lof",
    "log",
    "ltrim",
    "macid",
    "macscript",
    "mid",
    "midb",
    "minute",
    "mirr",
    "mkdir",
    "month",
    "monthname",
    "msgbox",
    "name",
    "now",
    "nper",
    "npv",
    "oct",
    "partition",
    "pmt",
    "ppmt",
    "pv",
    "qbcolor",
    "randomize",
    "rate",
    "replace",
    "reset",
    "rgb",
    "right",
    "rightb",
    "rmdir",
    "rnd",
    "round",
    "rtrim",
    "savesetting",
    "second",
    "seek",
    "sendkeys",
    "setattr",
    "sgn",
    "shell",
    "sin",
    "sln",
    "space",
    "spc",
    "split",
    "sqr",
    "str",
    "strcomp",
    "strconv",
    "string",
    "strreverse",
    "switch",
    "syd",
    "tab",
    "tan",
    "time",
    "timer",
    "timeserial",
    "timevalue",
    "trim",
    "typename",
    "ubound",
    "ucase",
    "val",
    "vartype",
    "wait",
    "webservice",
    "weekday",
    "weekdayname",
    "year",
];

fn vba(number: i32, message: impl Into<String>) -> RuntimeError {
    RuntimeError::vba(number, message)
}

fn require_args(args: &[Value], min: usize, max: usize) -> Result<(), RuntimeError> {
    if args.len() < min {
        return Err(vba(
            error_number::ARGUMENT_NOT_OPTIONAL,
            format!("expected at least {min} argument(s)"),
        ));
    }
    if args.len() > max {
        return Err(vba(
            error_number::WRONG_ARGUMENT_COUNT,
            format!("expected at most {max} argument(s)"),
        ));
    }
    Ok(())
}

fn arg_required(args: &[Value], index: usize) -> Result<&Value, RuntimeError> {
    match args.get(index) {
        Some(Value::Missing) | None => Err(vba(
            error_number::ARGUMENT_NOT_OPTIONAL,
            format!("argument {} is required", index + 1),
        )),
        Some(value) => Ok(value),
    }
}

fn arg_optional(args: &[Value], index: usize) -> Option<&Value> {
    match args.get(index) {
        Some(Value::Missing) | None => None,
        Some(value) => Some(value),
    }
}

fn to_f64(value: &Value) -> Result<f64, RuntimeError> {
    Ok(value.to_f64()?)
}

fn to_i64(value: &Value, min: impl Into<i128>, max: impl Into<i128>) -> Result<i64, RuntimeError> {
    Ok(value.to_rounded_i64(min.into(), max.into())?)
}

fn to_i32(value: &Value) -> Result<i32, RuntimeError> {
    Ok(to_i64(value, i128::from(i32::MIN), i128::from(i32::MAX))? as i32)
}

fn to_text(value: &Value) -> Result<String, RuntimeError> {
    Ok(value.to_vba_string()?)
}

fn compare_mode_from_value(
    value: Option<&Value>,
    default: crate::module::OptionCompare,
) -> Result<bool, RuntimeError> {
    // Returns `true` for text (case-insensitive) comparison.
    match value {
        None | Some(Value::Missing | Value::Empty) => Ok(matches!(
            default,
            crate::module::OptionCompare::Text | crate::module::OptionCompare::Database
        )),
        Some(value) => {
            let number = to_i32(value)?;
            match number {
                0 => Ok(false),
                1 | 2 => Ok(true),
                _ => Err(vba(
                    error_number::INVALID_CALL,
                    "compare mode must be 0 (binary), 1 (text), or 2 (database)",
                )),
            }
        }
    }
}

fn unsupported(code: &'static str, feature: &str, detail: impl Into<String>) -> RuntimeError {
    RuntimeError::Unsupported {
        code,
        feature: feature.to_string(),
        detail: detail.into(),
    }
}

/// Dispatches a builtin function call.
#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
pub(crate) fn dispatch_builtin(
    interp: &mut Interpreter,
    original: &str,
    lower: &str,
    args: Vec<Value>,
    span: Span,
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    let _ = span;
    let result = match lower {
        // ---- conversion/type/info ----------------------------------------
        "cbool" => convert_value(&args, &VbaType::Boolean)?,
        "cbyte" => convert_value(&args, &VbaType::Byte)?,
        "ccur" => convert_value(&args, &VbaType::Currency)?,
        "cdate" | "cvdate" => convert_value(&args, &VbaType::Date)?,
        "cdbl" => convert_value(&args, &VbaType::Double)?,
        "cdec" => convert_value(&args, &VbaType::Decimal)?,
        "cint" => convert_value(&args, &VbaType::Integer)?,
        "clng" => convert_value(&args, &VbaType::Long)?,
        "clnglng" => convert_value(&args, &VbaType::LongLong)?,
        "clngptr" => convert_value(&args, &VbaType::LongPtr)?,
        "csng" => convert_value(&args, &VbaType::Single)?,
        "cstr" => convert_value(&args, &VbaType::String)?,
        "cvar" => {
            require_args(&args, 1, 1)?;
            arg_required(&args, 0)?.clone()
        }
        "cverr" => {
            require_args(&args, 1, 1)?;
            let number = to_i32(arg_required(&args, 0)?)?;
            Value::Error(number)
        }
        "typename" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            let name = match value {
                Value::Object(Some(ObjectRef::Class(id))) => interp
                    .class_name(*id)
                    .unwrap_or_else(|| "Object".to_string()),
                Value::Object(Some(ObjectRef::Collection(_))) => "Collection".to_string(),
                Value::Object(Some(ObjectRef::Err)) => "ErrObject".to_string(),
                Value::Object(Some(ObjectRef::Host(_) | ObjectRef::HostObject(_))) => {
                    "Object".to_string()
                }
                other => other.type_name(),
            };
            Value::String(name)
        }
        "vartype" => {
            require_args(&args, 1, 1)?;
            Value::Long(arg_required(&args, 0)?.var_type())
        }
        "isarray" => bool_result(&args, |v| matches!(v, Value::Array(_)))?,
        "isdate" => bool_result(&args, |v| match v {
            Value::Date(_) => true,
            Value::String(text) => datetime::parse_date_text(text).is_some(),
            _ => false,
        })?,
        "isempty" => bool_result(&args, |v| matches!(v, Value::Empty))?,
        "iserror" => bool_result(&args, |v| matches!(v, Value::Error(_)))?,
        "ismissing" => {
            require_args(&args, 1, 1)?;
            Value::Bool(matches!(args.first(), Some(Value::Missing)))
        }
        "isnull" => bool_result(&args, |v| matches!(v, Value::Null))?,
        "isobject" => bool_result(&args, |v| matches!(v, Value::Object(_)))?,
        "isnumeric" => bool_result(&args, |v| match v {
            Value::Byte(_)
            | Value::Integer(_)
            | Value::Long(_)
            | Value::LongLong(_)
            | Value::LongPtr(_)
            | Value::Single(_)
            | Value::Double(_)
            | Value::Currency(_)
            | Value::Decimal(_)
            | Value::Empty => true,
            Value::String(text) => {
                let trimmed = text.trim();
                !trimmed.is_empty() && trimmed.parse::<f64>().is_ok_and(f64::is_finite)
            }
            _ => false,
        })?,
        "array" => {
            let cells = args.len();
            interp.check_array_cells(cells)?;
            let elements: Vec<Value> = args
                .into_iter()
                .map(|value| {
                    if matches!(value, Value::Missing) {
                        Value::Empty
                    } else {
                        value
                    }
                })
                .collect();
            Value::Array(Rc::new(RefCell::new(VbaArray::from_elements(
                elements,
                VbaType::Variant,
            ))))
        }
        "lbound" => bound_function(&args, true)?,
        "ubound" => bound_function(&args, false)?,
        "hex" => {
            require_args(&args, 1, 1)?;
            Value::String(format_radix(arg_required(&args, 0)?, false)?)
        }
        "oct" => {
            require_args(&args, 1, 1)?;
            Value::String(format_radix(arg_required(&args, 0)?, true)?)
        }
        "str" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let text = to_text(value)?;
                Value::String(if text.starts_with('-') {
                    text
                } else {
                    format!(" {text}")
                })
            }
        }
        "val" => {
            require_args(&args, 1, 1)?;
            Value::Double(val_parse(&to_text(arg_required(&args, 0)?)?))
        }

        // ---- strings ------------------------------------------------------
        "len" | "lenb" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let text = to_text(value)?;
                let length = if lower == "len" {
                    text.chars().count()
                } else {
                    encode_codepage(&text, code_page_for(interp))?.len()
                };
                Value::Long(length as i32)
            }
        }
        "left" | "leftb" => string_left_right(interp, &args, true, lower == "left")?,
        "right" | "rightb" => string_left_right(interp, &args, false, lower == "right")?,
        "mid" | "midb" => string_mid(interp, &args, lower == "mid")?,
        "instr" | "instrb" => string_instr(interp, &args, lower == "instr", default_compare)?,
        "instrrev" => string_instrrev(interp, &args, default_compare)?,
        "replace" => string_replace(interp, &args, default_compare)?,
        "split" => string_split(interp, &args, default_compare)?,
        "join" => string_join(&args)?,
        "filter" => string_filter(interp, &args, default_compare)?,
        "trim" | "ltrim" | "rtrim" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let text = to_text(value)?;
                let trimmed = match lower {
                    "trim" => text.trim_matches(' ').to_string(),
                    "ltrim" => text.trim_start_matches(' ').to_string(),
                    _ => text.trim_end_matches(' ').to_string(),
                };
                Value::String(trimmed)
            }
        }
        "lcase" | "ucase" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let text = to_text(value)?;
                Value::String(if lower == "lcase" {
                    text.to_lowercase()
                } else {
                    text.to_uppercase()
                })
            }
        }
        "asc" | "ascb" | "ascw" => {
            require_args(&args, 1, 1)?;
            let text = to_text(arg_required(&args, 0)?)?;
            let codepage = code_page_for(interp);
            let result = match lower {
                "ascb" => encode_codepage(&text, codepage)?
                    .first()
                    .map(|b| i32::from(*b)),
                "asc" => text.chars().next().map(|c| c as i32),
                _ => text.encode_utf16().next().map(i32::from),
            }
            .ok_or_else(|| vba(error_number::INVALID_CALL, "string is empty"))?;
            Value::Long(result)
        }
        "chr" | "chrb" | "chrw" => {
            require_args(&args, 1, 1)?;
            let code = to_i64(arg_required(&args, 0)?, 0, 65_535)?;
            let text = match lower {
                "chr" => {
                    if code > 255 {
                        return Err(vba(error_number::INVALID_CALL, "Chr code must be 0..255"));
                    }
                    char::from_u32(code as u32)
                        .map_or_else(|| "\u{FFFD}".to_string(), |ch| ch.to_string())
                }
                "chrb" => {
                    let byte = (code & 0xFF) as u8;
                    let codepage = code_page_for(interp);
                    if codepage == 65001 {
                        char::from_u32(u32::from(byte))
                            .map_or_else(|| "\u{FFFD}".to_string(), |ch| ch.to_string())
                    } else {
                        decode_codepage(&[byte], codepage)?
                    }
                }
                _ => char::from_u32(code as u32)
                    .map_or_else(|| "\u{FFFD}".to_string(), |ch| ch.to_string()),
            };
            Value::String(text)
        }
        "strcomp" => string_strcomp(interp, &args, default_compare)?,
        "strreverse" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let text = to_text(value)?;
                Value::String(text.chars().rev().collect())
            }
        }
        "strconv" => {
            require_args(&args, 2, 3)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let text = to_text(value)?;
                let conversion = to_i32(arg_required(&args, 1)?)?;
                let codepage = code_page_for(interp);
                match conversion {
                    1 => Value::String(text.to_uppercase()),
                    2 => Value::String(text.to_lowercase()),
                    3 => Value::String(proper_case(&text)),
                    64 => {
                        let mut bytes = Vec::with_capacity(text.len());
                        for ch in text.chars() {
                            let code = u32::from(ch);
                            if code > 0xFF {
                                return Err(vba(
                                    error_number::INVALID_CALL,
                                    "StrConv vbUnicode input must be a byte string (chars 0..255)",
                                ));
                            }
                            bytes.push(code as u8);
                        }
                        Value::String(decode_codepage(&bytes, codepage)?)
                    }
                    128 => {
                        let bytes = encode_codepage(&text, codepage)?;
                        Value::String(bytes.into_iter().map(char::from).collect())
                    }
                    _ => {
                        return Err(vba(
                            error_number::INVALID_CALL,
                            format!(
                                "StrConv conversion {conversion} is not supported (supported: 1, 2, 3, vbUnicode 64, vbFromUnicode 128)"
                            ),
                        ));
                    }
                }
            }
        }
        "space" | "spc" => {
            require_args(&args, 1, 1)?;
            let count = to_i64(arg_required(&args, 0)?, 0, i64::from(i32::MAX))? as usize;
            if count > interp.limits.max_string_bytes {
                return Err(RuntimeError::StringLimitExceeded {
                    bytes: count,
                    limit: interp.limits.max_string_bytes,
                });
            }
            Value::String(" ".repeat(count))
        }
        "string" => {
            require_args(&args, 2, 2)?;
            let count = to_i64(arg_required(&args, 0)?, 0, i64::from(i32::MAX))? as usize;
            let second = arg_required(&args, 1)?;
            let ch = match second {
                Value::String(text) => text.chars().next().unwrap_or('\0'),
                Value::Null => '\0',
                other => {
                    let code = to_i64(other, 0, 65_535)?;
                    char::from_u32((code & 0xFF) as u32).unwrap_or('\0')
                }
            };
            let bytes = count.saturating_mul(ch.len_utf8());
            if bytes > interp.limits.max_string_bytes {
                return Err(RuntimeError::StringLimitExceeded {
                    bytes,
                    limit: interp.limits.max_string_bytes,
                });
            }
            Value::String(std::iter::repeat_n(ch, count).collect())
        }
        "format" => format_function(interp, &args)?,
        "formatnumber" | "formatpercent" | "formatcurrency" => {
            format_number_variant(interp, lower, &args)?
        }
        "formatdatetime" => format_datetime_variant(interp, &args)?,

        // ---- math ---------------------------------------------------------
        "abs" => math_abs(&args)?,
        "int" => math_int_fix(&args, true)?,
        "fix" => math_int_fix(&args, false)?,
        "round" => math_round(&args)?,
        "sgn" => {
            require_args(&args, 1, 1)?;
            let value = arg_required(&args, 0)?;
            if matches!(value, Value::Null) {
                Value::Null
            } else {
                let number = to_f64(value)?;
                Value::Integer(if number > 0.0 {
                    1
                } else if number < 0.0 {
                    -1
                } else {
                    0
                })
            }
        }
        "sqr" => math_unary(&args, "Sqr", |v| {
            if v < 0.0 {
                Err(vba(5, "Sqr argument must be non-negative"))
            } else {
                Ok(v.sqrt())
            }
        })?,
        "exp" => math_unary(&args, "Exp", |v| {
            let result = v.exp();
            if !result.is_finite() {
                Err(vba(error_number::OVERFLOW, "Exp overflow"))
            } else {
                Ok(result)
            }
        })?,
        "log" => math_unary(&args, "Log", |v| {
            if v <= 0.0 {
                Err(vba(5, "Log argument must be positive"))
            } else {
                Ok(v.ln())
            }
        })?,
        "sin" => math_unary(&args, "Sin", |v| Ok(v.sin()))?,
        "cos" => math_unary(&args, "Cos", |v| Ok(v.cos()))?,
        "tan" => math_unary(&args, "Tan", |v| Ok(v.tan()))?,
        "atan" => math_unary(&args, "Atan", |v| Ok(v.atan()))?,

        // ---- financial ----------------------------------------------------
        "ddb" => financial_ddb(&args)?,
        "fv" => financial_fv(&args)?,
        "ipmt" => financial_ipmt_ppmt(&args, true)?,
        "ppmt" => financial_ipmt_ppmt(&args, false)?,
        "irr" => financial_irr(&args)?,
        "mirr" => financial_mirr(&args)?,
        "nper" => financial_nper(&args)?,
        "npv" => financial_npv(&args)?,
        "pmt" => financial_pmt_fn(&args)?,
        "pv" => financial_pv(&args)?,
        "rate" => financial_rate(&args)?,
        "sln" => financial_sln(&args)?,
        "syd" => financial_syd(&args)?,

        // ---- date/time ----------------------------------------------------
        "date" => {
            let serial = host_now_serial(interp)?;
            Value::Date(serial.floor())
        }
        "time" => {
            let serial = host_now_serial(interp)?;
            Value::Date(datetime::time_fraction(serial))
        }
        "now" => Value::Date(host_now_serial(interp)?),
        "timer" => {
            let seconds = interp.bridge_timer()?.ok_or_else(|| {
                unsupported(
                    "vba.capability.clock_unavailable",
                    "Timer",
                    "host clock/timer service is not available",
                )
            })?;
            Value::Single(seconds as f32)
        }
        "dateadd" => date_add(&args)?,
        "datediff" => date_diff(&args)?,
        "datepart" => date_part(&args)?,
        "dateserial" => date_serial_fn(&args)?,
        "datevalue" => date_value_fn(&args)?,
        "timeserial" => time_serial_fn(&args)?,
        "timevalue" => time_value_fn(&args)?,
        "monthname" => month_name_fn(&args)?,
        "weekdayname" => weekday_name_fn(&args)?,
        "weekday" => weekday_fn(&args)?,
        "year" | "month" | "day" | "hour" | "minute" | "second" => date_component_fn(lower, &args)?,

        // ---- misc ---------------------------------------------------------
        "iif" => {
            require_args(&args, 3, 3)?;
            let condition = arg_required(&args, 0)?.to_bool()?;
            if condition {
                arg_required(&args, 1)?.clone()
            } else {
                arg_required(&args, 2)?.clone()
            }
        }
        "choose" => {
            require_args(&args, 1, 30)?;
            let index = to_i64(arg_required(&args, 0)?, i64::MIN, i64::MAX)?;
            if index < 1 || (index as usize) >= args.len() {
                Value::Null
            } else {
                args[index as usize].clone()
            }
        }
        "switch" => {
            if !args.len().is_multiple_of(2) {
                return Err(vba(
                    error_number::WRONG_ARGUMENT_COUNT,
                    "Switch requires expression/value pairs",
                ));
            }
            let mut result = Value::Null;
            for pair in args.chunks(2) {
                if pair[0].to_bool()? {
                    result = pair[1].clone();
                    break;
                }
            }
            result
        }
        "partition" => partition_fn(&args)?,
        "randomize" => {
            require_args(&args, 0, 1)?;
            let seed = match arg_optional(&args, 0) {
                Some(value) => {
                    let number = to_f64(value)?;
                    if !number.is_finite() {
                        return Err(vba(5, "Randomize seed must be finite"));
                    }
                    if number.fract() == 0.0 && number >= 0.0 && number <= u64::MAX as f64 {
                        number as u64
                    } else {
                        number.to_bits()
                    }
                }
                None => interp.bridge_random_seed()?.ok_or_else(|| {
                    unsupported(
                        "vba.capability.random_unavailable",
                        "Randomize",
                        "host did not provide a deterministic RNG seed",
                    )
                })?,
            };
            interp.reseed_rng(seed);
            Value::Empty
        }
        "rnd" => {
            require_args(&args, 0, 1)?;
            match arg_optional(&args, 0) {
                None => Value::Single(interp.rng_next_single()),
                Some(value) => {
                    let number = to_f64(value)?;
                    if number > 0.0 {
                        Value::Single(interp.rng_next_single())
                    } else if number == 0.0 {
                        Value::Single(interp.rng_last())
                    } else {
                        Value::Single(interp.rng_negative_seed(number as f32))
                    }
                }
            }
        }
        "rgb" => {
            require_args(&args, 3, 3)?;
            let mut channels = [0i64; 3];
            for (index, slot) in channels.iter_mut().enumerate() {
                let value = to_i64(arg_required(&args, index)?, 0, 255)?;
                *slot = value;
            }
            let color = channels[0] | (channels[1] << 8) | (channels[2] << 16);
            Value::Long(color as i32)
        }
        "qbcolor" => {
            const PALETTE: [(u8, u8, u8); 16] = [
                (0, 0, 0),
                (0x80, 0, 0),
                (0, 0x80, 0),
                (0x80, 0x80, 0),
                (0, 0, 0x80),
                (0x80, 0, 0x80),
                (0, 0x80, 0x80),
                (0xC0, 0xC0, 0xC0),
                (0x80, 0x80, 0x80),
                (0xFF, 0, 0),
                (0, 0xFF, 0),
                (0xFF, 0xFF, 0),
                (0, 0, 0xFF),
                (0xFF, 0, 0xFF),
                (0, 0xFF, 0xFF),
                (0xFF, 0xFF, 0xFF),
            ];
            require_args(&args, 1, 1)?;
            let index = to_i64(arg_required(&args, 0)?, 0, 15)? as usize;
            let (r, g, b) = PALETTE[index];
            Value::Long(i32::from(b) << 16 | i32::from(g) << 8 | i32::from(r))
        }
        "msgbox" => {
            require_args(&args, 1, 5)?;
            let prompt = to_text(arg_required(&args, 0)?)?;
            let buttons = match arg_optional(&args, 1) {
                Some(value) => to_i32(value)? as u32,
                None => 0,
            };
            let title = match arg_optional(&args, 2) {
                Some(value) => to_text(value)?,
                None => String::new(),
            };
            let message = VbaMessage {
                prompt,
                buttons,
                title,
                kind: buttons & 0xF0,
            };
            let button = interp.bridge_msg_box(message)?;
            Value::Long(button as i32)
        }
        "inputbox" => {
            require_args(&args, 1, 7)?;
            let prompt = to_text(arg_required(&args, 0)?)?;
            let title = match arg_optional(&args, 1) {
                Some(value) => to_text(value)?,
                None => String::new(),
            };
            let default_value = match arg_optional(&args, 2) {
                Some(value) => to_text(value)?,
                None => String::new(),
            };
            let request = VbaInputRequest {
                prompt,
                title,
                default_value,
                kind: 0,
            };
            Value::String(interp.bridge_input_box(request)?)
        }
        "environ" => {
            require_args(&args, 1, 2)?;
            let name = to_text(arg_required(&args, 0)?)?;
            match interp.bridge_environment(&name)? {
                crate::capability::CapabilityResult::Environment(Some(value)) => {
                    Value::String(value)
                }
                crate::capability::CapabilityResult::Environment(None) => {
                    Value::String(String::new())
                }
                crate::capability::CapabilityResult::Denied { code, detail } => {
                    return Err(unsupported(
                        "vba.capability.environment_unavailable",
                        "Environ",
                        format!("{code}: {detail}"),
                    ));
                }
                crate::capability::CapabilityResult::Timeout { detail } => {
                    return Err(unsupported("vba.capability.timeout", "Environ", detail));
                }
                _ => Value::String(String::new()),
            }
        }
        "doevents" => {
            require_args(&args, 0, 0)?;
            interp.bridge_host_control(
                crate::capability::HostControlOperation::DoEvents,
                "DoEvents",
            )?;
            Value::Long(0)
        }
        "beep" => {
            require_args(&args, 0, 0)?;
            interp.bridge_host_control(crate::capability::HostControlOperation::Beep, "Beep")?;
            Value::Empty
        }
        "wait" => {
            require_args(&args, 1, 1)?;
            let milliseconds = to_i64(arg_required(&args, 0)?, 0, i64::from(u32::MAX))? as u64;
            interp.bridge_host_control(
                crate::capability::HostControlOperation::Wait { milliseconds },
                "Wait",
            )?;
            Value::Empty
        }
        "shell" => {
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.shell_blocked",
                construct: "Shell".to_string(),
                detail: "process spawning via Shell is blocked by the VBA sandbox".to_string(),
            });
        }
        "createobject" => {
            require_args(&args, 1, 2)?;
            if args.len() > 1
                && !matches!(arg_optional(&args, 1), Some(Value::Empty | Value::Missing))
            {
                return Err(RuntimeError::Denied {
                    code: "vba.sandbox.createobject_blocked",
                    construct: "CreateObject(remote server)".to_string(),
                    detail: "remote DCOM/COM+ activation is blocked by the sandbox".to_string(),
                });
            }
            let prog_id = to_text(arg_required(&args, 0)?)?;
            interp.create_host_object(&prog_id, &[])?
        }
        "getobject" => {
            require_args(&args, 1, 2)?;
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.getobject_blocked",
                construct: "GetObject".to_string(),
                detail: "arbitrary COM object activation via GetObject is blocked; use CreateObject with an allowlisted ProgID".to_string(),
            });
        }
        "savesetting" | "getsetting" | "deletesetting" | "getallsettings" => {
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.registry_blocked",
                construct: original.to_string(),
                detail: "registry access is blocked by the VBA sandbox".to_string(),
            });
        }
        "sendkeys" | "appactivate" => {
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.ui_automation_blocked",
                construct: original.to_string(),
                detail: "UI automation is blocked by the VBA sandbox".to_string(),
            });
        }
        "imestatus" | "macid" | "macscript" => {
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.os_platform_blocked",
                construct: original.to_string(),
                detail: "OS/IME platform integration is blocked by the VBA sandbox".to_string(),
            });
        }
        "error" => {
            require_args(&args, 0, 1)?;
            let number = match arg_optional(&args, 0) {
                Some(value) => to_i32(value)?,
                None => 0,
            };
            Value::String(crate::value::vba_error_description(number))
        }
        "command" => {
            require_args(&args, 0, 0)?;
            // No ambient host command line exists in the deterministic sandbox.
            Value::String(String::new())
        }
        "callbyname" => {
            require_args(&args, 3, usize::MAX)?;
            interp.builtin_call_by_name(&args)?
        }
        "erl" => {
            require_args(&args, 0, 0)?;
            let line = interp.err_line();
            Value::Long(i32::try_from(line).unwrap_or(i32::MAX))
        }
        "tab" => {
            require_args(&args, 1, 1)?;
            let column = to_i64(arg_required(&args, 0)?, 0, i64::from(i32::MAX))?;
            let count = usize::try_from(column.saturating_sub(1).max(0)).unwrap_or(usize::MAX);
            if count > interp.limits.max_string_bytes {
                return Err(RuntimeError::StringLimitExceeded {
                    bytes: count,
                    limit: interp.limits.max_string_bytes,
                });
            }
            Value::String(" ".repeat(count))
        }
        "dir" | "filelen" | "filedatetime" | "freefile" | "eof" | "lof" | "seek" | "input"
        | "getattr" | "setattr" | "filecopy" | "kill" | "mkdir" | "rmdir" | "chdir" | "chdrive"
        | "curdir" | "reset" | "name" | "fileattr" | "loc" => {
            return interp.file_builtin(original, lower, &args);
        }
        "webservice" => {
            require_args(&args, 1, 1)?;
            let url = to_text(arg_required(&args, 0)?)?;
            let request = crate::capability::HttpRequest::get(url);
            let response = interp.http_fetch(request)?;
            Value::String(String::from_utf8_lossy(&response.body).into_owned())
        }
        "clipboard" => {
            return Err(unsupported(
                "vba.capability.capability_required",
                "Clipboard",
                "use the Clipboard host object through the capability bridge",
            ));
        }
        _ => {
            return Err(vba(
                error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                format!("unknown builtin '{original}'"),
            ));
        }
    };
    interp.check_string_value(&result)?;
    Ok(result)
}

#[derive(Debug, Clone, Copy)]
enum FormatCondition {
    Lt(f64),
    Le(f64),
    Gt(f64),
    Ge(f64),
    Eq(f64),
    Ne(f64),
}

#[derive(Debug, Clone)]
enum NumToken {
    Char(char),
    Digit(char),
    Dot,
    Comma,
    Percent,
    Exp(char, bool),
}

#[derive(Debug, Clone)]
struct ParsedNumericSection {
    condition: Option<FormatCondition>,
    prefix: String,
    suffix: String,
    int_spec: Vec<char>,
    frac_spec: Vec<char>,
    has_decimal: bool,
    grouping: bool,
    scale_commas: usize,
    percents: usize,
    scientific: Option<(char, bool, usize)>,
    literal_only: Option<String>,
    empty: bool,
}

fn partition_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 4, 4)?;
    let number = fin_number(arg_required(args, 0)?)?;
    let start = fin_number(arg_required(args, 1)?)?;
    let stop = fin_number(arg_required(args, 2)?)?;
    let interval = fin_number(arg_required(args, 3)?)?;
    if interval <= 0.0 {
        return Err(vba(5, "Partition interval must be positive"));
    }
    if number < start || number > stop {
        return Ok(Value::String(String::new()));
    }
    if start > stop {
        return Ok(Value::String(String::new()));
    }
    let bucket = ((number - start) / interval).floor();
    let bucket_start = start + bucket * interval;
    let mut bucket_end = bucket_start + interval - 1.0;
    if bucket_end > stop {
        bucket_end = stop;
    }
    let format_number = |value: f64| -> String {
        if value.fract() == 0.0 {
            format!("{}", value as i64)
        } else {
            format!("{value}")
        }
    };
    let start_text = format_number(bucket_start);
    let end_text = format_number(bucket_end);
    let stop_width = format_number(stop).len();
    Ok(Value::String(format!(
        "{start_text:>stop_width$}:{end_text:>stop_width$}"
    )))
}
