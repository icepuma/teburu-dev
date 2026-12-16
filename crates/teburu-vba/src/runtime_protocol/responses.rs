use super::{
    CivilDate, CivilTime, DateSystem, Diagnostic, DiagnosticCategory, DiagnosticLocation,
    ExcelError, ExecutionReport, FormFieldSpec, InputValue, Limits, OutputValue, RuntimeError,
    RuntimeFormFieldSpec, Value, convert_form_field_type, field_description,
};

/// Converts a runtime [`InputValue`] into a VBA macro argument value.
#[must_use]
pub fn input_value_to_vba_value(value: &InputValue, date_system: DateSystem) -> Value {
    match value {
        InputValue::Empty | InputValue::Form(_) => Value::Empty,
        InputValue::Number(number) => Value::Double(*number),
        InputValue::Integer(integer) => Value::LongLong(*integer),
        InputValue::Bool(flag) => Value::Bool(*flag),
        InputValue::Text(text) => Value::String(text.clone()),
        InputValue::Date(date) => Value::Date(civil_date_to_serial(*date, date_system)),
        InputValue::DateTime(date, time) => {
            Value::Date(civil_datetime_to_serial(*date, *time, date_system))
        }
        InputValue::Error(error) => Value::Error(excel_error_to_cv_err(*error)),
        InputValue::Matrix(matrix) => {
            let rows = i32::try_from(matrix.rows()).unwrap_or(i32::MAX);
            let cols = i32::try_from(matrix.cols()).unwrap_or(i32::MAX);
            let elements = matrix
                .values()
                .iter()
                .map(|value| input_value_to_vba_value(value, date_system))
                .collect();
            let dims = vec![
                crate::value::ArrayDim {
                    lower: 0,
                    upper: rows.saturating_sub(1),
                },
                crate::value::ArrayDim {
                    lower: 0,
                    upper: cols.saturating_sub(1),
                },
            ];
            Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                crate::value::VbaArray {
                    dims,
                    elements,
                    base_type: crate::value::VbaType::Variant,
                },
            )))
        }
        InputValue::Blob(blob) => Value::String(blob.name.clone()),
    }
}

fn excel_error_to_cv_err(error: ExcelError) -> i32 {
    match error {
        ExcelError::Div0 => 2007,
        ExcelError::Ref => 2023,
        ExcelError::Name => 2029,
        ExcelError::Num => 2036,
        ExcelError::Na => 2042,
        ExcelError::GettingData => 2045,
        _ => 2015,
    }
}

fn civil_date_to_serial(date: CivilDate, _system: DateSystem) -> f64 {
    let days = days_from_civil(date.year(), i64::from(date.month()), i64::from(date.day()));
    // OLE Automation epoch is 1899-12-30.
    let epoch = days_from_civil(1899, 12, 30);
    (days - epoch) as f64
}

fn civil_datetime_to_serial(date: CivilDate, time: CivilTime, system: DateSystem) -> f64 {
    let fraction = (f64::from(time.hour()) * 3600.0
        + f64::from(time.minute()) * 60.0
        + f64::from(time.second())
        + f64::from(time.nanosecond()) / 1_000_000_000.0)
        / 86_400.0;
    civil_date_to_serial(date, system) + fraction
}

