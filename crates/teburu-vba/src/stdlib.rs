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

use std::cell::RefCell;
use std::rc::Rc;

use crate::datetime;
use crate::host::{VbaInputRequest, VbaMessage};
use crate::interpreter::{Interpreter, RuntimeError};
use crate::lexer::Span;
use crate::value::{Decimal, ObjectRef, Value, ValueError, VbaArray, VbaType, error_number};

/// Returns whether `lower_name` names a built-in runtime function handled by
/// this slice (including capability-gated file functions).
#[must_use]
pub(crate) fn is_builtin_function(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "cbool"
            | "cbyte"
            | "ccur"
            | "cdate"
            | "cdbl"
            | "cdec"
            | "cint"
            | "clng"
            | "clnglng"
            | "clngptr"
            | "csng"
            | "cstr"
            | "cvar"
            | "cverr"
            | "cvdate"
            | "typename"
            | "vartype"
            | "isarray"
            | "isdate"
            | "isempty"
            | "iserror"
            | "ismissing"
            | "isnull"
            | "isnumeric"
            | "isobject"
            | "array"
            | "lbound"
            | "ubound"
            | "hex"
            | "oct"
            | "str"
            | "val"
            | "len"
            | "lenb"
            | "left"
            | "leftb"
            | "right"
            | "rightb"
            | "mid"
            | "midb"
            | "instr"
            | "instrb"
            | "instrrev"
            | "replace"
            | "split"
            | "join"
            | "filter"
            | "trim"
            | "ltrim"
            | "rtrim"
            | "lcase"
            | "ucase"
            | "asc"
            | "ascb"
            | "ascw"
            | "chr"
            | "chrb"
            | "chrw"
            | "strcomp"
            | "strreverse"
            | "strconv"
            | "space"
            | "string"
            | "format"
            | "formatnumber"
            | "formatpercent"
            | "formatcurrency"
            | "formatdatetime"
            | "abs"
            | "int"
            | "fix"
            | "round"
            | "sgn"
            | "sqr"
            | "exp"
            | "log"
            | "sin"
            | "cos"
            | "tan"
            | "atan"
            | "ddb"
            | "fv"
            | "ipmt"
            | "irr"
            | "mirr"
            | "nper"
            | "npv"
            | "pmt"
            | "ppmt"
            | "pv"
            | "rate"
            | "sln"
            | "syd"
            | "date"
            | "time"
            | "now"
            | "timer"
            | "dateadd"
            | "datediff"
            | "datepart"
            | "dateserial"
            | "datevalue"
            | "timeserial"
            | "timevalue"
            | "monthname"
            | "weekdayname"
            | "weekday"
            | "year"
            | "month"
            | "day"
            | "hour"
            | "minute"
            | "second"
            | "iif"
            | "choose"
            | "switch"
            | "partition"
            | "randomize"
            | "rnd"
            | "rgb"
            | "qbcolor"
            | "msgbox"
            | "inputbox"
            | "environ"
            | "dir"
            | "filelen"
            | "filedatetime"
            | "freefile"
            | "eof"
            | "lof"
            | "seek"
            | "input"
            | "getattr"
            | "setattr"
            | "filecopy"
            | "kill"
            | "mkdir"
            | "rmdir"
            | "chdir"
            | "curdir"
            | "webservice"
            | "clipboard"
            | "shell"
            | "createobject"
            | "getobject"
            | "savesetting"
            | "getsetting"
            | "deletesetting"
            | "sendkeys"
            | "appactivate"
    )
}

/// Returns whether `lower_name` is a builtin function or intrinsic constant.
#[must_use]
pub(crate) fn is_builtin_name(lower_name: &str) -> bool {
    is_builtin_function(lower_name) || intrinsic_constant(lower_name).is_some()
}

/// Returns whether `lower_name` is a built-in type name.
#[must_use]
pub(crate) fn is_builtin_type(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "empty"
            | "null"
            | "boolean"
            | "bool"
            | "byte"
            | "integer"
            | "long"
            | "longlong"
            | "longptr"
            | "single"
            | "double"
            | "currency"
            | "decimal"
            | "date"
            | "string"
            | "variant"
            | "object"
            | "collection"
    )
}

/// VBA intrinsic constants (deterministic fixed values).
#[must_use]
pub(crate) fn intrinsic_constant(lower_name: &str) -> Option<Value> {
    Some(match lower_name {
        "vbcrlf" => Value::String("\r\n".to_string()),
        "vbcr" => Value::String("\r".to_string()),
        "vblf" => Value::String("\n".to_string()),
        "vbtab" => Value::String("\t".to_string()),
        "vbnullstring" => Value::String(String::new()),
        "vbnullchar" => Value::String("\0".to_string()),
        "vbback" => Value::String("\u{0008}".to_string()),
        "vbformfeed" => Value::String("\u{000C}".to_string()),
        "vbverticaltab" => Value::String("\u{000B}".to_string()),
        "vbobjecterror" => Value::Long(-2_147_221_504),
        "vbempty" => Value::Long(0),
        "vbnull" => Value::Long(1),
        "vbinteger" => Value::Long(2),
        "vblong" => Value::Long(3),
        "vbsingle" => Value::Long(4),
        "vbdouble" => Value::Long(5),
        "vbcurrency" => Value::Long(6),
        "vbdate" => Value::Long(7),
        "vbstring" => Value::Long(8),
        "vbobject" => Value::Long(9),
        "vberror" => Value::Long(10),
        "vbboolean" => Value::Long(11),
        "vbvariant" => Value::Long(12),
        "vbdataobject" => Value::Long(13),
        "vbdecimal" => Value::Long(14),
        "vbbyte" => Value::Long(17),
        "vbarray" => Value::Long(0x2000),
        "vbok" => Value::Long(1),
        "vbcancel" => Value::Long(2),
        "vbabort" => Value::Long(3),
        "vbretry" => Value::Long(4),
        "vbignore" => Value::Long(5),
        "vbyes" => Value::Long(6),
        "vbno" => Value::Long(7),
        "vbokonly" => Value::Long(0),
        "vbokcancel" => Value::Long(1),
        "vbabortretryignore" => Value::Long(2),
        "vbyesnocancel" => Value::Long(3),
        "vbyesno" => Value::Long(4),
        "vbretrycancel" => Value::Long(5),
        "vbcritical" => Value::Long(16),
        "vbquestion" => Value::Long(32),
        "vbexclamation" => Value::Long(48),
        "vbinformation" => Value::Long(64),
        "vbgeneraldate" => Value::Long(0),
        "vblongdate" => Value::Long(1),
        "vbshortdate" => Value::Long(2),
        "vblongtime" => Value::Long(3),
        "vbshorttime" => Value::Long(4),
        "vbsunday" => Value::Long(1),
        "vbmonday" => Value::Long(2),
        "vbtuesday" => Value::Long(3),
        "vbwednesday" => Value::Long(4),
        "vbthursday" => Value::Long(5),
        "vbfriday" => Value::Long(6),
        "vbsaturday" => Value::Long(7),
        "vbfirstjan1" => Value::Long(1),
        "vbfirstfourdays" => Value::Long(2),
        "vbfirstfullweek" => Value::Long(3),
        "vbbinarycompare" => Value::Long(0),
        "vbtextcompare" => Value::Long(1),
        "vbdatabasecompare" => Value::Long(2),
        "vbuppercase" => Value::Long(1),
        "vblowercase" => Value::Long(2),
        "vbpropercase" => Value::Long(3),
        "vbunicode" => Value::Long(64),
        "vbfromunicode" => Value::Long(128),
        "vbtrue" => Value::Long(-1),
        "vbfalse" => Value::Long(0),
        "vbusedefault" => Value::Long(-2),
        _ => return None,
    })
}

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
        None | Some(Value::Missing) | Some(Value::Empty) => Ok(matches!(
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
#[allow(clippy::too_many_lines)]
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
        "cbool" => convert_value(&args, VbaType::Boolean)?,
        "cbyte" => convert_value(&args, VbaType::Byte)?,
        "ccur" => convert_value(&args, VbaType::Currency)?,
        "cdate" | "cvdate" => convert_value(&args, VbaType::Date)?,
        "cdbl" => convert_value(&args, VbaType::Double)?,
        "cdec" => convert_value(&args, VbaType::Decimal)?,
        "cint" => convert_value(&args, VbaType::Integer)?,
        "clng" => convert_value(&args, VbaType::Long)?,
        "clnglng" => convert_value(&args, VbaType::LongLong)?,
        "clngptr" => convert_value(&args, VbaType::LongPtr)?,
        "csng" => convert_value(&args, VbaType::Single)?,
        "cstr" => convert_value(&args, VbaType::String)?,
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
            | Value::Decimal(_) => true,
            Value::Empty => true,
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
                    text.len()
                };
                Value::Long(length as i32)
            }
        }
        "left" | "leftb" => string_left_right(&args, true, lower == "left")?,
        "right" | "rightb" => string_left_right(&args, false, lower == "right")?,
        "mid" | "midb" => string_mid(&args, lower == "mid")?,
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
            let result = match lower {
                "ascb" => text.as_bytes().first().map(|b| i32::from(*b)),
                "asc" => text.chars().next().map(|c| c as i32),
                _ => text.encode_utf16().next().map(i32::from),
            }
            .ok_or_else(|| vba(error_number::INVALID_CALL, "string is empty"))?;
            Value::Long(result)
        }
        "chr" | "chrb" | "chrw" => {
            require_args(&args, 1, 1)?;
            let code = to_i64(arg_required(&args, 0)?, 0, 65_535)?;
            let ch = match lower {
                "chr" => {
                    if code > 255 {
                        return Err(vba(error_number::INVALID_CALL, "Chr code must be 0..255"));
                    }
                    char::from_u32(code as u32)
                }
                "chrb" => char::from_u32((code & 0xFF) as u32),
                _ => char::from_u32(code as u32),
            }
            .unwrap_or('\u{FFFD}');
            Value::String(ch.to_string())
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
                match conversion {
                    1 => Value::String(text.to_uppercase()),
                    2 => Value::String(text.to_lowercase()),
                    3 => Value::String(proper_case(&text)),
                    64 | 128 => Value::String(text),
                    _ => {
                        return Err(vba(
                            error_number::INVALID_CALL,
                            format!("StrConv conversion {conversion} is not supported"),
                        ));
                    }
                }
            }
        }
        "space" => {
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
        "format" => format_function(&args)?,
        "formatnumber" | "formatpercent" | "formatcurrency" => format_number_variant(lower, &args)?,
        "formatdatetime" => format_datetime_variant(&args)?,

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
            require_args(&args, 1, 1)?;
            let index = to_i64(arg_required(&args, 0)?, 0, 15)? as usize;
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
        "savesetting" | "getsetting" | "deletesetting" => {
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
        "dir" | "filelen" | "filedatetime" | "freefile" | "eof" | "lof" | "seek" | "input"
        | "getattr" | "setattr" | "filecopy" | "kill" | "mkdir" | "rmdir" | "chdir" | "chdrive"
        | "curdir" | "reset" | "name" => {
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

fn convert_value(args: &[Value], ty: VbaType) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    Ok(value.coerce_to(&ty)?)
}

fn bool_result(
    args: &[Value],
    predicate: impl FnOnce(&Value) -> bool,
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    Ok(Value::Bool(predicate(arg_required(args, 0)?)))
}

fn bound_function(args: &[Value], lower: bool) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let array_value = arg_required(args, 0)?;
    let array = match array_value {
        Value::Array(array) => array.borrow(),
        _ => {
            return Err(vba(
                error_number::TYPE_MISMATCH,
                "LBound/UBound requires an array",
            ));
        }
    };
    if array.dims.is_empty() {
        return Err(vba(
            error_number::SUBSCRIPT_OUT_OF_RANGE,
            "array is not allocated",
        ));
    }
    let dimension = match arg_optional(args, 1) {
        Some(value) => to_i64(value, 1, i64::from(i32::MAX))? as usize,
        None => 1,
    };
    let bound = if lower {
        array.lower_bound(dimension)?
    } else {
        array.upper_bound(dimension)?
    };
    Ok(Value::Long(bound))
}

fn format_radix(value: &Value, octal: bool) -> Result<String, RuntimeError> {
    if matches!(value, Value::Null) {
        return Err(ValueError::invalid_null().into());
    }
    let bits = match value {
        Value::Byte(v) => u64::from(*v),
        Value::Integer(v) => u64::from(*v as u16),
        Value::Long(v) => u64::from(*v as u32),
        Value::LongLong(v) | Value::LongPtr(v) => *v as u64,
        other => {
            let number = other.to_rounded_i64(i128::from(i64::MIN), i128::from(i64::MAX))?;
            let bits = if let Ok(value32) = i32::try_from(number) {
                u64::from(value32 as u32)
            } else {
                number as u64
            };
            if octal {
                return Ok(format!("{bits:o}"));
            }
            return Ok(format!("{bits:X}"));
        }
    };
    if octal {
        Ok(format!("{bits:o}"))
    } else {
        Ok(format!("{bits:X}"))
    }
}

fn val_parse(text: &str) -> f64 {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return 0.0;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("&h") {
        let digits: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_hexdigit())
            .collect();
        return u64::from_str_radix(&digits, 16).map_or(0.0, |v| v as f64);
    }
    if let Some(rest) = lower.strip_prefix("&o") {
        let digits: String = rest
            .chars()
            .take_while(|ch| ('0'..='7').contains(ch))
            .collect();
        return u64::from_str_radix(&digits, 8).map_or(0.0, |v| v as f64);
    }
    let mut collected = String::new();
    let mut chars = trimmed.chars().peekable();
    if matches!(chars.peek(), Some('+') | Some('-')) {
        collected.push(chars.next().expect("peeked"));
    }
    let mut seen_dot = false;
    let mut seen_exp = false;
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() {
            collected.push(ch);
            chars.next();
        } else if ch == '.' && !seen_dot && !seen_exp {
            seen_dot = true;
            collected.push(ch);
            chars.next();
        } else if (ch == 'e' || ch == 'E') && !seen_exp {
            let mut lookahead = chars.clone();
            lookahead.next();
            let next = lookahead.peek().copied();
            let valid = match next {
                Some('+') | Some('-') => lookahead.nth(1).is_some_and(|c| c.is_ascii_digit()),
                Some(c) => c.is_ascii_digit(),
                None => false,
            };
            if !valid {
                break;
            }
            seen_exp = true;
            collected.push('e');
            chars.next();
            if matches!(chars.peek(), Some('+') | Some('-')) {
                collected.push(chars.next().expect("peeked"));
            }
        } else {
            break;
        }
    }
    collected
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

