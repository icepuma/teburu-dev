use super::{CellAddr, ObjectError, RangeRef};

/// Parses an A1 range string, supporting sheet prefixes and multiple areas.
///
/// # Errors
///
/// Returns a catchable VBA error for invalid references or unsupported
/// external-workbook references.
pub fn parse_range_reference(
    default_sheet: &str,
    text: &str,
) -> Result<Vec<(String, RangeRef)>, ObjectError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ObjectError::Vba {
            number: 1004,
            description: "Range reference cannot be empty".to_string(),
        });
    }
    if trimmed.contains('[') || trimmed.contains(']') {
        return Err(ObjectError::unsupported(
            "Range",
            "external workbook references are not supported by the object bridge",
        ));
    }
    let mut result = Vec::new();
    for area in trimmed.split(',') {
        let area = area.trim();
        if area.is_empty() {
            return Err(ObjectError::Vba {
                number: 1004,
                description: "invalid empty range area".to_string(),
            });
        }
        let (sheet, reference) = split_sheet_qualified(default_sheet, area)?;
        let range = parse_a1_area(&reference).map_err(|detail| ObjectError::Vba {
            number: 1004,
            description: format!("invalid Range reference '{area}': {detail}"),
        })?;
        result.push((sheet, range));
    }
    Ok(result)
}

fn split_sheet_qualified(default_sheet: &str, area: &str) -> Result<(String, String), ObjectError> {
    let Some(bang_index) = area.rfind('!') else {
        return Ok((default_sheet.to_string(), area.to_string()));
    };
    let sheet_part = &area[..bang_index];
    let reference = &area[bang_index + 1..];
    let sheet = if let Some(inner) = sheet_part.strip_prefix('\'') {
        let Some(stripped) = inner.strip_suffix('\'') else {
            return Err(ObjectError::Vba {
                number: 1004,
                description: "unterminated quoted sheet name in reference".to_string(),
            });
        };
        stripped.replace("''", "'")
    } else {
        if sheet_part.contains(':') {
            return Err(ObjectError::unsupported(
                "Range",
                "3-D sheet references are not supported by the V2 bridge",
            ));
        }
        sheet_part.to_string()
    };
    if reference.trim().is_empty() {
        return Err(ObjectError::Vba {
            number: 1004,
            description: "missing cell reference after sheet qualifier".to_string(),
        });
    }
    Ok((sheet, reference.to_string()))
}

