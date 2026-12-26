//! Core JSON/JS conversion, scalar value codecs, diagnostic DTOs, and
//! deterministic environment/limit option helpers.
//!
//! Runtime-only manifest/input/capability/validation helpers live in
//! `util::runtime` behind `#[cfg(feature = "runtime")]` so core WASM builds
//! stay free of `teburu-runtime` and `teburu-wire::runtime` serde code.

#[cfg(feature = "runtime")]
mod runtime;

#[cfg(feature = "runtime")]
pub(crate) use runtime::*;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue};
use teburu::teburu_calc::Value as CalcValue;
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu::teburu_core::diagnostic::{Diagnostic, DiagnosticLocation};
use teburu::teburu_core::limits::Limits;
use teburu::teburu_core::value::{CellValue, ExcelError};
use teburu::teburu_wire::bundle::{DiagnosticDto, DiagnosticLocationDto};
use wasm_bindgen::JsValue;

use crate::error::WasmError;

/// Converts a JS value into a JSON-compatible value. Rejects non-finite
/// numbers and values nested deeper than 128 levels, including cycles.
pub(crate) fn js_to_json(value: JsValue) -> Result<JsonValue, WasmError> {
    crate::host_json::from_host(serde_wasm_bindgen::Deserializer::from(value))
        .map_err(|error| WasmError::invalid_argument(format!("invalid JavaScript value: {error}")))
}

/// Serializes a Rust value into JS using plain objects for maps (never `Map`).
pub(crate) fn to_js_serializable<T: Serialize + ?Sized>(value: &T) -> Result<JsValue, WasmError> {
    let serializer = serde_wasm_bindgen::Serializer::json_compatible();
    value
        .serialize(&serializer)
        .map_err(|error| WasmError::serialization(error.to_string()))
}

/// Converts a JSON-compatible value into a JS value.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a JSON conversion adapter in and_then chains"
)]
pub(crate) fn json_to_js(value: JsonValue) -> Result<JsValue, WasmError> {
    to_js_serializable(&value)
}

/// Zero-copy-friendly output value matching `OutputValueDto` wire shape
/// directly from `CellValue` or `teburu_calc::Value`, without pulling in
/// `teburu-runtime` or `serde_json::Value` intermediates.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WireOutputValue {
    Empty,
    Number {
        value: f64,
    },
    Bool {
        value: bool,
    },
    Text {
        value: String,
    },
    Error {
        value: &'static str,
    },
    Matrix {
        rows: usize,
        cols: usize,
        values: Vec<WireOutputValue>,
    },
}

impl WireOutputValue {
    pub(crate) fn from_cell(value: &CellValue) -> Self {
        match value {
            CellValue::Empty => Self::Empty,
            CellValue::Number(number) => Self::Number {
                value: normalize_zero(*number),
            },
            CellValue::Text(text) => Self::Text {
                value: text.clone(),
            },
            CellValue::Bool(flag) => Self::Bool { value: *flag },
            CellValue::Error(error) => Self::Error {
                value: error.as_str(),
            },
        }
    }

    pub(crate) fn from_calc(value: &CalcValue) -> Result<Self, WasmError> {
        match value {
            CalcValue::Empty | CalcValue::Missing => Ok(Self::Empty),
            CalcValue::Number(number) => {
                if number.is_finite() {
                    Ok(Self::Number {
                        value: normalize_zero(*number),
                    })
                } else {
                    Err(WasmError::invalid_argument("non-finite number"))
                }
            }
            CalcValue::Text(text) => Ok(Self::Text {
                value: text.clone(),
            }),
            CalcValue::Bool(flag) => Ok(Self::Bool { value: *flag }),
            CalcValue::Error(error) => Ok(Self::Error {
                value: error.as_str(),
            }),
            CalcValue::Array(array) => {
                let mut values = Vec::with_capacity(array.len());
                for element in array.values() {
                    values.push(Self::from_calc(element)?);
                }
                Ok(Self::Matrix {
                    rows: array.rows(),
                    cols: array.cols(),
                    values,
                })
            }
            CalcValue::Reference(_) => Err(WasmError::invalid_argument(
                "unsupported calculation value kind: reference",
            )),
            CalcValue::Lambda(_) => Err(WasmError::invalid_argument(
                "unsupported calculation value kind: lambda",
            )),
        }
    }
}