fn string_left_right(args: &[Value], left: bool, chars: bool) -> Result<Value, RuntimeError> {
    require_args(args, 2, 2)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(value)?;
    let length = to_i64(arg_required(args, 1)?, 0, i64::from(i32::MAX))? as usize;
    if chars {
        let chars_vec: Vec<char> = text.chars().collect();
        let take = length.min(chars_vec.len());
        let result: String = if left {
            chars_vec[..take].iter().collect()
        } else {
            chars_vec[chars_vec.len() - take..].iter().collect()
        };
        Ok(Value::String(result))
    } else {
        let bytes = text.as_bytes();
        let take = length.min(bytes.len());
        let slice = if left {
            &bytes[..take]
        } else {
            &bytes[bytes.len() - take..]
        };
        Ok(Value::String(String::from_utf8_lossy(slice).into_owned()))
    }
}

fn string_mid(args: &[Value], chars: bool) -> Result<Value, RuntimeError> {
    require_args(args, 2, 3)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(value)?;
    let start = to_i64(arg_required(args, 1)?, 1, i64::from(i32::MAX))? as usize;
    let count = match arg_optional(args, 2) {
        Some(value) => Some(to_i64(value, 0, i64::from(i32::MAX))? as usize),
        None => None,
    };
    if chars {
        let chars_vec: Vec<char> = text.chars().collect();
        let start_index = start - 1;
        if start_index >= chars_vec.len() {
            return Ok(Value::String(String::new()));
        }
        let remaining = chars_vec.len() - start_index;
        let take = count.map_or(remaining, |count| count.min(remaining));
        Ok(Value::String(
            chars_vec[start_index..start_index + take].iter().collect(),
        ))
    } else {
        let bytes = text.as_bytes();
        let start_index = start - 1;
        if start_index >= bytes.len() {
            return Ok(Value::String(String::new()));
        }
        let remaining = bytes.len() - start_index;
        let take = count.map_or(remaining, |count| count.min(remaining));
        Ok(Value::String(
            String::from_utf8_lossy(&bytes[start_index..start_index + take]).into_owned(),
        ))
    }
}

fn find_substring(haystack: &str, needle: &str, text_compare: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if !text_compare {
        haystack.find(needle)
    } else {
        let hay_lower = haystack.to_lowercase();
        let needle_lower = needle.to_lowercase();
        hay_lower.find(&needle_lower).map(|byte_index| {
            // Map lowercase byte index back approximately by matching prefix
            // char count; deterministic for typical case-fold stable text.
            let prefix = &hay_lower[..byte_index.min(hay_lower.len())];
            let target_chars = prefix.chars().count();
            haystack
                .char_indices()
                .nth(target_chars)
                .map_or(byte_index, |(index, _)| index)
        })
    }
}

fn string_instr(
    interp: &Interpreter,
    args: &[Value],
    chars: bool,
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let (start, string1_index, string2_index, compare_index) = if args.len() == 2 {
        (1i64, 0usize, 1usize, None)
    } else if args.len() == 3 && !matches!(args[0], Value::Missing) {
        // InStr(start, string1, string2)
        let start = to_i64(arg_required(args, 0)?, 1, i64::from(i32::MAX))?;
        (start, 1usize, 2usize, None)
    } else {
        // InStr(start, string1, string2, compare)
        let start = if matches!(args[0], Value::Missing) {
            1
        } else {
            to_i64(arg_required(args, 0)?, 1, i64::from(i32::MAX))?
        };
        (start, 1usize, 2usize, args.get(3))
    };
    let string1 = arg_required(args, string1_index)?;
    let string2 = arg_required(args, string2_index)?;
    if matches!(string1, Value::Null) || matches!(string2, Value::Null) {
        return Ok(Value::Null);
    }
    let haystack = to_text(string1)?;
    let needle = to_text(string2)?;
    let _ = interp;
    let text_compare = compare_mode_from_value(compare_index, default_compare)?;
    let start_index = (start - 1) as usize;
    if !chars {
        // Byte-mode search works on raw bytes so arbitrary byte offsets never
        // split UTF-8 code points and never panic.
        let hay_bytes = haystack.as_bytes();
        let needle_bytes = needle.as_bytes();
        let start_byte = start_index.min(hay_bytes.len());
        if needle_bytes.is_empty() {
            return Ok(Value::Long((start_byte + 1) as i32));
        }
        if needle_bytes.len() > hay_bytes.len().saturating_sub(start_byte) {
            return Ok(Value::Long(0));
        }
        let eq = |a: u8, b: u8| {
            if text_compare {
                a.eq_ignore_ascii_case(&b)
            } else {
                a == b
            }
        };
        for position in start_byte..=hay_bytes.len() - needle_bytes.len() {
            if hay_bytes[position..position + needle_bytes.len()]
                .iter()
                .zip(needle_bytes)
                .all(|(a, b)| eq(*a, *b))
            {
                return Ok(Value::Long((position + 1) as i32));
            }
        }
        return Ok(Value::Long(0));
    }
    if start_index > haystack.len() {
        return Ok(Value::Long(0));
    }
    let char_start = (start - 1) as usize;
    let Some(slice) = haystack
        .char_indices()
        .nth(char_start)
        .map(|(index, _)| &haystack[index..])
    else {
        return Ok(Value::Long(0));
    };
    let found = find_substring(slice, &needle, text_compare);
    let position = match found {
        Some(offset) => (char_start + slice[..offset].chars().count() + 1) as i32,
        None => 0,
    };
    Ok(Value::Long(position))
}