fn parse_a1_area(reference: &str) -> Result<RangeRef, String> {
    let (start, end) = match reference.split_once(':') {
        Some((start, end)) => (start.trim(), Some(end.trim())),
        None => (reference.trim(), None),
    };
    let parse_cell = |text: &str| -> Result<(u32, u32, bool, bool), String> {
        let mut col_abs = false;
        let mut row_abs = false;
        let mut rest = text;
        if let Some(stripped) = rest.strip_prefix('$') {
            col_abs = true;
            rest = stripped;
        }
        let col_end = rest
            .bytes()
            .position(|byte| !byte.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let col_text = &rest[..col_end];
        let mut row_text = &rest[col_end..];
        if let Some(stripped) = row_text.strip_prefix('$') {
            row_abs = true;
            row_text = stripped;
        }
        if col_text.is_empty() || row_text.is_empty() {
            return Err(format!("malformed cell reference '{text}'"));
        }
        let col = teburu_core::column_from_letters(col_text).map_err(|err| err.to_string())?;
        let row: u32 = row_text
            .parse()
            .map_err(|_| format!("invalid row in '{text}'"))?;
        if row == 0 || row > teburu_core::MAX_ROWS || col > teburu_core::MAX_COLS {
            return Err(format!("cell reference '{text}' is out of bounds"));
        }
        Ok((row, col, col_abs, row_abs))
    };
    // Whole columns (`A:C` / `$A:$C`).
    let looks_whole_columns = start
        .trim_start_matches('$')
        .bytes()
        .all(|byte| byte.is_ascii_alphabetic())
        && end.is_none_or(|end| {
            end.trim_start_matches('$')
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic())
        });
    if looks_whole_columns {
        let parse_col = |text: &str| -> Result<(u32, bool), String> {
            let (abs, rest) = match text.strip_prefix('$') {
                Some(rest) => (true, rest),
                None => (false, text),
            };
            let col = teburu_core::column_from_letters(rest).map_err(|err| err.to_string())?;
            Ok((col, abs))
        };
        let (start_col, start_abs) = parse_col(start)?;
        let (end_col, end_abs) = match end {
            Some(end) => parse_col(end)?,
            None => (start_col, start_abs),
        };
        let (c1, a1, c2, a2) = if start_col <= end_col {
            (start_col, start_abs, end_col, end_abs)
        } else {
            (end_col, end_abs, start_col, start_abs)
        };
        let start_ref = teburu_core::ColumnRef::with_absolute(c1, a1).map_err(|e| e.to_string())?;
        let end_ref = teburu_core::ColumnRef::with_absolute(c2, a2).map_err(|e| e.to_string())?;
        return RangeRef::whole_columns(start_ref, end_ref).map_err(|err| err.to_string());
    }
    // Whole rows (`1:3`).
    let looks_whole_rows = start
        .trim_start_matches('$')
        .bytes()
        .all(|b| b.is_ascii_digit())
        && end.is_some_and(|end| {
            !end.is_empty()
                && end
                    .trim_start_matches('$')
                    .bytes()
                    .all(|b| b.is_ascii_digit())
        });
    if looks_whole_rows {
        let parse_row = |text: &str| -> Result<(u32, bool), String> {
            let (abs, rest) = match text.strip_prefix('$') {
                Some(rest) => (true, rest),
                None => (false, text),
            };
            let row: u32 = rest.parse().map_err(|_| format!("invalid row '{text}'"))?;
            if row == 0 || row > teburu_core::MAX_ROWS {
                return Err(format!("row {row} is out of bounds"));
            }
            Ok((row, abs))
        };
        let (start_row, start_abs) = parse_row(start)?;
        let (end_row, end_abs) = match end {
            Some(end) => parse_row(end)?,
            None => (start_row, start_abs),
        };
        let (r1, a1, r2, a2) = if start_row <= end_row {
            (start_row, start_abs, end_row, end_abs)
        } else {
            (end_row, end_abs, start_row, start_abs)
        };
        let start_ref = teburu_core::RowRef::with_absolute(r1, a1).map_err(|e| e.to_string())?;
        let end_ref = teburu_core::RowRef::with_absolute(r2, a2).map_err(|e| e.to_string())?;
        return RangeRef::whole_rows(start_ref, end_ref).map_err(|err| err.to_string());
    }
    let (start_row, start_col, start_col_abs, start_row_abs) = parse_cell(start)?;
    let (end_row, end_col, end_col_abs, end_row_abs) = match end {
        Some(end) => parse_cell(end)?,
        None => (start_row, start_col, start_col_abs, start_row_abs),
    };
    let (r1, c1, c1_abs, r1_abs, r2, c2, c2_abs, r2_abs) =
        if (start_row, start_col) <= (end_row, end_col) {
            (
                start_row,
                start_col,
                start_col_abs,
                start_row_abs,
                end_row,
                end_col,
                end_col_abs,
                end_row_abs,
            )
        } else {
            (
                end_row,
                end_col,
                end_col_abs,
                end_row_abs,
                start_row,
                start_col,
                start_col_abs,
                start_row_abs,
            )
        };
    let start_addr = CellAddr::new(r1, c1).map_err(|e| e.to_string())?;
    let end_addr = CellAddr::new(r2, c2).map_err(|e| e.to_string())?;
    let start_cell = teburu_core::CellRef::with_absolute(start_addr, c1_abs, r1_abs);
    let end_cell = teburu_core::CellRef::with_absolute(end_addr, c2_abs, r2_abs);
    RangeRef::cells(start_cell, end_cell).map_err(|err| err.to_string())
}