fn normalize_zero(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

/// Converts a JS scalar host input directly to a core [`CellValue`] for
/// `Workbook.setValue`, avoiding `teburu-runtime` and `InputValueDto` serde
/// machinery in `pkg-core`.
pub(crate) fn scalar_cell_value_from_js(
    value: JsValue,
    date_system: DateSystem,
) -> Result<CellValue, WasmError> {
    let json = js_to_json(value)?;
    scalar_cell_value_from_json(&json, date_system)
}

pub(crate) fn scalar_cell_value_from_json(
    value: &JsonValue,
    date_system: DateSystem,
) -> Result<CellValue, WasmError> {
    match value {
        JsonValue::Null => Ok(CellValue::Empty),
        JsonValue::Bool(flag) => Ok(CellValue::Bool(*flag)),
        JsonValue::Number(number) => {
            let Some(float) = number.as_f64() else {
                return Err(WasmError::invalid_argument(
                    "number is not representable as f64",
                ));
            };
            CellValue::number(normalize_zero(float))
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        JsonValue::String(text) => Ok(CellValue::Text(text.clone())),
        JsonValue::Array(_) => Err(WasmError::invalid_argument(
            "setValue requires a scalar cell value, not a matrix, form, or blob",
        )),
        JsonValue::Object(object) => scalar_object_to_cell_value(object, date_system),
    }
}

fn scalar_object_to_cell_value(
    object: &Map<String, JsonValue>,
    date_system: DateSystem,
) -> Result<CellValue, WasmError> {
    let Some(kind_value) = object.get("kind") else {
        if let Some(cell_value) = date_object_to_cell_value(object, date_system)? {
            return Ok(cell_value);
        }
        return Err(WasmError::invalid_argument(
            "object input value must be a typed envelope with a `kind` field (or {year,month,day})",
        ));
    };
    let kind = kind_value.as_str().ok_or_else(|| {
        WasmError::invalid_argument("invalid typed input value: `kind` must be a string")
    })?;
    match kind {
        "empty" => {
            ensure_only_keys(object, &["kind"])?;
            Ok(CellValue::Empty)
        }
        "number" => {
            ensure_only_keys(object, &["kind", "value"])?;
            let float = object
                .get("value")
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| {
                    WasmError::invalid_argument(
                        "invalid typed input value: `number` requires numeric `value`",
                    )
                })?;
            CellValue::number(normalize_zero(float))
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        "integer" => {
            ensure_only_keys(object, &["kind", "value"])?;
            let integer = object
                .get("value")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| {
                    WasmError::invalid_argument(
                        "invalid typed input value: `integer` requires integer `value`",
                    )
                })?;
            CellValue::number(normalize_zero(integer as f64))
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        "bool" => {
            ensure_only_keys(object, &["kind", "value"])?;
            let flag = object
                .get("value")
                .and_then(JsonValue::as_bool)
                .ok_or_else(|| {
                    WasmError::invalid_argument(
                        "invalid typed input value: `bool` requires boolean `value`",
                    )
                })?;
            Ok(CellValue::Bool(flag))
        }
        "text" => {
            ensure_only_keys(object, &["kind", "value"])?;
            let text = object
                .get("value")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument(
                        "invalid typed input value: `text` requires string `value`",
                    )
                })?;
            Ok(CellValue::Text(text.to_owned()))
        }
        "error" => {
            ensure_only_keys(object, &["kind", "value"])?;
            let code = object
                .get("value")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    WasmError::invalid_argument(
                        "invalid typed input value: `error` requires string `value`",
                    )
                })?;
            let parsed = ExcelError::parse(code).map_err(|error| {
                WasmError::invalid_argument(format!("invalid typed input value: {error}"))
            })?;
            Ok(CellValue::Error(parsed))
        }
        "date" => {
            ensure_only_keys(object, &["kind", "year", "month", "day"])?;
            let date = parse_civil_date(object)?;
            let serial = date_system
                .date_to_serial(date)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            CellValue::number(serial)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        "date_time" => {
            ensure_only_keys(
                object,
                &[
                    "kind",
                    "year",
                    "month",
                    "day",
                    "hour",
                    "minute",
                    "second",
                    "nanosecond",
                ],
            )?;
            let date = parse_civil_date(object)?;
            let time = parse_civil_time(object, false)?;
            let serial = date_system
                .date_to_serial(date)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?
                + time.to_fraction();
            if !serial.is_finite() {
                return Err(WasmError::invalid_argument("date-time serial overflow"));
            }
            CellValue::number(serial)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))
        }
        "matrix" | "form" | "blob" => Err(WasmError::invalid_argument(
            "setValue requires a scalar cell value, not a matrix, form, or blob",
        )),
        other => Err(WasmError::invalid_argument(format!(
            "invalid typed input value: unknown kind {other:?}"
        ))),
    }
}