fn string_instrrev(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let _ = interp;
    let string1 = arg_required(args, 0)?;
    let string2 = arg_required(args, 1)?;
    if matches!(string1, Value::Null) || matches!(string2, Value::Null) {
        return Ok(Value::Null);
    }
    let haystack = to_text(string1)?;
    let needle = to_text(string2)?;
    let start = match arg_optional(args, 2) {
        Some(value) => to_i64(value, -1, i64::from(i32::MAX))?,
        None => -1,
    };
    let text_compare = compare_mode_from_value(args.get(3), default_compare)?;
    let chars: Vec<char> = haystack.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    let start_pos = if start == -1 {
        chars.len()
    } else if start <= 0 {
        return Err(vba(5, "InStrRev start must be positive or -1"));
    } else {
        (start as usize).min(chars.len())
    };
    if needle_chars.is_empty() {
        return Ok(Value::Long(start_pos as i32));
    }
    if needle_chars.len() > start_pos {
        return Ok(Value::Long(0));
    }
    let normalize = |ch: char, fold: bool| {
        if fold {
            ch.to_lowercase().next().unwrap_or(ch)
        } else {
            ch
        }
    };
    let hay_norm: Vec<char> = chars
        .iter()
        .map(|ch| normalize(*ch, text_compare))
        .collect();
    let needle_norm: Vec<char> = needle_chars
        .iter()
        .map(|ch| normalize(*ch, text_compare))
        .collect();
    let mut position = 0;
    for end in (needle_norm.len()..=start_pos).rev() {
        let start_index = end - needle_norm.len();
        if hay_norm[start_index..end] == needle_norm[..] {
            position = start_index + 1;
            break;
        }
    }
    Ok(Value::Long(position as i32))
}

fn string_replace(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 3, 6)?;
    let _ = interp;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(expression)?;
    let find = to_text(arg_required(args, 1)?)?;
    let replacement = to_text(arg_required(args, 2)?)?;
    let start = match arg_optional(args, 3) {
        Some(value) => to_i64(value, 1, i64::from(i32::MAX))? as usize,
        None => 1,
    };
    let count = match arg_optional(args, 4) {
        Some(value) => to_i64(value, -1, i64::from(i32::MAX))?,
        None => -1,
    };
    let text_compare = compare_mode_from_value(args.get(5), default_compare)?;
    if find.is_empty() {
        return Ok(Value::String(text));
    }
    let chars: Vec<char> = text.chars().collect();
    if start > chars.len() + 1 {
        return Ok(Value::String(String::new()));
    }
    let prefix: String = chars[..start - 1].iter().collect();
    let rest: String = chars[start - 1..].iter().collect();
    let find_chars: Vec<char> = find.chars().collect();
    let mut result = prefix;
    let mut index = 0usize;
    let mut replaced = 0i64;
    let rest_chars: Vec<char> = rest.chars().collect();
    let fold = |ch: char| {
        if text_compare {
            ch.to_lowercase().next().unwrap_or(ch)
        } else {
            ch
        }
    };
    while index < rest_chars.len() {
        if count >= 0 && replaced >= count {
            result.extend(&rest_chars[index..]);
            break;
        }
        if index + find_chars.len() <= rest_chars.len()
            && rest_chars[index..index + find_chars.len()]
                .iter()
                .zip(&find_chars)
                .all(|(a, b)| fold(*a) == fold(*b))
        {
            result.push_str(&replacement);
            index += find_chars.len();
            replaced += 1;
        } else {
            result.push(rest_chars[index]);
            index += 1;
        }
    }
    Ok(Value::String(result))
}

fn string_split(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 4)?;
    let _ = interp;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let text = to_text(expression)?;
    let delimiter = match arg_optional(args, 1) {
        Some(value) => to_text(value)?,
        None => " ".to_string(),
    };
    let limit = match arg_optional(args, 2) {
        Some(value) => to_i64(value, -1, i64::from(i32::MAX))?,
        None => -1,
    };
    let text_compare = compare_mode_from_value(args.get(3), default_compare)?;
    let parts: Vec<String> = if text.is_empty() {
        vec![String::new()]
    } else if delimiter.is_empty() {
        vec![text]
    } else if limit == 0 {
        Vec::new()
    } else if !text_compare {
        if limit < 0 {
            text.split(&delimiter).map(str::to_string).collect()
        } else {
            text.splitn(limit as usize, &delimiter)
                .map(str::to_string)
                .collect()
        }
    } else {
        split_case_insensitive(&text, &delimiter, limit)
    };
    let elements: Vec<Value> = parts.into_iter().map(Value::String).collect();
    let cells = elements.len();
    interp.check_array_cells(cells)?;
    Ok(Value::Array(Rc::new(RefCell::new(
        VbaArray::from_elements(elements, VbaType::String),
    ))))
}

fn split_case_insensitive(text: &str, delimiter: &str, limit: i64) -> Vec<String> {
    let lower_text = text.to_lowercase();
    let lower_delim = delimiter.to_lowercase();
    let mut result = Vec::new();
    let mut remaining = lower_text.as_str();
    let mut original_remaining = text;
    let mut pieces = 0i64;
    loop {
        if limit >= 0 && pieces + 1 >= limit {
            result.push(original_remaining.to_string());
            break;
        }
        let Some(index) = remaining.find(&lower_delim) else {
            result.push(original_remaining.to_string());
            break;
        };
        // Approximate byte index in original using char ratio prefix.
        let prefix_chars = lower_text[..index].chars().count();
        let original_byte = original_remaining
            .char_indices()
            .nth(prefix_chars)
            .map_or(original_remaining.len(), |(i, _)| i);
        result.push(original_remaining[..original_byte].to_string());
        let delim_chars = delimiter.chars().count();
        let after_byte = original_remaining[original_byte..]
            .char_indices()
            .nth(delim_chars)
            .map_or(original_remaining.len(), |(i, _)| original_byte + i);
        original_remaining = &original_remaining[after_byte..];
        remaining = &remaining[index + lower_delim.len()..];
        pieces += 1;
        if remaining.is_empty() {
            result.push(String::new());
            break;
        }
    }
    result
}

fn string_join(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let array_value = arg_required(args, 0)?;
    let delimiter = match arg_optional(args, 1) {
        Some(value) => to_text(value)?,
        None => " ".to_string(),
    };
    let Value::Array(array) = array_value else {
        return Err(vba(
            error_number::TYPE_MISMATCH,
            "Join requires a one-dimensional array",
        ));
    };
    let borrowed = array.borrow();
    let mut parts = Vec::with_capacity(borrowed.elements.len());
    for element in &borrowed.elements {
        parts.push(to_text(element)?);
    }
    Ok(Value::String(parts.join(&delimiter)))
}

fn string_filter(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let Value::Array(array) = arg_required(args, 0)? else {
        return Err(vba(error_number::TYPE_MISMATCH, "Filter requires an array"));
    };
    let _ = interp;
    let needle = to_text(arg_required(args, 1)?)?;
    let include = match arg_optional(args, 2) {
        Some(value) => value.to_bool()?,
        None => true,
    };
    let text_compare = compare_mode_from_value(args.get(3), default_compare)?;
    let borrowed = array.borrow();
    let mut filtered = Vec::new();
    for element in &borrowed.elements {
        let text = to_text(element)?;
        let contains = find_substring(&text, &needle, text_compare).is_some();
        if contains == include {
            filtered.push(Value::String(text));
        }
    }
    Ok(Value::Array(Rc::new(RefCell::new(
        VbaArray::from_elements(filtered, VbaType::String),
    ))))
}

fn string_strcomp(
    interp: &Interpreter,
    args: &[Value],
    default_compare: crate::module::OptionCompare,
) -> Result<Value, RuntimeError> {
    require_args(args, 2, 3)?;
    let _ = interp;
    let first = arg_required(args, 0)?;
    let second = arg_required(args, 1)?;
    if matches!(first, Value::Null) || matches!(second, Value::Null) {
        return Ok(Value::Null);
    }
    let a = to_text(first)?;
    let b = to_text(second)?;
    let text_compare = compare_mode_from_value(args.get(2), default_compare)?;
    let ordering = if text_compare {
        a.to_lowercase().cmp(&b.to_lowercase())
    } else {
        a.cmp(&b)
    };
    let result = match ordering {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    };
    Ok(Value::Long(result))
}

