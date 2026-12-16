use super::{
    ConditionalFormatRule, ObjectError, ObjectModelState, RangeRef, ValidationRule, Value,
    host_error_vba, validate_error_style, validate_validation_operator, validate_validation_type,
    value_to_i64, value_to_string, value_truthy, vba_error,
};

fn get_validation_rule(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
) -> Result<ValidationRule, ObjectError> {
    Ok(state
        .host
        .validation(sheet, range)
        .map_err(host_error_vba)?
        .unwrap_or_default())
}

pub(super) fn get_validation_member(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
) -> Result<Value, ObjectError> {
    let rule = get_validation_rule(state, sheet, range)?;
    match lower {
        "type" => Ok(Value::Long(rule.rule_type)),
        "operator" => Ok(Value::Long(rule.operator)),
        "formula1" => Ok(Value::String(rule.formula1)),
        "formula2" => Ok(Value::String(rule.formula2.unwrap_or_default())),
        "ignoreblank" => Ok(Value::Bool(rule.ignore_blank)),
        "incelldropdown" => Ok(Value::Bool(rule.in_cell_dropdown)),
        "inputtitle" => Ok(Value::String(rule.input_title.unwrap_or_default())),
        "inputmessage" => Ok(Value::String(rule.input_message.unwrap_or_default())),
        "errortitle" => Ok(Value::String(rule.error_title.unwrap_or_default())),
        "errormessage" => Ok(Value::String(rule.error_message.unwrap_or_default())),
        "showinput" => Ok(Value::Bool(rule.show_input)),
        "showerror" => Ok(Value::Bool(rule.show_error)),
        "errorstyle" => Ok(Value::Long(rule.error_style)),
        "count" => Ok(Value::Long(i32::from(
            state
                .host
                .validation(sheet, range)
                .map_err(host_error_vba)?
                .is_some(),
        ))),
        _ => Err(ObjectError::unsupported(
            format!("Validation.{lower}"),
            "Validation member is not supported",
        )),
    }
}

pub(super) fn set_validation_member(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    let mut rule = get_validation_rule(state, sheet, range)?;
    match lower {
        "type" => rule.rule_type = validate_validation_type(value_to_i64(value)?)?,
        "operator" => rule.operator = validate_validation_operator(value_to_i64(value)?)?,
        "formula1" => rule.formula1 = value_to_string(value)?,
        "formula2" => rule.formula2 = Some(value_to_string(value)?),
        "ignoreblank" => rule.ignore_blank = value_truthy(value)?,
        "incelldropdown" => rule.in_cell_dropdown = value_truthy(value)?,
        "inputtitle" => rule.input_title = Some(value_to_string(value)?),
        "inputmessage" => rule.input_message = Some(value_to_string(value)?),
        "errortitle" => rule.error_title = Some(value_to_string(value)?),
        "errormessage" => rule.error_message = Some(value_to_string(value)?),
        "showinput" => rule.show_input = value_truthy(value)?,
        "showerror" => rule.show_error = value_truthy(value)?,
        "errorstyle" => rule.error_style = validate_error_style(value_to_i64(value)?)?,
        _ => {
            return Err(ObjectError::unsupported(
                format!("Validation.{lower}"),
                "Validation property is read-only or unsupported",
            ));
        }
    }
    state
        .host
        .set_validation(sheet, range, &rule)
        .map_err(host_error_vba)
}

pub(super) fn get_conditional_rules(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
) -> Result<Vec<ConditionalFormatRule>, ObjectError> {
    state
        .host
        .format_conditions(sheet, range)
        .map_err(host_error_vba)
}

pub(super) fn update_conditional_rule(
    state: &mut ObjectModelState,
    sheet: &str,
    range: RangeRef,
    index: usize,
    rule: &ConditionalFormatRule,
) -> Result<(), ObjectError> {
    let mut rules = get_conditional_rules(state, sheet, range)?;
    if index == 0 || index > rules.len() {
        return Err(vba_error(
            9,
            format!("format condition index {index} out of range"),
        ));
    }
    rules[index - 1] = rule.clone();
    state
        .host
        .set_format_conditions(sheet, range, &rules)
        .map_err(host_error_vba)
}

pub(super) fn get_conditional_rule(
    state: &ObjectModelState,
    sheet: &str,
    range: RangeRef,
    index: usize,
) -> Result<ConditionalFormatRule, ObjectError> {
    let rules = get_conditional_rules(state, sheet, range)?;
    rules
        .get(index.saturating_sub(1))
        .cloned()
        .ok_or_else(|| vba_error(9, format!("format condition index {index} out of range")))
}