fn date_object_to_cell_value(
    object: &Map<String, JsonValue>,
    date_system: DateSystem,
) -> Result<Option<CellValue>, WasmError> {
    let has_date =
        object.contains_key("year") && object.contains_key("month") && object.contains_key("day");
    if !has_date {
        return Ok(None);
    }
    if object.contains_key("hour") {
        ensure_only_keys(
            object,
            &[
                "year",
                "month",
                "day",
                "hour",
                "minute",
                "second",
                "nanosecond",
            ],
        )?;
        let date = parse_civil_date(object)?;
        let time = parse_civil_time(object, true)?;
        let serial = date_system
            .date_to_serial(date)
            .map_err(|error| WasmError::invalid_argument(error.to_string()))?
            + time.to_fraction();
        if !serial.is_finite() {
            return Err(WasmError::invalid_argument("date-time serial overflow"));
        }
        CellValue::number(serial)
            .map(Some)
            .map_err(|error| WasmError::invalid_argument(error.to_string()))
    } else {
        ensure_only_keys(object, &["year", "month", "day"])?;
        let date = parse_civil_date(object)?;
        let serial = date_system
            .date_to_serial(date)
            .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
        CellValue::number(serial)
            .map(Some)
            .map_err(|error| WasmError::invalid_argument(error.to_string()))
    }
}

fn ensure_only_keys(object: &Map<String, JsonValue>, allowed: &[&str]) -> Result<(), WasmError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(WasmError::invalid_argument(format!(
                "invalid typed input value: unknown field {key:?}"
            )));
        }
    }
    Ok(())
}

fn req_int_field(object: &Map<String, JsonValue>, field: &str) -> Result<i64, WasmError> {
    object
        .get(field)
        .and_then(JsonValue::as_i64)
        .ok_or_else(|| WasmError::invalid_argument(format!("invalid date value: missing {field}")))
}

fn parse_civil_date(object: &Map<String, JsonValue>) -> Result<CivilDate, WasmError> {
    let year = i32::try_from(req_int_field(object, "year")?)
        .map_err(|_| WasmError::invalid_argument("invalid date value: year out of range"))?;
    let month = u8::try_from(req_int_field(object, "month")?)
        .map_err(|_| WasmError::invalid_argument("invalid date value: month out of range"))?;
    let day = u8::try_from(req_int_field(object, "day")?)
        .map_err(|_| WasmError::invalid_argument("invalid date value: day out of range"))?;
    CivilDate::new(year, month, day)
        .map_err(|error| WasmError::invalid_argument(format!("invalid date value: {error}")))
}

fn parse_civil_time(
    object: &Map<String, JsonValue>,
    optional_nanosecond: bool,
) -> Result<CivilTime, WasmError> {
    let hour = u8::try_from(req_int_field(object, "hour")?)
        .map_err(|_| WasmError::invalid_argument("invalid date value: hour out of range"))?;
    let minute = u8::try_from(req_int_field(object, "minute")?)
        .map_err(|_| WasmError::invalid_argument("invalid date value: minute out of range"))?;
    let second = u8::try_from(req_int_field(object, "second")?)
        .map_err(|_| WasmError::invalid_argument("invalid date value: second out of range"))?;
    let nanosecond = match object.get("nanosecond") {
        Some(value) => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                WasmError::invalid_argument("invalid date value: nanosecond out of range")
            })?,
        None if optional_nanosecond => 0,
        None => {
            return Err(WasmError::invalid_argument(
                "invalid date value: missing nanosecond",
            ));
        }
    };
    CivilTime::new(hour, minute, second, nanosecond)
        .map_err(|error| WasmError::invalid_argument(format!("invalid date value: {error}")))
}

/// Converts core diagnostics directly into wire [`DiagnosticDto`] values
/// without going through `DiagnosticsDocumentDto` or `serde_json::Value`.
pub(crate) fn diagnostics_to_dtos(diagnostics: &[Diagnostic]) -> Vec<DiagnosticDto> {
    diagnostics.iter().map(diagnostic_to_dto).collect()
}

/// Serializes core diagnostics directly to a JS array of `DiagnosticDto`.
pub(crate) fn diagnostics_to_js(diagnostics: &[Diagnostic]) -> Result<JsValue, WasmError> {
    to_js_serializable(&diagnostics_to_dtos(diagnostics))
}