fn proper_case(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut start_word = true;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            if start_word {
                result.extend(ch.to_uppercase());
                start_word = false;
            } else {
                result.extend(ch.to_lowercase());
            }
        } else {
            result.push(ch);
            start_word = true;
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Format / Format* family
// ---------------------------------------------------------------------------

fn format_function(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 4)?;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let format = match arg_optional(args, 1) {
        Some(value) => to_text(value)?,
        None => String::new(),
    };
    if format.is_empty() {
        return Ok(Value::String(to_text(expression)?));
    }
    if is_date_format(&format) {
        let serial = value_to_date_serial(expression)?;
        return Ok(Value::String(format_datetime_pattern(serial, &format)?));
    }
    if let Value::String(text) = expression {
        // Non-numeric expression formatted with a numeric pattern.
        if text.trim().parse::<f64>().is_err() {
            if format.eq_ignore_ascii_case("yes/no") {
                return Ok(Value::String(
                    if text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("yes") {
                        "Yes"
                    } else {
                        "No"
                    }
                    .to_string(),
                ));
            }
            return Ok(Value::String(text.clone()));
        }
    }
    let number = to_f64(expression)?;
    Ok(Value::String(format_numeric_pattern(number, &format)?))
}

fn is_date_format(format: &str) -> bool {
    let lower = format.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "general date"
            | "long date"
            | "medium date"
            | "short date"
            | "long time"
            | "medium time"
            | "short time"
    ) {
        return true;
    }
    let mut chars = lower.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            for inner in chars.by_ref() {
                if inner == '"' {
                    break;
                }
            }
            continue;
        }
        if matches!(ch, 'y' | 'd' | 'h' | 'n' | 's') {
            return true;
        }
        if ch == 'm' {
            // Treat 'm' as date/time unless it is clearly not a date pattern:
            // numeric patterns never contain 'm'.
            return true;
        }
    }
    false
}

fn value_to_date_serial(value: &Value) -> Result<f64, RuntimeError> {
    match value {
        Value::Date(serial) => Ok(*serial),
        Value::String(text) => datetime::parse_date_text(text)
            .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid date string")),
        Value::Null => Err(ValueError::invalid_null().into()),
        other => Ok(other.to_f64()?),
    }
}

fn format_datetime_pattern(serial: f64, pattern: &str) -> Result<String, RuntimeError> {
    let lower = pattern.to_ascii_lowercase();
    let named = match lower.as_str() {
        "general date" => {
            let parts =
                datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
            if parts.hour == 0 && parts.minute == 0 && parts.second == 0 {
                Some(format!("{}/{}/{}", parts.month, parts.day, parts.year))
            } else {
                Some(format!(
                    "{}/{}/{} {}:{:02}:{:02}",
                    parts.month, parts.day, parts.year, parts.hour, parts.minute, parts.second
                ))
            }
        }
        "long date" => Some(format_datetime_pattern(serial, "dddd, mmmm d, yyyy")?),
        "medium date" => Some(format_datetime_pattern(serial, "dd-mmm-yy")?),
        "short date" => Some(format_datetime_pattern(serial, "m/d/yyyy")?),
        "long time" => Some(format_datetime_pattern(serial, "h:mm:ss AM/PM")?),
        "medium time" => Some(format_datetime_pattern(serial, "hh:mm AM/PM")?),
        "short time" => Some(format_datetime_pattern(serial, "hh:mm")?),
        _ => None,
    };
    if let Some(result) = named {
        return Ok(result);
    }
    let parts = datetime::parts_from_serial(serial)
        .ok_or_else(|| vba(error_number::INVALID_CALL, "date out of range"))?;
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    let mut last_token_hour = false;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' {
            index += 1;
            while index < chars.len() && chars[index] != '"' {
                out.push(chars[index]);
                index += 1;
            }
            if index < chars.len() {
                index += 1;
            }
            last_token_hour = false;
            continue;
        }
        if ch == '\\' {
            index += 1;
            if index < chars.len() {
                out.push(chars[index]);
                index += 1;
            }
            last_token_hour = false;
            continue;
        }
        let lower_ch = ch.to_ascii_lowercase();
        // AM/PM tokens (compare by chars to stay UTF-8 safe on arbitrary
        // format strings).
        if chars[index..].len() >= 5
            && chars[index..index + 5]
                .iter()
                .collect::<String>()
                .eq_ignore_ascii_case("am/pm")
        {
            let is_pm = parts.hour >= 12;
            if ch.is_uppercase() {
                out.push_str(if is_pm { "PM" } else { "AM" });
            } else {
                out.push_str(if is_pm { "pm" } else { "am" });
            }
            index += 5;
            last_token_hour = false;
            continue;
        }
        if chars[index..]
            .get(..3)
            .is_some_and(|slice| slice.iter().collect::<String>().eq_ignore_ascii_case("a/p"))
        {
            let is_pm = parts.hour >= 12;
            out.push_str(if is_pm { "P" } else { "A" });
            index += 3;
            last_token_hour = false;
            continue;
        }
        let run_len = chars[index..]
            .iter()
            .take_while(|c| c.to_ascii_lowercase() == lower_ch && c.is_ascii_alphabetic())
            .count();
        match lower_ch {
            'y' => {
                if run_len >= 3 {
                    out.push_str(&format!("{:04}", parts.year));
                } else if run_len == 2 {
                    out.push_str(&format!("{:02}", parts.year % 100));
                } else {
                    out.push_str(&parts.year.to_string());
                }
                index += run_len;
                last_token_hour = false;
            }
            'd' => {
                match run_len {
                    1 => out.push_str(&parts.day.to_string()),
                    2 => out.push_str(&format!("{:02}", parts.day)),
                    3 => {
                        let wd = datetime::weekday_sunday_zero(serial) + 1;
                        out.push_str(datetime::weekday_name(wd, true).unwrap_or(""));
                    }
                    _ => {
                        let wd = datetime::weekday_sunday_zero(serial) + 1;
                        out.push_str(datetime::weekday_name(wd, false).unwrap_or(""));
                    }
                }
                index += run_len;
                last_token_hour = false;
            }
            'm' => {
                // Determine minute vs month based on context: text immediately
                // before is 'h'/'hh' (or ':' following hour) or next is 's'.
                let next_is_seconds = chars
                    .get(index + run_len)
                    .is_some_and(|c| c.eq_ignore_ascii_case(&'s'));
                let minute = last_token_hour || next_is_seconds;
                if minute {
                    match run_len {
                        1 => out.push_str(&parts.minute.to_string()),
                        _ => out.push_str(&format!("{:02}", parts.minute)),
                    }
                } else {
                    match run_len {
                        1 | 2 => out.push_str(&format!("{:0width$}", parts.month, width = run_len)),
                        3 => out.push_str(datetime::month_name(parts.month, true).unwrap_or("")),
                        _ => out.push_str(datetime::month_name(parts.month, false).unwrap_or("")),
                    }
                }
                index += run_len;
                last_token_hour = false;
            }
            'h' => {
                let hour12 = if parts.hour % 12 == 0 {
                    12
                } else {
                    parts.hour % 12
                };
                let hour = if pattern.to_ascii_lowercase().contains("am/pm")
                    || pattern.to_ascii_lowercase().contains("a/p")
                {
                    hour12
                } else {
                    parts.hour
                };
                match run_len {
                    1 => out.push_str(&hour.to_string()),
                    _ => out.push_str(&format!("{hour:02}")),
                }
                index += run_len;
                last_token_hour = true;
            }
            'n' => {
                match run_len {
                    1 => out.push_str(&parts.minute.to_string()),
                    _ => out.push_str(&format!("{:02}", parts.minute)),
                }
                index += run_len;
                last_token_hour = false;
            }
            's' => {
                match run_len {
                    1 => out.push_str(&parts.second.to_string()),
                    _ => out.push_str(&format!("{:02}", parts.second)),
                }
                index += run_len;
                last_token_hour = false;
            }
            _ => {
                out.push(ch);
                index += 1;
                if ch != ':' && ch != ' ' {
                    last_token_hour = false;
                }
            }
        }
    }
    Ok(out)
}