fn days_from_civil(year: i32, month: i64, day: i64) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Converts a VBA result value into a runtime [`OutputValue`].
///
/// Scalar values map directly; arrays become matrices; UDTs/objects use their
/// deterministic `TypeName` text (the full VBA value is preserved by the VBA
/// execution report DTO).
#[must_use]
pub fn vba_value_to_output(value: &Value) -> OutputValue {
    match value {
        Value::Empty | Value::Null | Value::Missing => OutputValue::Empty,
        Value::Bool(flag) => OutputValue::Bool(*flag),
        Value::Byte(number) => OutputValue::Integer(i64::from(*number)),
        Value::Integer(number) => OutputValue::Integer(i64::from(*number)),
        Value::Long(number) => OutputValue::Integer(i64::from(*number)),
        Value::LongLong(number) | Value::LongPtr(number) => OutputValue::Integer(*number),
        Value::Single(number) => {
            if number.is_finite() {
                OutputValue::Number(f64::from(*number))
            } else {
                OutputValue::Error(ExcelError::Num)
            }
        }
        Value::Double(number) => {
            if number.is_finite() {
                OutputValue::Number(*number)
            } else {
                OutputValue::Error(ExcelError::Num)
            }
        }
        Value::Currency(scaled) => OutputValue::Number(*scaled as f64 / 10_000.0),
        Value::Decimal(decimal) => decimal
            .to_plain_string()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map_or(
                OutputValue::Text(decimal.to_plain_string()),
                OutputValue::Number,
            ),
        Value::Date(serial) => OutputValue::Number(*serial),
        Value::String(text) => OutputValue::Text(text.clone()),
        Value::Error(number) => OutputValue::Error(cv_err_to_excel_error(*number)),
        Value::Object(object) => OutputValue::Text(object.as_ref().map_or_else(
            || "Nothing".to_string(),
            super::super::value::ObjectRef::describe,
        )),
        Value::Udt(udt) => OutputValue::Text(udt.borrow().type_name.clone()),
        Value::Array(array) => {
            let Ok(array) = array.try_borrow() else {
                return OutputValue::Empty;
            };
            let dims = &array.dims;
            let (rows, cols) = match dims.len() {
                0 => return OutputValue::Empty,
                1 => (1usize, dims[0].len()),
                _ => (dims[0].len(), dims[1].len()),
            };
            if rows == 0 || cols == 0 {
                return OutputValue::Empty;
            }
            let mut values = Vec::with_capacity(rows.saturating_mul(cols));
            for index in 0..rows * cols {
                values.push(
                    array
                        .elements
                        .get(index)
                        .map_or(OutputValue::Empty, vba_value_to_output),
                );
            }
            teburu_runtime::value::Matrix::new(rows, cols, values)
                .map_or(OutputValue::Empty, OutputValue::Matrix)
        }
    }
}

fn cv_err_to_excel_error(number: i32) -> ExcelError {
    crate::object_model::vba_error_to_excel(number).unwrap_or(ExcelError::Value)
}

/// Converts a VBA runtime error to a structured core [`Diagnostic`].
#[must_use]
pub fn runtime_error_to_diagnostic(error: &RuntimeError) -> Diagnostic {
    let code = error.code();
    let category = match error {
        RuntimeError::Denied { code, .. } | RuntimeError::Unsupported { code, .. } => {
            if *code == "vba.capability.timeout"
                || code.starts_with("vba.capability")
                || code.starts_with("vba.network")
                || code.starts_with("vba.vfs")
            {
                DiagnosticCategory::Capability
            } else {
                DiagnosticCategory::Vba
            }
        }
        RuntimeError::FuelExhausted { .. }
        | RuntimeError::CallDepthExceeded { .. }
        | RuntimeError::ArrayLimitExceeded { .. }
        | RuntimeError::StringLimitExceeded { .. }
        | RuntimeError::ObjectLimitExceeded { .. } => DiagnosticCategory::Limit,
        RuntimeError::Vba { .. } | RuntimeError::UndefinedName { .. } => DiagnosticCategory::Vba,
        RuntimeError::Suspended(_) => DiagnosticCategory::Runtime,
    };
    let message = match error {
        RuntimeError::Vba {
            number,
            description,
            source,
        } => source.as_ref().map_or_else(
            || format!("VBA runtime error {number}: {description}"),
            |source| format!("VBA runtime error {number} ({source}): {description}"),
        ),
        other => other.to_string(),
    };
    Diagnostic::error(
        code,
        category,
        message,
        DiagnosticLocation::Vba {
            module: None,
            procedure: None,
            line: None,
        },
    )
}

/// Returns structured diagnostics for an execution report (one error for a
/// failed report, empty for completed/suspended reports).
#[must_use]
pub fn report_diagnostics(report: &ExecutionReport) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    if let Some(error) = &report.error {
        diagnostics.push(runtime_error_to_diagnostic(error));
    }
    diagnostics
}

/// Converts a VBA form field type/constraint into runtime form fields.
#[must_use]
pub fn form_field_to_runtime(field: &FormFieldSpec) -> RuntimeFormFieldSpec {
    RuntimeFormFieldSpec::new(
        field.name.clone(),
        field.label.clone(),
        convert_form_field_type(field),
    )
    .with_description(field_description(field))
}

/// Returns the runtime limits converted to VBA execution limits.
#[must_use]
pub fn execution_limits_from_limits(limits: &Limits) -> crate::interpreter::ExecutionLimits {
    crate::interpreter::ExecutionLimits::from(limits)
}