fn diagnostic_to_dto(diagnostic: &Diagnostic) -> DiagnosticDto {
    DiagnosticDto {
        code: diagnostic.code.clone(),
        severity: diagnostic.severity.as_str().to_owned(),
        category: diagnostic.category.as_str().to_owned(),
        message: diagnostic.message.clone(),
        primary: location_to_dto(&diagnostic.primary),
        related: diagnostic.related.iter().map(location_to_dto).collect(),
        notes: diagnostic.notes.clone(),
    }
}

fn location_to_dto(location: &DiagnosticLocation) -> DiagnosticLocationDto {
    match location {
        DiagnosticLocation::Part { part, offset } => DiagnosticLocationDto::Part {
            part: part.clone(),
            offset: *offset,
        },
        DiagnosticLocation::Sheet { sheet } => DiagnosticLocationDto::Sheet {
            sheet: sheet.clone(),
        },
        DiagnosticLocation::Cell { sheet, cell } => DiagnosticLocationDto::Cell {
            sheet: sheet.clone(),
            cell: cell.to_a1(),
        },
        DiagnosticLocation::Range { sheet, range } => DiagnosticLocationDto::Range {
            sheet: sheet.clone(),
            range: range.to_string(),
        },
        DiagnosticLocation::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => DiagnosticLocationDto::FormulaSpan {
            sheet: sheet.clone(),
            cell: cell.map(CellAddr::to_a1),
            start: *start,
            end: *end,
        },
        DiagnosticLocation::Input { name } => DiagnosticLocationDto::Input { name: name.clone() },
        DiagnosticLocation::Capability { name } => {
            DiagnosticLocationDto::Capability { name: name.clone() }
        }
        DiagnosticLocation::Vba {
            module,
            procedure,
            line,
        } => DiagnosticLocationDto::Vba {
            module: module.clone(),
            procedure: procedure.clone(),
            line: *line,
        },
    }
}

/// Options accepted by import/bundle/runtime constructors.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LimitsOptions {
    pub max_archive_bytes: Option<u64>,
    pub max_archive_entries: Option<u32>,
    pub max_entry_bytes: Option<u64>,
    pub max_uncompressed_bytes: Option<u64>,
    pub max_xml_depth: Option<u32>,
    pub max_cells: Option<u64>,
    pub max_formula_depth: Option<u32>,
    pub max_formula_ast_nodes: Option<u32>,
    pub max_array_cells: Option<u64>,
    pub max_eval_steps: Option<u64>,
    pub max_vba_steps: Option<u64>,
    pub max_inputs: Option<u32>,
    pub max_input_bytes: Option<u64>,
    pub max_network_requests: Option<u32>,
    pub max_network_request_bytes: Option<u64>,
    pub max_network_response_bytes: Option<u64>,
    pub max_file_bytes: Option<u64>,
    pub max_vfs_total_bytes: Option<u64>,
    pub max_export_bytes: Option<u64>,
}

impl LimitsOptions {
    /// Applies option overrides to default limits.
    pub(crate) fn apply(&self, limits: &mut Limits) {
        if let Some(value) = self.max_archive_bytes {
            limits.max_archive_bytes = value;
        }
        if let Some(value) = self.max_archive_entries {
            limits.max_archive_entries = value;
        }
        if let Some(value) = self.max_entry_bytes {
            limits.max_entry_bytes = value;
        }
        if let Some(value) = self.max_uncompressed_bytes {
            limits.max_uncompressed_bytes = value;
        }
        if let Some(value) = self.max_xml_depth {
            limits.max_xml_depth = value;
        }
        if let Some(value) = self.max_cells {
            limits.max_cells = value;
        }
        if let Some(value) = self.max_formula_depth {
            limits.max_formula_depth = value;
        }
        if let Some(value) = self.max_formula_ast_nodes {
            limits.max_formula_ast_nodes = value;
        }
        if let Some(value) = self.max_array_cells {
            limits.max_array_cells = value;
        }
        if let Some(value) = self.max_eval_steps {
            limits.max_eval_steps = value;
        }
        if let Some(value) = self.max_vba_steps {
            limits.max_vba_steps = value;
        }
        if let Some(value) = self.max_inputs {
            limits.max_inputs = value;
        }
        if let Some(value) = self.max_input_bytes {
            limits.max_input_bytes = value;
        }
        if let Some(value) = self.max_network_requests {
            limits.max_network_requests = value;
        }
        if let Some(value) = self.max_network_request_bytes {
            limits.max_network_request_bytes = value;
        }
        if let Some(value) = self.max_network_response_bytes {
            limits.max_network_response_bytes = value;
        }
        if let Some(value) = self.max_file_bytes {
            limits.max_file_bytes = value;
        }
        if let Some(value) = self.max_vfs_total_bytes {
            limits.max_vfs_total_bytes = value;
        }
        if let Some(value) = self.max_export_bytes {
            limits.max_export_bytes = value;
        }
    }
}