fn format_numeric_pattern(number: f64, pattern: &str) -> Result<String, RuntimeError> {
    if !number.is_finite() {
        return Err(vba(error_number::OVERFLOW, "Format value is not finite"));
    }
    let lower = pattern.to_ascii_lowercase();
    let named = match lower.as_str() {
        "general number" | "general" => Some(format_f64_plain(number)),
        "fixed" => Some(format!("{number:.2}")),
        "standard" => Some(format_grouped_fixed(number, 2)),
        "percent" => Some(format!("{}%", format_grouped_fixed(number * 100.0, 2))),
        "currency" => {
            let body = format_grouped_fixed(number.abs(), 2);
            Some(if number < 0.0 {
                format!("(${body})")
            } else {
                format!("${body}")
            })
        }
        "yes/no" => Some(if number != 0.0 {
            "Yes".to_string()
        } else {
            "No".to_string()
        }),
        "true/false" => Some(if number != 0.0 {
            "True".to_string()
        } else {
            "False".to_string()
        }),
        "on/off" => Some(if number != 0.0 {
            "On".to_string()
        } else {
            "Off".to_string()
        }),
        _ => None,
    };
    if let Some(result) = named {
        return Ok(result);
    }
    if pattern.contains('?')
        || pattern.contains('@')
        || pattern.contains('E')
        || pattern.contains('e') && !pattern.contains('0') && !pattern.contains('#')
    {
        return Err(unsupported(
            "vba.runtime.unsupported_format",
            "Format",
            format!("format pattern '{pattern}' is not supported in this slice"),
        ));
    }
    let sections: Vec<&str> = split_format_sections(pattern);
    if sections.len() > 4 {
        return Err(unsupported(
            "vba.runtime.unsupported_format",
            "Format",
            "Format patterns with more than four sections are not supported",
        ));
    }
    let (section, negative_with_section, zero_override) = if sections.len() >= 2 {
        if number < 0.0 {
            (sections[1], true, false)
        } else if number == 0.0 && sections.len() >= 3 {
            (sections[2], false, true)
        } else {
            (sections[0], false, false)
        }
    } else {
        (sections[0], false, false)
    };
    let mut work = number.abs();
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut percent_count = 0usize;
    let mut digit_pattern = String::new();
    let mut seen_digit = false;
    let mut started_suffix = false;
    let mut in_quotes = false;
    for ch in section.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            if started_suffix {
                suffix.push(ch);
            } else {
                prefix.push(ch);
            }
            continue;
        }
        if !in_quotes && matches!(ch, '0' | '#' | '.' | ',' | '%') {
            if ch == '%' {
                percent_count += 1;
                if seen_digit {
                    suffix.push(ch);
                } else {
                    prefix.push(ch);
                }
                continue;
            }
            if !started_suffix {
                seen_digit = true;
                digit_pattern.push(ch);
            }
            continue;
        }
        if seen_digit {
            started_suffix = true;
            suffix.push(ch);
        } else {
            prefix.push(ch);
        }
    }
    if !seen_digit {
        return Err(unsupported(
            "vba.runtime.unsupported_format",
            "Format",
            format!("no numeric placeholders in format pattern '{pattern}'"),
        ));
    }
    for _ in 0..percent_count {
        work *= 100.0;
    }
    let has_decimal = digit_pattern.contains('.');
    let (int_pattern, frac_pattern) = match digit_pattern.split_once('.') {
        Some((int_part, frac_part)) => (int_part, frac_part),
        None => (digit_pattern.as_str(), ""),
    };
    let min_int_digits = int_pattern.chars().filter(|c| *c == '0').count();
    let max_frac_digits = frac_pattern
        .chars()
        .filter(|c| matches!(c, '0' | '#'))
        .count();
    let min_frac_digits = frac_pattern.chars().filter(|c| *c == '0').count();
    let grouping = int_pattern.contains(',');
    let fraction_digits = max_frac_digits.min(15);
    let factor = 10f64.powi(i32::try_from(fraction_digits).unwrap_or(0));
    let rounded = if fraction_digits == 0 {
        work.round_ties_even()
    } else {
        (work * factor).round_ties_even() / factor
    };
    let mut body = format!("{rounded:.prec$}", prec = fraction_digits);
    if has_decimal {
        if let Some((mut int_part, frac_part)) = body
            .split_once('.')
            .map(|(a, b)| (a.to_string(), b.to_string()))
        {
            while int_part.len() < min_int_digits {
                int_part.insert(0, '0');
            }
            let mut frac_trimmed = frac_part;
            while frac_trimmed.len() > min_frac_digits && frac_trimmed.ends_with('0') {
                frac_trimmed.pop();
            }
            if min_int_digits == 0 && int_part == "0" && !int_pattern.contains('0') {
                int_part.clear();
            }
            body = if frac_trimmed.is_empty() {
                int_part
            } else if int_part.is_empty() {
                format!(".{frac_trimmed}")
            } else {
                format!("{int_part}.{frac_trimmed}")
            };
        }
    } else {
        if let Some((int_part, _)) = body.split_once('.') {
            body = int_part.to_string();
        }
        while body.len() < min_int_digits {
            body.insert(0, '0');
        }
    }
    if grouping {
        let (int_part, frac_part) = match body.split_once('.') {
            Some((a, b)) => (a.to_string(), Some(b.to_string())),
            None => (body.clone(), None),
        };
        let grouped = group_digits(&int_part);
        body = match frac_part {
            Some(frac) => format!("{grouped}.{frac}"),
            None => grouped,
        };
    }
    if rounded == 0.0 && min_int_digits == 0 && !int_pattern.contains('0') && !has_decimal {
        body.clear();
    }
    let sign = if negative_with_section {
        String::new()
    } else if number < 0.0 && rounded != 0.0 {
        "-".to_string()
    } else {
        String::new()
    };
    let mut core = format!("{sign}{body}");
    if zero_override && number == 0.0 {
        core = body.to_string();
    }
    let prefix_clean = prefix.replace('"', "");
    let suffix_clean = suffix.replace('"', "");
    Ok(format!("{prefix_clean}{core}{suffix_clean}"))
}

fn split_format_sections(pattern: &str) -> Vec<&str> {
    let mut sections = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    for (index, ch) in pattern.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ';' && !in_quotes {
            sections.push(&pattern[start..index]);
            start = index + 1;
        }
    }
    sections.push(&pattern[start..]);
    sections
}

fn group_digits(digits: &str) -> String {
    let negative = digits.starts_with('-');
    let digits = digits.strip_prefix('-').unwrap_or(digits);
    let mut out = String::new();
    let len = digits.len();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (len - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if negative { format!("-{out}") } else { out }
}

fn format_grouped_fixed(number: f64, digits: usize) -> String {
    let negative = number < 0.0;
    let fixed = format!("{:.prec$}", number.abs(), prec = digits);
    let (int_part, frac_part) = match fixed.split_once('.') {
        Some((a, b)) => (group_digits(a), Some(b.to_string())),
        None => (group_digits(&fixed), None),
    };
    let body = match frac_part {
        Some(frac) => format!("{int_part}.{frac}"),
        None => int_part,
    };
    if negative { format!("-{body}") } else { body }
}

fn format_f64_plain(value: f64) -> String {
    if value == 0.0 {
        "0".to_string()
    } else {
        format!("{value}")
    }
}

fn format_number_variant(kind: &str, args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 5)?;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let number = to_f64(expression)?;
    let digits = match arg_optional(args, 1) {
        Some(value) => {
            let number = to_i64(value, -1, 15)? as i32;
            if number < 0 { 2 } else { number as usize }
        }
        None => 2,
    };
    let include_leading = match arg_optional(args, 2) {
        Some(value) => tri_state(value)?,
        None => true,
    };
    let use_parens = match arg_optional(args, 3) {
        Some(value) => tri_state(value)?,
        None => false,
    };
    let group_digits_flag = match arg_optional(args, 4) {
        Some(value) => tri_state(value)?,
        None => true,
    };
    let scaled = if kind == "formatpercent" {
        number * 100.0
    } else {
        number
    };
    let mut fixed = format!("{:.prec$}", scaled.abs(), prec = digits);
    let mut int_part = fixed
        .split_once('.')
        .map_or(fixed.clone(), |(a, _)| a.to_string());
    if group_digits_flag {
        int_part = group_digits(&int_part);
    }
    let frac_part = fixed
        .split_once('.')
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    if !include_leading && scaled.abs() < 1.0 && scaled != 0.0 {
        int_part.clear();
        if scaled.abs() < 1.0 && frac_part.starts_with('0') {
            fixed = format!(".{}", &frac_part[1..]);
        } else {
            fixed = format!("{int_part}.{frac_part}");
        }
    } else if frac_part.is_empty() {
        fixed = int_part;
    } else {
        fixed = format!("{int_part}.{frac_part}");
    }
    let negative = scaled < 0.0 && scaled != 0.0;
    let body = match kind {
        "formatpercent" => format!("{fixed}%"),
        "formatcurrency" => {
            if negative && use_parens {
                return Ok(Value::String(format!("(${fixed})")));
            }
            format!("${fixed}")
        }
        _ => fixed,
    };
    let result = if negative && !use_parens {
        format!("-{body}")
    } else if negative && kind != "formatcurrency" {
        format!("({body})")
    } else {
        body
    };
    Ok(Value::String(result))
}

fn tri_state(value: &Value) -> Result<bool, RuntimeError> {
    let number = to_i64(value, -2, 1)?;
    Ok(match number {
        -2 => true,
        0 => false,
        _ => true,
    })
}

fn format_datetime_variant(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let expression = arg_required(args, 0)?;
    if matches!(expression, Value::Null) {
        return Ok(Value::Null);
    }
    let serial = value_to_date_serial(expression)?;
    let format = match arg_optional(args, 1) {
        Some(value) => to_i64(value, 0, 4)?,
        None => 0,
    };
    let pattern = match format {
        0 => "General Date",
        1 => "Long Date",
        2 => "Short Date",
        3 => "Long Time",
        4 => "Short Time",
        _ => {
            return Err(vba(
                error_number::INVALID_CALL,
                "FormatDateTime format must be 0..4",
            ));
        }
    };
    Ok(Value::String(format_datetime_pattern(serial, pattern)?))
}

// ---------------------------------------------------------------------------
// Math
// ---------------------------------------------------------------------------

fn math_abs(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    Ok(match value {
        Value::Empty | Value::Missing => Value::Integer(0),
        Value::Byte(v) => Value::Byte(*v),
        Value::Integer(v) => Value::Integer(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "Integer Abs overflow"))?,
        ),
        Value::Long(v) => Value::Long(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "Long Abs overflow"))?,
        ),
        Value::LongLong(v) | Value::LongPtr(v) => Value::LongLong(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "LongLong Abs overflow"))?,
        ),
        Value::Single(v) => Value::Single(v.abs()),
        Value::Double(v) => Value::Double(v.abs()),
        Value::Currency(v) => Value::Currency(
            v.checked_abs()
                .ok_or_else(|| vba(error_number::OVERFLOW, "Currency Abs overflow"))?,
        ),
        Value::Decimal(v) => Value::Decimal(Decimal::new(v.coefficient.abs(), v.scale)),
        other => Value::Double(to_f64(other)?.abs()),
    })
}

