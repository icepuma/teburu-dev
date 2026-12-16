use super::{RuntimeError, Value, error_number};

pub(super) fn wildcard_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let name: Vec<char> = name.to_ascii_lowercase().chars().collect();
    let (mut p, mut n) = (0usize, 0usize);
    let (mut star_p, mut star_n) = (None, 0usize);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star_p = Some(p);
            star_n = n;
            p += 1;
        } else if let Some(star) = star_p {
            p = star + 1;
            star_n += 1;
            n = star_n;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

pub(super) fn print_text(value: &Value) -> Result<String, RuntimeError> {
    match value {
        Value::Empty | Value::Null | Value::Missing => Ok(String::new()),
        Value::Bool(true) => Ok("True".to_string()),
        Value::Bool(false) => Ok("False".to_string()),
        Value::String(text) => Ok(text.clone()),
        other => other.to_vba_string().map_err(RuntimeError::from),
    }
}

pub(super) fn write_text(value: &Value) -> Result<String, RuntimeError> {
    match value {
        Value::Empty | Value::Null | Value::Missing => Ok(String::new()),
        Value::Bool(true) => Ok("#TRUE#".to_string()),
        Value::Bool(false) => Ok("#FALSE#".to_string()),
        Value::String(text) => Ok(format!("\"{}\"", text.replace('"', "\"\""))),
        Value::Date(serial) => Ok(format_date_write(*serial)),
        other => other.to_vba_string().map_err(RuntimeError::from),
    }
}

pub(super) fn next_line(position: &mut usize, content: &[u8]) -> String {
    if *position >= content.len() {
        return String::new();
    }
    let start = *position;
    let mut index = start;
    while index < content.len() && content[index] != b'\r' && content[index] != b'\n' {
        index += 1;
    }
    let line = String::from_utf8_lossy(&content[start..index]).into_owned();
    if index < content.len() {
        if content[index] == b'\r' && content.get(index + 1) == Some(&b'\n') {
            index += 2;
        } else {
            index += 1;
        }
    }
    *position = index;
    line
}

pub(super) fn next_input_token(
    position: &mut usize,
    content: &[u8],
) -> Result<Value, RuntimeError> {
    // Skip whitespace and commas between fields.
    while *position < content.len()
        && matches!(content[*position], b' ' | b'\t' | b',' | b'\r' | b'\n')
    {
        *position += 1;
    }
    if *position >= content.len() {
        return Err(RuntimeError::vba(62, "Input past end of file"));
    }
    if content[*position] == b'"' {
        *position += 1;
        let mut bytes = Vec::new();
        while *position < content.len() {
            if content[*position] == b'"' {
                if content.get(*position + 1) == Some(&b'"') {
                    bytes.push(b'"');
                    *position += 2;
                } else {
                    *position += 1;
                    break;
                }
            } else {
                bytes.push(content[*position]);
                *position += 1;
            }
        }
        return Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    }
    let start = *position;
    while *position < content.len() && !matches!(content[*position], b',' | b'\r' | b'\n') {
        *position += 1;
    }
    let raw = String::from_utf8_lossy(&content[start..*position])
        .trim()
        .to_string();
    if raw.is_empty() {
        return Err(RuntimeError::vba(62, "Input past end of file"));
    }
    if raw.eq_ignore_ascii_case("true") {
        return Ok(Value::Bool(true));
    }
    if raw.eq_ignore_ascii_case("false") {
        return Ok(Value::Bool(false));
    }
    if raw.starts_with('#') && raw.ends_with('#') && raw.len() >= 2 {
        let inner = &raw[1..raw.len() - 1];
        if let Some(serial) = crate::datetime::parse_date_text(inner)
            .or_else(|| crate::datetime::parse_time_fraction(inner))
        {
            return Ok(Value::Date(serial));
        }
    }
    if let Ok(number) = raw.parse::<f64>()
        && number.is_finite()
    {
        return Ok(Value::Double(number));
    }
    Ok(Value::String(raw))
}

fn format_date_write(serial: f64) -> String {
    let Some(parts) = crate::datetime::parts_from_serial(serial) else {
        return format!("#{serial}#");
    };
    let has_time = parts.hour != 0 || parts.minute != 0 || parts.second != 0;
    if has_time {
        format!(
            "#{}/{}/{} {}:{:02}:{:02}#",
            parts.month, parts.day, parts.year, parts.hour, parts.minute, parts.second
        )
    } else {
        format!("#{}/{}/{}#", parts.month, parts.day, parts.year)
    }
}

pub(super) fn value_to_bytes(value: &Value) -> Result<Vec<u8>, RuntimeError> {
    match value {
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        Value::Byte(byte) => Ok(vec![*byte]),
        Value::Integer(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Long(number) => Ok(number.to_le_bytes().to_vec()),
        Value::LongLong(number) | Value::LongPtr(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Single(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Double(number) => Ok(number.to_le_bytes().to_vec()),
        Value::Bool(flag) => Ok(vec![u8::from(*flag)]),
        Value::Empty => Ok(Vec::new()),
        other => Err(RuntimeError::vba(
            error_number::TYPE_MISMATCH,
            format!("Put # cannot serialize {}", other.type_name()),
        )),
    }
}