/// Options accepted by workbook imports.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ImportOptions {
    pub limits: Option<LimitsOptions>,
}

/// Deterministic calculation environment options (clock/RNG/locale/capabilities).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CalcEnvironmentOptions {
    pub year: Option<i32>,
    pub month: Option<u8>,
    pub day: Option<u8>,
    pub hour: Option<u8>,
    pub minute: Option<u8>,
    pub second: Option<u8>,
    pub seed: Option<u64>,
    pub locale: Option<String>,
    pub capabilities: Option<BTreeMap<String, String>>,
}

/// Builds a deterministic [`teburu::teburu_calc::MockEnvironment`] from JSON
/// options (used by `Workbook.recalculate` and runtime construction).
pub(crate) fn mock_environment_from_json(
    value: Option<&JsonValue>,
) -> Result<teburu::teburu_calc::MockEnvironment, WasmError> {
    use teburu::teburu_calc::{Locale, MockEnvironment};
    let options: CalcEnvironmentOptions = match value {
        Some(value) if !value.is_null() => {
            serde_json::from_value(value.clone()).map_err(|error| {
                WasmError::invalid_argument(format!("invalid environment options: {error}"))
            })?
        }
        _ => CalcEnvironmentOptions::default(),
    };
    let date = CivilDate::new(
        options.year.unwrap_or(MockEnvironment::DEFAULT_YEAR),
        options.month.unwrap_or(MockEnvironment::DEFAULT_MONTH),
        options.day.unwrap_or(MockEnvironment::DEFAULT_DAY),
    )
    .map_err(|error| WasmError::invalid_argument(format!("invalid environment date: {error}")))?;
    let time = CivilTime::from_hms(
        options.hour.unwrap_or(0),
        options.minute.unwrap_or(0),
        options.second.unwrap_or(0),
    )
    .map_err(|error| WasmError::invalid_argument(format!("invalid environment time: {error}")))?;
    let mut environment = MockEnvironment::new(date, time);
    if let Some(seed) = options.seed {
        environment = environment.with_seed(seed);
    }
    if let Some(locale) = options.locale.as_deref() {
        let lower = locale.to_ascii_lowercase();
        let comma_decimal =
            lower.starts_with("fr") || lower.starts_with("de") || lower.starts_with("es");
        let parsed = if comma_decimal {
            Locale::new(',', Some('.')).with_currency_symbol('€')
        } else if lower == "en-gb" {
            Locale::new('.', Some(',')).with_currency_symbol('£')
        } else if lower.starts_with("ja") {
            Locale::new('.', Some(',')).with_currency_symbol('¥')
        } else {
            Locale::en_us()
        };
        environment = environment.with_locale(parsed);
    }
    if let Some(capabilities) = options.capabilities {
        for (name, value) in capabilities {
            environment = environment.with_capability(name, value);
        }
    }
    Ok(environment)
}

/// Parses an optional JS options object.
pub(crate) fn parse_options<T: for<'de> Deserialize<'de> + Default>(
    value: Option<JsValue>,
) -> Result<T, WasmError> {
    let Some(value) = value else {
        return Ok(T::default());
    };
    if value.is_undefined() || value.is_null() {
        return Ok(T::default());
    }
    let json = js_to_json(value)?;
    serde_json::from_value(json)
        .map_err(|error| WasmError::invalid_argument(format!("invalid options: {error}")))
}

/// Parses import options and applies limit overrides.
pub(crate) fn parse_import_limits(options: Option<JsValue>) -> Result<Limits, WasmError> {
    let options: ImportOptions = parse_options(options)?;
    let mut limits = Limits::default();
    if let Some(overrides) = &options.limits {
        overrides.apply(&mut limits);
    }
    limits
        .validate()
        .map_err(|error| WasmError::invalid_argument(format!("invalid limits: {error}")))?;
    Ok(limits)
}

/// Extracts the message text from a JS exception or value.
pub(crate) fn js_value_to_string(value: &JsValue) -> String {
    if let Some(text) = value.as_string() {
        return text;
    }
    if let Ok(error) = js_sys::Reflect::get(value, &JsValue::from_str("message"))
        && let Some(text) = error.as_string()
    {
        return text;
    }
    format!("{value:?}")
}