fn math_int_fix(args: &[Value], floor: bool) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let apply = |v: f64| if floor { v.floor() } else { v.trunc() };
    Ok(match value {
        Value::Empty | Value::Missing => Value::Long(0),
        Value::Byte(_)
        | Value::Integer(_)
        | Value::Long(_)
        | Value::LongLong(_)
        | Value::LongPtr(_) => value.clone(),
        Value::Single(v) => Value::Single(apply(f64::from(*v)) as f32),
        Value::Double(v) => Value::Double(apply(*v)),
        Value::Currency(v) => Value::Currency(*v),
        Value::Decimal(_) => Value::Double(apply(to_f64(value)?)),
        other => Value::Double(apply(to_f64(other)?)),
    })
}

fn math_round(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let number = to_f64(value)?;
    let digits = match arg_optional(args, 1) {
        Some(value) => to_i64(value, -15, 15)? as i32,
        None => 0,
    };
    let factor = 10f64.powi(digits);
    let result = if digits >= 0 {
        (number * factor).round_ties_even() / factor
    } else {
        (number / factor.abs()).round_ties_even() * factor.abs()
    };
    if !result.is_finite() {
        return Err(vba(error_number::OVERFLOW, "Round overflow"));
    }
    Ok(Value::Double(result))
}

fn math_unary(
    args: &[Value],
    name: &str,
    function: impl FnOnce(f64) -> Result<f64, RuntimeError>,
) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    if matches!(value, Value::Null) {
        return Ok(Value::Null);
    }
    let number = to_f64(value)?;
    let result = function(number)?;
    if !result.is_finite() {
        return Err(vba(
            error_number::INVALID_CALL,
            format!("{name} result is not finite"),
        ));
    }
    Ok(Value::Double(result))
}

// ---------------------------------------------------------------------------
// Financial
// ---------------------------------------------------------------------------

fn fin_number(value: &Value) -> Result<f64, RuntimeError> {
    if matches!(value, Value::Null) {
        return Err(ValueError::invalid_null().into());
    }
    to_f64(value)
}

fn payment_type(value: Option<&Value>) -> Result<f64, RuntimeError> {
    match value {
        None => Ok(0.0),
        Some(v) => {
            let number = fin_number(v)?;
            if number == 0.0 {
                Ok(0.0)
            } else if number == 1.0 {
                Ok(1.0)
            } else {
                Err(vba(5, "payment type must be 0 or 1"))
            }
        }
    }
}

fn compute_pmt(rate: f64, nper: f64, pv: f64, fv: f64, pay_type: f64) -> Result<f64, RuntimeError> {
    if nper <= 0.0 {
        return Err(vba(5, "NPer must be positive"));
    }
    let result = if rate == 0.0 {
        -(pv + fv) / nper
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() {
            return Err(vba(error_number::OVERFLOW, "financial growth overflow"));
        }
        -(pv * growth + fv) * rate / ((1.0 + rate * pay_type) * (growth - 1.0))
    };
    if !result.is_finite() {
        return Err(vba(
            5,
            "financial calculation did not produce a finite value",
        ));
    }
    Ok(result)
}

fn financial_fv(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let nper = fin_number(arg_required(args, 1)?)?;
    let pmt = fin_number(arg_required(args, 2)?)?;
    let pv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    let result = if rate == 0.0 {
        -(pv + pmt * nper)
    } else {
        let growth = (1.0 + rate).powf(nper);
        -(pv * growth + pmt * (1.0 + rate * pay_type) * (growth - 1.0) / rate)
    };
    if !result.is_finite() {
        return Err(vba(5, "FV did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

fn financial_pv(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let nper = fin_number(arg_required(args, 1)?)?;
    let pmt = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    let result = if rate == 0.0 {
        -(fv + pmt * nper)
    } else {
        let growth = (1.0 + rate).powf(nper);
        if !growth.is_finite() || growth == 0.0 {
            return Err(vba(5, "PV growth domain error"));
        }
        -(fv + pmt * (1.0 + rate * pay_type) * (growth - 1.0) / rate) / growth
    };
    if !result.is_finite() {
        return Err(vba(5, "PV did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

fn financial_pmt_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let nper = fin_number(arg_required(args, 1)?)?;
    let pv = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    Ok(Value::Double(compute_pmt(rate, nper, pv, fv, pay_type)?))
}

fn financial_nper(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let pmt = fin_number(arg_required(args, 1)?)?;
    let pv = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    if rate == 0.0 {
        if pmt == 0.0 {
            return Err(vba(5, "NPer undefined when rate and pmt are zero"));
        }
        return Ok(Value::Double(-(pv + fv) / pmt));
    }
    let z = pmt * (1.0 + rate * pay_type) / rate;
    let numerator = z - fv;
    let denominator = pv + z;
    if numerator / denominator <= 0.0 {
        return Err(vba(5, "NPer logarithmic domain error"));
    }
    let result = ((numerator / denominator).ln()) / (1.0 + rate).ln();
    if !result.is_finite() {
        return Err(vba(5, "NPer did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

fn financial_ipmt_ppmt(args: &[Value], interest: bool) -> Result<Value, RuntimeError> {
    require_args(args, 4, 6)?;
    let rate = fin_number(arg_required(args, 0)?)?;
    let per = fin_number(arg_required(args, 1)?)?;
    let nper = fin_number(arg_required(args, 2)?)?;
    let pv = fin_number(arg_required(args, 3)?)?;
    let fv = match arg_optional(args, 4) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 5))?;
    if per < 1.0 || per > nper {
        return Err(vba(5, "period must be between 1 and NPer"));
    }
    let pmt = compute_pmt(rate, nper, pv, fv, pay_type)?;
    let target = per.trunc() as i64;
    let periods = nper.ceil() as i64;
    let mut balance = pv;
    for period in 1..=periods.max(target) {
        let period_interest = if pay_type == 1.0 && period == 1 {
            0.0
        } else {
            -balance * rate
        };
        let principal = pmt - period_interest;
        if period == target {
            if interest {
                return Ok(Value::Double(period_interest));
            }
            return Ok(Value::Double(principal));
        }
        balance += principal;
    }
    Err(vba(5, "invalid IPmt/PPmt period"))
}

fn flatten_numeric(args: &[Value]) -> Result<Vec<f64>, RuntimeError> {
    let mut values = Vec::new();
    for arg in args {
        match arg {
            Value::Array(array) => {
                for element in &array.borrow().elements {
                    values.push(fin_number(element)?);
                }
            }
            Value::Missing | Value::Empty => {}
            other => values.push(fin_number(other)?),
        }
    }
    Ok(values)
}

fn npv_at(rate: f64, flows: &[f64]) -> f64 {
    let mut sum = 0.0;
    let factor = 1.0 + rate;
    for (index, flow) in flows.iter().enumerate() {
        let period = index as i32 + 1;
        let power = factor.powi(period);
        if power == 0.0 {
            return f64::NAN;
        }
        sum += flow / power;
    }
    sum
}

fn financial_npv(args: &[Value]) -> Result<Value, RuntimeError> {
    if args.len() < 2 {
        return Err(vba(
            error_number::ARGUMENT_NOT_OPTIONAL,
            "NPV requires rate and at least one value",
        ));
    }
    let rate = fin_number(arg_required(args, 0)?)?;
    if rate == -1.0 {
        return Err(vba(error_number::DIVISION_BY_ZERO, "NPV rate cannot be -1"));
    }
    let flows = flatten_numeric(&args[1..])?;
    let result = npv_at(rate, &flows);
    if !result.is_finite() {
        return Err(vba(5, "NPV did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

fn irr_value(rate: f64, flows: &[f64]) -> f64 {
    let mut sum = 0.0;
    let mut factor = 1.0;
    for flow in flows {
        sum += flow / factor;
        factor *= 1.0 + rate;
        if !factor.is_finite() || factor == 0.0 {
            return f64::NAN;
        }
    }
    sum
}

fn solve_irr(flows: &[f64], guess: f64) -> Option<f64> {
    if flows.len() < 2 {
        return None;
    }
    let has_pos = flows.iter().any(|v| *v > 0.0);
    let has_neg = flows.iter().any(|v| *v < 0.0);
    if !has_pos || !has_neg {
        return None;
    }
    let mut rate = guess.clamp(-0.99, 10.0);
    for _ in 0..100 {
        let value = irr_value(rate, flows);
        if !value.is_finite() {
            break;
        }
        if value.abs() < 1e-10 {
            return Some(rate);
        }
        // Numerical derivative.
        let delta = 1e-6;
        let upper = irr_value(rate + delta, flows);
        let lower = irr_value(rate - delta, flows);
        let derivative = (upper - lower) / (2.0 * delta);
        if !derivative.is_finite() || derivative == 0.0 {
            break;
        }
        let next = rate - value / derivative;
        if !next.is_finite() || next <= -1.0 {
            break;
        }
        if (next - rate).abs() < 1e-12 {
            return Some(next);
        }
        rate = next;
    }
    // Bisection fallback on [-0.9999, 100] deterministic sign scan.
    let mut previous_rate = -0.9999;
    let mut previous_value = irr_value(previous_rate, flows);
    for step in 1..=400 {
        let candidate = -0.9999 + (100.9999) * f64::from(step) / 400.0;
        let value = irr_value(candidate, flows);
        if value.is_finite() && previous_value.is_finite() && previous_value * value <= 0.0 {
            let mut low = previous_rate;
            let mut high = candidate;
            for _ in 0..100 {
                let mid = (low + high) / 2.0;
                let mid_value = irr_value(mid, flows);
                if mid_value.abs() < 1e-10 {
                    return Some(mid);
                }
                if previous_value * mid_value <= 0.0 {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            return Some((low + high) / 2.0);
        }
        previous_rate = candidate;
        previous_value = value;
    }
    None
}

fn financial_irr(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let flows = match arg_required(args, 0)? {
        Value::Array(array) => {
            let borrowed = array.borrow();
            let mut flows = Vec::with_capacity(borrowed.elements.len());
            for element in &borrowed.elements {
                flows.push(fin_number(element)?);
            }
            flows
        }
        other => vec![fin_number(other)?],
    };
    let guess = match arg_optional(args, 1) {
        Some(value) => fin_number(value)?,
        None => 0.1,
    };
    let rate = solve_irr(&flows, guess)
        .ok_or_else(|| vba(5, "IRR did not converge or cash flows are invalid"))?;
    Ok(Value::Double(rate))
}

fn financial_mirr(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let flows = match arg_required(args, 0)? {
        Value::Array(array) => {
            let borrowed = array.borrow();
            let mut flows = Vec::with_capacity(borrowed.elements.len());
            for element in &borrowed.elements {
                flows.push(fin_number(element)?);
            }
            flows
        }
        _ => return Err(vba(error_number::TYPE_MISMATCH, "MIRR requires an array")),
    };
    let finance_rate = fin_number(arg_required(args, 1)?)?;
    let reinvest_rate = fin_number(arg_required(args, 2)?)?;
    if flows.len() < 2 {
        return Err(vba(5, "MIRR requires at least two cash flows"));
    }
    let n = flows.len() as i32;
    let mut future_positive = 0.0;
    let mut present_negative = 0.0;
    for (index, flow) in flows.iter().enumerate() {
        let exponent = n - 1 - index as i32;
        if *flow > 0.0 {
            future_positive += flow * (1.0 + reinvest_rate).powi(exponent);
        } else if *flow < 0.0 {
            present_negative += flow / (1.0 + finance_rate).powi(index as i32);
        }
    }
    if future_positive == 0.0 || present_negative == 0.0 {
        return Err(vba(
            5,
            "MIRR requires both positive and negative cash flows",
        ));
    }
    let ratio = future_positive / (-present_negative);
    if ratio <= 0.0 {
        return Err(vba(5, "MIRR domain error"));
    }
    let result = ratio.powf(1.0 / f64::from(n - 1)) - 1.0;
    if !result.is_finite() {
        return Err(vba(5, "MIRR did not produce a finite value"));
    }
    Ok(Value::Double(result))
}

fn financial_rate(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 6)?;
    let nper = fin_number(arg_required(args, 0)?)?;
    let pmt = fin_number(arg_required(args, 1)?)?;
    let pv = fin_number(arg_required(args, 2)?)?;
    let fv = match arg_optional(args, 3) {
        Some(v) => fin_number(v)?,
        None => 0.0,
    };
    let pay_type = payment_type(arg_optional(args, 4))?;
    let guess = match arg_optional(args, 5) {
        Some(v) => fin_number(v)?,
        None => 0.1,
    };
    if nper <= 0.0 {
        return Err(vba(5, "Rate requires positive NPer"));
    }
    let function = |rate: f64| -> f64 {
        if rate.abs() < 1e-12 {
            return pv + pmt * nper + fv;
        }
        let growth = (1.0 + rate).powf(nper);
        pv * growth + pmt * (1.0 + rate * pay_type) * (growth - 1.0) / rate + fv
    };
    let mut rate = guess.clamp(-0.99, 10.0);
    for _ in 0..100 {
        let value = function(rate);
        if !value.is_finite() {
            break;
        }
        if value.abs() < 1e-9 {
            return Ok(Value::Double(rate));
        }
        let delta = 1e-6;
        let derivative = (function(rate + delta) - function(rate - delta)) / (2.0 * delta);
        if !derivative.is_finite() || derivative == 0.0 {
            break;
        }
        let next = rate - value / derivative;
        if !next.is_finite() || next <= -1.0 {
            break;
        }
        if (next - rate).abs() < 1e-12 {
            return Ok(Value::Double(next));
        }
        rate = next;
    }
    let mut previous_rate = -0.99;
    let mut previous_value = function(previous_rate);
    for step in 1..=400 {
        let candidate = -0.99 + 10.99 * f64::from(step) / 400.0;
        let value = function(candidate);
        if value.is_finite() && previous_value.is_finite() && previous_value * value <= 0.0 {
            let mut low = previous_rate;
            let mut high = candidate;
            for _ in 0..100 {
                let mid = (low + high) / 2.0;
                let mid_value = function(mid);
                if mid_value.abs() < 1e-9 {
                    return Ok(Value::Double(mid));
                }
                if previous_value * mid_value <= 0.0 {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            return Ok(Value::Double((low + high) / 2.0));
        }
        previous_rate = candidate;
        previous_value = value;
    }
    Err(vba(5, "Rate did not converge"))
}

fn financial_sln(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let cost = fin_number(arg_required(args, 0)?)?;
    let salvage = fin_number(arg_required(args, 1)?)?;
    let life = fin_number(arg_required(args, 2)?)?;
    if life == 0.0 {
        return Err(vba(
            error_number::DIVISION_BY_ZERO,
            "SLN life cannot be zero",
        ));
    }
    Ok(Value::Double((cost - salvage) / life))
}

fn financial_syd(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 4, 4)?;
    let cost = fin_number(arg_required(args, 0)?)?;
    let salvage = fin_number(arg_required(args, 1)?)?;
    let life = fin_number(arg_required(args, 2)?)?;
    let period = fin_number(arg_required(args, 3)?)?;
    if life <= 0.0 {
        return Err(vba(5, "SYD life must be positive"));
    }
    if period < 1.0 || period > life {
        return Err(vba(5, "SYD period must be within life"));
    }
    Ok(Value::Double(
        (cost - salvage) * (life - period + 1.0) * 2.0 / (life * (life + 1.0)),
    ))
}

fn financial_ddb(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 4, 5)?;
    let cost = fin_number(arg_required(args, 0)?)?;
    let salvage = fin_number(arg_required(args, 1)?)?;
    let life = fin_number(arg_required(args, 2)?)?;
    let period = fin_number(arg_required(args, 3)?)?;
    let factor = match arg_optional(args, 4) {
        Some(value) => fin_number(value)?,
        None => 2.0,
    };
    if life <= 0.0 || factor <= 0.0 || cost < 0.0 || salvage < 0.0 || salvage > cost {
        return Err(vba(5, "DDB arguments out of range"));
    }
    if period < 1.0 || period > life || period.fract() != 0.0 {
        return Err(vba(5, "DDB period must be an integer within 1..=life"));
    }
    let total_periods = period as i64;
    let mut book_value = cost;
    let mut depreciation = 0.0;
    for _ in 0..total_periods {
        let candidate = book_value * factor / life;
        let max_depreciation = (book_value - salvage).max(0.0);
        depreciation = candidate.min(max_depreciation);
        book_value -= depreciation;
    }
    if !depreciation.is_finite() {
        return Err(vba(5, "DDB did not produce a finite value"));
    }
    Ok(Value::Double(depreciation))
}

// ---------------------------------------------------------------------------
// Date/time
// ---------------------------------------------------------------------------

fn host_now_serial(interp: &mut Interpreter) -> Result<f64, RuntimeError> {
    interp.bridge_now()?.ok_or_else(|| {
        unsupported(
            "vba.capability.clock_unavailable",
            "Date/Time",
            "host clock service is not available",
        )
    })
}

fn arg_date(value: &Value) -> Result<f64, RuntimeError> {
    match value {
        Value::Date(serial) => Ok(*serial),
        Value::String(text) => datetime::parse_date_text(text)
            .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid date string")),
        Value::Null => Err(ValueError::invalid_null().into()),
        Value::Empty | Value::Missing => Ok(0.0),
        other => Ok(other.to_f64()?),
    }
}

fn interval_arg(value: &Value) -> Result<String, RuntimeError> {
    let text = to_text(value)?;
    Ok(text.trim().to_ascii_lowercase())
}

fn date_add(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let interval = interval_arg(arg_required(args, 0)?)?;
    let number = to_i64(
        arg_required(args, 1)?,
        i128::from(i64::MIN) / 16,
        i128::from(i64::MAX) / 16,
    )?;
    let serial = arg_date(arg_required(args, 2)?)?;
    let result = match interval.as_str() {
        "yyyy" => datetime::add_months(serial, number.saturating_mul(12)),
        "q" => datetime::add_months(serial, number.saturating_mul(3)),
        "m" => datetime::add_months(serial, number),
        "y" | "d" => Some(serial + number as f64),
        "w" | "ww" => Some(serial + (number.saturating_mul(7)) as f64),
        "h" => Some(serial + number as f64 / 24.0),
        "n" => Some(serial + number as f64 / 1440.0),
        "s" => Some(serial + number as f64 / 86_400.0),
        _ => return Err(vba(5, format!("invalid DateAdd interval '{interval}'"))),
    };
    let result = result.ok_or_else(|| vba(5, "DateAdd result out of range"))?;
    if datetime::parts_from_serial(result).is_none() {
        return Err(vba(5, "DateAdd result out of range"));
    }
    Ok(Value::Date(result))
}

fn weekday_offset(firstdayofweek: i64) -> Result<i64, RuntimeError> {
    if !(1..=7).contains(&firstdayofweek) {
        return Err(vba(5, "firstdayofweek must be 1..7"));
    }
    Ok((firstdayofweek - 1) % 7)
}

fn date_diff(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 5)?;
    let interval = interval_arg(arg_required(args, 0)?)?;
    let serial1 = arg_date(arg_required(args, 1)?)?;
    let serial2 = arg_date(arg_required(args, 2)?)?;
    let firstday = match arg_optional(args, 3) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let _ = weekday_offset(firstday)?;
    let _firstweek = match arg_optional(args, 4) {
        Some(value) => to_i64(value, 1, 3)?,
        None => 1,
    };
    let parts1 = datetime::parts_from_serial(serial1).ok_or_else(|| vba(5, "date out of range"))?;
    let parts2 = datetime::parts_from_serial(serial2).ok_or_else(|| vba(5, "date out of range"))?;
    let result: i64 = match interval.as_str() {
        "yyyy" => i64::from(parts2.year - parts1.year),
        "q" => {
            let q1 = i64::from(parts1.year) * 4 + i64::from((parts1.month - 1) / 3);
            let q2 = i64::from(parts2.year) * 4 + i64::from((parts2.month - 1) / 3);
            q2 - q1
        }
        "m" => {
            (i64::from(parts2.year) * 12 + i64::from(parts2.month))
                - (i64::from(parts1.year) * 12 + i64::from(parts1.month))
        }
        "y" | "d" => datetime::serial_day(serial2) - datetime::serial_day(serial1),
        "w" | "ww" => {
            let day1 = datetime::serial_day(serial1);
            let day2 = datetime::serial_day(serial2);
            let offset = (firstday - 1) % 7;
            let week1 = (day1 - offset).div_euclid(7);
            let week2 = (day2 - offset).div_euclid(7);
            week2 - week1
        }
        "h" => (serial2 * 24.0).floor() as i64 - (serial1 * 24.0).floor() as i64,
        "n" => (serial2 * 1440.0).floor() as i64 - (serial1 * 1440.0).floor() as i64,
        "s" => (serial2 * 86_400.0).floor() as i64 - (serial1 * 86_400.0).floor() as i64,
        _ => return Err(vba(5, format!("invalid DateDiff interval '{interval}'"))),
    };
    Ok(Value::Long(result as i32))
}

fn date_part(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 2, 4)?;
    let interval = interval_arg(arg_required(args, 0)?)?;
    let serial = arg_date(arg_required(args, 1)?)?;
    let firstday = match arg_optional(args, 2) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let firstweek = match arg_optional(args, 3) {
        Some(value) => to_i64(value, 1, 3)?,
        None => 1,
    };
    let parts = datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
    let result: i64 = match interval.as_str() {
        "yyyy" => i64::from(parts.year),
        "q" => i64::from((parts.month - 1) / 3 + 1),
        "m" => i64::from(parts.month),
        "y" => i64::from(datetime::day_of_year(serial).ok_or_else(|| vba(5, "date out of range"))?),
        "d" => i64::from(parts.day),
        "w" => {
            let sunday_zero = datetime::weekday_sunday_zero(serial);
            let offset = (firstday - 1) % 7;
            i64::from((sunday_zero + 7 - offset as u32) % 7 + 1)
        }
        "ww" => {
            let day_of_year =
                datetime::day_of_year(serial).ok_or_else(|| vba(5, "date out of range"))?;
            let jan1 = datetime::serial_from_ymd(parts.year, 1, 1)
                .ok_or_else(|| vba(5, "date out of range"))?;
            let jan1_wd = datetime::weekday_sunday_zero(jan1);
            let start_offset = (i64::from(jan1_wd) + 7 - ((firstday - 1) % 7)) % 7;
            let week = (start_offset + i64::from(day_of_year) - 1) / 7 + 1;
            let week = if firstweek >= 2 && start_offset > 3 {
                week - 1
            } else {
                week
            };
            week.max(1)
        }
        "h" => i64::from(parts.hour),
        "n" => i64::from(parts.minute),
        "s" => i64::from(parts.second),
        _ => return Err(vba(5, format!("invalid DatePart interval '{interval}'"))),
    };
    Ok(Value::Long(result as i32))
}

fn normalize_date_serial(year: i64, month: i64, day: i64) -> Result<f64, RuntimeError> {
    let year = if (0..=29).contains(&year) {
        2000 + year
    } else if (30..=99).contains(&year) {
        1900 + year
    } else {
        year
    };
    let month_index = year
        .checked_mul(12)
        .and_then(|v| v.checked_add(month - 1))
        .ok_or_else(|| vba(5, "DateSerial overflow"))?;
    let normalized_year = month_index.div_euclid(12);
    let normalized_month = month_index.rem_euclid(12) + 1;
    if !(100..=9999).contains(&normalized_year) {
        return Err(vba(5, "DateSerial year out of range"));
    }
    let days = datetime::days_from_civil(normalized_year as i32, normalized_month as u32, 1)
        .checked_add(day - 1)
        .ok_or_else(|| vba(5, "DateSerial overflow"))?;
    let serial = days as f64 + 25_569.0;
    if datetime::parts_from_serial(serial).is_none() {
        return Err(vba(5, "DateSerial out of range"));
    }
    Ok(serial)
}

fn date_serial_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let year = to_i64(arg_required(args, 0)?, -1_000_000, 1_000_000)?;
    let month = to_i64(arg_required(args, 1)?, -1_000_000, 1_000_000)?;
    let day = to_i64(arg_required(args, 2)?, -10_000_000, 10_000_000)?;
    Ok(Value::Date(normalize_date_serial(year, month, day)?))
}

fn date_value_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    let serial = match value {
        Value::Date(serial) => *serial,
        Value::String(text) => datetime::parse_date_text(text)
            .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid date string"))?,
        _ => {
            return Err(vba(
                error_number::TYPE_MISMATCH,
                "DateValue requires a string",
            ));
        }
    };
    Ok(Value::Date(serial.floor()))
}

fn time_serial_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 3, 3)?;
    let hour = to_i64(arg_required(args, 0)?, -1_000_000, 1_000_000)?;
    let minute = to_i64(arg_required(args, 1)?, -100_000_000, 100_000_000)?;
    let second = to_i64(
        arg_required(args, 2)?,
        i128::from(-6_000_000_000i64),
        i128::from(6_000_000_000i64),
    )?;
    let total = hour
        .checked_mul(3600)
        .and_then(|v| v.checked_add(minute.checked_mul(60)?))
        .and_then(|v| v.checked_add(second))
        .ok_or_else(|| vba(5, "TimeSerial overflow"))?;
    let seconds_in_day = total.rem_euclid(86_400);
    Ok(Value::Date(seconds_in_day as f64 / 86_400.0))
}

fn time_value_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let value = arg_required(args, 0)?;
    let serial = match value {
        Value::Date(serial) => *serial,
        Value::String(text) => {
            if let Some(fraction) = datetime::parse_time_fraction(text) {
                fraction
            } else {
                let parsed = datetime::parse_date_text(text)
                    .ok_or_else(|| vba(error_number::TYPE_MISMATCH, "invalid time string"))?;
                datetime::time_fraction(parsed)
            }
        }
        _ => {
            return Err(vba(
                error_number::TYPE_MISMATCH,
                "TimeValue requires a string",
            ));
        }
    };
    Ok(Value::Date(datetime::time_fraction(serial)))
}

fn month_name_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let month = to_i64(arg_required(args, 0)?, 1, 12)? as u32;
    let abbreviate = match arg_optional(args, 1) {
        Some(value) => value.to_bool()?,
        None => false,
    };
    let name =
        datetime::month_name(month, abbreviate).ok_or_else(|| vba(5, "month must be 1..12"))?;
    Ok(Value::String(name.to_string()))
}

fn weekday_name_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 3)?;
    let weekday = to_i64(arg_required(args, 0)?, 1, 7)?;
    let abbreviate = match arg_optional(args, 1) {
        Some(value) => value.to_bool()?,
        None => false,
    };
    let firstday = match arg_optional(args, 2) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let sunday_zero = ((weekday - 1) + (firstday - 1)).rem_euclid(7) as u32 + 1;
    let name = datetime::weekday_name(sunday_zero, abbreviate)
        .ok_or_else(|| vba(5, "weekday must be 1..7"))?;
    Ok(Value::String(name.to_string()))
}

fn weekday_fn(args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 2)?;
    let serial = arg_date(arg_required(args, 0)?)?;
    if datetime::parts_from_serial(serial).is_none() {
        return Err(vba(5, "date out of range"));
    }
    let firstday = match arg_optional(args, 1) {
        Some(value) => to_i64(value, 1, 7)?,
        None => 1,
    };
    let offset = (firstday - 1) % 7;
    let sunday_zero = datetime::weekday_sunday_zero(serial);
    let result = (sunday_zero + 7 - offset as u32) % 7 + 1;
    Ok(Value::Long(result as i32))
}

fn date_component_fn(kind: &str, args: &[Value]) -> Result<Value, RuntimeError> {
    require_args(args, 1, 1)?;
    let serial = arg_date(arg_required(args, 0)?)?;
    let parts = datetime::parts_from_serial(serial).ok_or_else(|| vba(5, "date out of range"))?;
    let value = match kind {
        "year" => i64::from(parts.year),
        "month" => i64::from(parts.month),
        "day" => i64::from(parts.day),
        "hour" => i64::from(parts.hour),
        "minute" => i64::from(parts.minute),
        _ => i64::from(parts.second),
    };
    Ok(Value::Long(value as i32))
}

// ---------------------------------------------------------------------------
// Misc
// ---------------------------------------------------------------------------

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
