use super::{
    Arc, BTreeMap, Cached, Cell, CellAddr, CellIndexes, CellState, CellType, CellValue, CivilDate,
    CivilTime, Cow, DateSystem, ExcelError, Formula, FormulaKind, OoxmlError, OoxmlResult,
    PendingSharedFormula, RangeRef, Scalar, SharedGroup, SharedStrings, WorksheetCells,
    invalid_cell, parse_cell_address, parse_xsd_bool,
};

fn record_shared_group(
    groups: &mut BTreeMap<u32, SharedGroup>,
    addr: CellAddr,
    raw_text: &str,
    range: Option<RangeRef>,
    index: u32,
) {
    let group = groups.entry(index).or_default();
    if group.range.is_none()
        && let Some(range) = range
    {
        group.range = Some(range);
    }
    if group.master.is_none() && (!raw_text.is_empty() || range.is_some()) {
        group.master = Some(addr);
    }
}

fn parse_number(part: &str, addr: CellAddr, trimmed: &str) -> OoxmlResult<f64> {
    if !trimmed.is_empty()
        && trimmed.len() <= 9
        && trimmed.as_bytes().iter().all(u8::is_ascii_digit)
    {
        return Ok(f64::from(
            trimmed
                .bytes()
                .fold(0u32, |n, d| n * 10 + u32::from(d - b'0')),
        ));
    }
    let number = trimmed
        .parse::<f64>()
        .map_err(|_| invalid_cell(part, addr, format!("invalid numeric value {trimmed:?}")))?;

    if !number.is_finite() {
        return Err(invalid_cell(
            part,
            addr,
            format!("non-finite numeric value {trimmed:?}"),
        ));
    }
    Ok(number)
}

fn shared_index(part: &str, addr: CellAddr, text: &str) -> OoxmlResult<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(invalid_cell(
            part,
            addr,
            "shared-string cell has an empty index",
        ));
    }
    let index = trimmed.parse::<u64>().map_err(|_| {
        invalid_cell(
            part,
            addr,
            format!("invalid shared-string index {trimmed:?}"),
        )
    })?;

    Ok(index)
}

pub(super) fn consume_cells(
    rest: &mut &[u8],
    part: &str,
    row: u32,
    previous: &mut u32,
    shared: &SharedStrings,
    cells: &mut WorksheetCells<'_>,
) -> OoxmlResult<u64> {
    let mut count = 0;
    while let Some((reference, scalar, tail)) = simple_cell(rest) {
        let (addr, col) = parse_cell_address(part, Some(reference), row, *previous)?;
        store_scalar(part, addr, scalar, shared, cells)?;
        *previous = col;
        *rest = tail;
        count += 1;
    }
    Ok(count)
}

// Consume only balanced, unprefixed cells. Fall back to the event parser on
// other attributes, split reads and text that needs more than entity decoding.
fn simple_cell(input: &[u8]) -> Option<(&str, Scalar<'_>, &[u8])> {
    let input = input.strip_prefix(b"<c r=\"")?;
    let end = input.iter().take(11).position(|&b| b == b'"')?;
    let reference = std::str::from_utf8(&input[..end]).ok()?;
    if !reference.as_bytes().iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let input = &input[end + 1..];
    let (input, style) = if let Some(raw) = input.strip_prefix(b" s=\"") {
        let end = raw.iter().take(11).position(|&b| b == b'"')?;
        if !raw[..end].iter().all(u8::is_ascii_digit) {
            return None;
        }
        (
            &raw[end + 1..],
            Some(std::str::from_utf8(&raw[..end]).ok()?.parse().ok()?),
        )
    } else {
        (input, None)
    };
    if let Some(style) = style
        && let Some(tail) = input.strip_prefix(b"/>")
    {
        return Some((reference, Scalar::StyledBlank(style), tail));
    }
    let (input, cell_type) = if let Some(raw) = input.strip_prefix(b" t=\"") {
        let end = raw.iter().take(4).position(|&b| b == b'"')?;
        let cell_type = match &raw[..end] {
            b"n" => CellType::Number,
            b"s" => CellType::SharedString,
            b"str" => CellType::Str,
            b"b" => CellType::Bool,
            b"e" => CellType::Error,
            _ => return None,
        };
        (&raw[end + 1..], cell_type)
    } else {
        (input, CellType::Number)
    };
    if let Some(formula) = input.strip_prefix(b"><f") {
        if cell_type == CellType::SharedString {
            return None;
        }
        let (expr, index, tail) = if let Some(body) = formula.strip_prefix(b">") {
            let (expr, tail) = plain_text(body)?;
            if expr.trim().is_empty() {
                return None;
            }
            (expr, None, tail.strip_prefix(b"</f>")?)
        } else {
            let raw = formula.strip_prefix(b" t=\"shared\" si=\"")?;
            let end = raw.iter().take(11).position(|&b| b == b'"')?;
            if !raw[..end].iter().all(u8::is_ascii_digit) {
                return None;
            }
            let index = std::str::from_utf8(&raw[..end]).ok()?.parse().ok()?;
            (
                Cow::Borrowed(""),
                Some(index),
                raw[end..].strip_prefix(b"\"/>")?,
            )
        };
        let (cached, tail) = if let Some(v) = tail.strip_prefix(b"<v>") {
            if cell_type == CellType::Number {
                let (text, rest) = numeric_text(v)?;
                ((!text.is_empty()).then_some(Cached::Number(text)), rest)
            } else {
                let (value, rest) = typed_value(cell_type, v)?;
                (Some(Cached::Value(value)), rest)
            }
        } else {
            (None, tail)
        };
        let scalar = match index {
            Some(id) => Scalar::SharedMember(id, cached, style),
            None => Scalar::Formula(expr, cached, style),
        };
        return Some((reference, scalar, tail.strip_prefix(b"</c>")?));
    }
    let raw = input.strip_prefix(b"><v>")?;
    let (scalar, tail) = if matches!(cell_type, CellType::Number | CellType::SharedString) {
        let (text, tail) = numeric_text(raw)?;
        if text.is_empty() {
            return None;
        }
        let scalar = if cell_type == CellType::Number {
            Scalar::Number(text, style)
        } else {
            Scalar::Text(text, style)
        };
        (scalar, tail)
    } else {
        let (value, tail) = typed_value(cell_type, raw)?;
        (Scalar::Value(value, style), tail)
    };
    Some((reference, scalar, tail.strip_prefix(b"</c>")?))
}

/// Reads a `str`, `b` or `e` value. Leaves invalid ones to the event reader,
/// which reports the error.
fn typed_value(cell_type: CellType, raw: &[u8]) -> Option<(CellValue, &[u8])> {
    let (text, tail) = plain_text(raw)?;
    let value = match cell_type {
        CellType::Str => {
            let mut text = text.into_owned();
            crate::xstring::decode(&mut text, 0);
            CellValue::Text(text)
        }
        CellType::Bool => CellValue::boolean(parse_xsd_bool(text.trim())?),
        CellType::Error => CellValue::error(ExcelError::parse(text.trim()).ok()?),
        _ => return None,
    };
    Some((value, tail.strip_prefix(b"</v>")?))
}

/// Reads text up to the next tag and resolves the five predefined entities.
/// Leaves character references, line endings that need normalization and
/// anything invalid to the event reader.
fn plain_text(raw: &[u8]) -> Option<(Cow<'_, str>, &[u8])> {
    const ENTITIES: [(&str, char); 5] = [
        ("amp;", '&'),
        ("lt;", '<'),
        ("gt;", '>'),
        ("quot;", '"'),
        ("apos;", '\''),
    ];
    let end = raw.iter().position(|&b| b == b'<')?;
    let text = std::str::from_utf8(&raw[..end]).ok()?;
    let mut entities = false;
    for b in text.bytes() {
        entities |= b == b'&';
        if b < b' ' && !matches!(b, b'\t' | b'\n') {
            return None;
        }
    }
    if text.contains("]]>") {
        return None;
    }
    if !entities {
        return Some((Cow::Borrowed(text), &raw[end..]));
    }
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split('&');
    out.push_str(parts.next()?);
    for part in parts {
        let (name, c) = ENTITIES.iter().find(|(name, _)| part.starts_with(name))?;
        out.push(*c);
        out.push_str(&part[name.len()..]);
    }
    Some((Cow::Owned(out), &raw[end..]))
}

fn numeric_text(raw: &[u8]) -> Option<(&str, &[u8])> {
    let end = raw.iter().take(64).position(|&b| b == b'<')?;
    if !raw[..end]
        .iter()
        .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E'))
    {
        return None;
    }
    Some((
        std::str::from_utf8(&raw[..end]).ok()?,
        raw[end..].strip_prefix(b"</v>")?,
    ))
}

fn cached_value(part: &str, addr: CellAddr, cached: Cached<'_>) -> OoxmlResult<CellValue> {
    match cached {
        Cached::Number(text) => parse_number(part, addr, text).map(CellValue::Number),
        Cached::Value(value) => Ok(value),
    }
}

fn store_scalar(
    part: &str,
    addr: CellAddr,
    scalar: Scalar<'_>,
    shared: &SharedStrings,
    cells: &mut WorksheetCells<'_>,
) -> OoxmlResult<()> {
    let ok = match scalar {
        Scalar::SharedMember(index, cached, style) => {
            let cached = cached
                .map(|value| cached_value(part, addr, value))
                .transpose()?;
            cells.check_budget()?;
            // The first master and range are final once both have been seen.
            // Earlier members still wait for the end of the worksheet.
            let indexes = CellIndexes {
                style,
                cm: None,
                vm: None,
            };
            if let Some(group) = cells.groups.get(&index)
                && group.master.is_some()
                && group.range.is_some()
            {
                let kind = FormulaKind::shared(index, group.master, group.range);
                let cell = Cell::from_formula(Formula::new("", kind).with_cached(cached));
                cells.data.push(addr, indexes.apply(cell), None)
            } else {
                cells.pending.push(PendingSharedFormula {
                    addr,
                    index,
                    cached,
                    raw_text: String::new(),
                    indexes,
                });
                return Ok(());
            }
        }
        Scalar::Formula(expr, cached, style) => {
            let value = cached
                .map(|value| cached_value(part, addr, value))
                .transpose()?;
            cells.check_budget()?;
            let cell =
                Cell::from_formula(Formula::new(expr, FormulaKind::Normal).with_cached(value));
            let cell = if let Some(id) = style {
                cell.with_style_index(id)
            } else {
                cell
            };
            cells.data.push(addr, cell, None)
        }
        Scalar::Number(text, style) => {
            let value = parse_number(part, addr, text)?;
            cells.check_budget()?;
            cells.data.push_number(addr, value, style)
        }
        Scalar::Value(value, style) => {
            cells.check_budget()?;
            let indexes = CellIndexes {
                style,
                cm: None,
                vm: None,
            };
            cells
                .data
                .push(addr, indexes.apply(Cell::from_value(value)), None)
        }
        Scalar::StyledBlank(style) => {
            cells.check_budget()?;
            let cell = Cell::from_value(CellValue::Empty).with_style_index(style);
            cells.data.push(addr, cell, None)
        }
        Scalar::Text(text, style) => {
            let index = shared_index(part, addr, text)?;
            let id = u32::try_from(index)
                .ok()
                .filter(|&id| (id as usize) < shared.len())
                .ok_or_else(|| OoxmlError::SharedStringOutOfRange {
                    part: part.to_owned(),
                    index,
                    count: shared.len(),
                })?;
            cells.check_budget()?;
            let guide = shared.guides.get(&index).cloned();
            if let Some(style) = style {
                let value = shared.copy(part, index)?;
                let cell = Cell::from_value(CellValue::text(value)).with_style_index(style);
                cells.data.push(addr, cell, guide)
            } else {
                cells.data.push_shared(addr, id, guide)
            }
        }
    };
    if ok {
        Ok(())
    } else {
        Err(invalid_cell(part, addr, "out of order cell"))
    }
}

pub(super) fn finish_cell(
    state: CellState,
    part: &str,
    shared: &SharedStrings,
    date_system: DateSystem,
    cells: &mut WorksheetCells<'_>,
) -> OoxmlResult<()> {
    let CellState {
        addr,
        cell_type,
        indexes,
        formula_present,
        formula_raw,
        formula_kind,
        formula_range,
        formula_depth: _,
        value_present,
        value_text,
        value_depth: _,
        inline_present,
        inline_depth: _,
        mut inline_rich,
    } = state;

    if !formula_present
        && !inline_present
        && value_present
        && indexes.cm.is_none()
        && indexes.vm.is_none()
    {
        let scalar = match cell_type {
            CellType::Number if !value_text.trim().is_empty() => {
                Some(Scalar::Number(value_text.trim(), indexes.style))
            }
            CellType::SharedString if indexes.style.is_none() => {
                Some(Scalar::Text(&value_text, None))
            }
            _ => None,
        };
        if let Some(scalar) = scalar {
            store_scalar(part, addr, scalar, shared, cells)?;
            cells.scratch = value_text;
            return Ok(());
        }
    }

    let mut guide = None;
    let cell = if formula_present {
        let cached = if value_present {
            decode_value(
                cell_type,
                &value_text,
                addr,
                part,
                shared,
                date_system,
                &mut None,
            )?
        } else {
            None
        };
        if let FormulaKind::Shared { index, .. } = formula_kind {
            cells.check_budget()?;
            record_shared_group(&mut cells.groups, addr, &formula_raw, formula_range, index);
            cells.pending.push(PendingSharedFormula {
                addr,
                index,
                raw_text: formula_raw,
                cached,
                indexes,
            });
            return Ok(());
        }
        if matches!(formula_kind, FormulaKind::Normal) && formula_raw.trim().is_empty() {
            cells.check_budget()?;
            cells.pending_empty_formulas.push((addr, cached, indexes));
            return Ok(());
        }
        let formula_kind = if matches!(formula_kind, FormulaKind::Array { .. })
            && indexes.cm.is_some_and(|cm| cells.dynamic_cm.contains(&cm))
        {
            if let Some(range) = formula_range
                && range.cell_count() > 1
            {
                cells.dynamic_ranges.push((addr, range));
            }
            FormulaKind::dynamic_array(formula_range)
        } else {
            if let FormulaKind::DynamicArray { range: Some(range) } = formula_kind
                && range.cell_count() > 1
            {
                cells.dynamic_ranges.push((addr, range));
            }
            formula_kind
        };
        Cell::from_formula(Formula::new(formula_raw, formula_kind).with_cached(cached))
    } else {
        guide = inline_rich.take_phonetic();
        let value = if inline_present || (cell_type == CellType::InlineStr && value_present) {
            let text = if inline_present {
                inline_rich.take_text()
            } else {
                let mut text = value_text;
                crate::xstring::decode(&mut text, 0);
                text
            };
            CellValue::text(text)
        } else if value_present {
            decode_value(
                cell_type,
                &value_text,
                addr,
                part,
                shared,
                date_system,
                &mut guide,
            )?
            .unwrap_or_default()
        } else {
            CellValue::Empty
        };
        Cell::from_value(value)
    };
    let cell = indexes.apply(cell);
    if cell.is_blank_storage() {
        return Ok(());
    }
    cells.check_budget()?;
    if !cells.data.push(addr, cell, guide) {
        return Err(invalid_cell(
            part,
            addr,
            "invalid cell order or phonetic guide",
        ));
    }
    Ok(())
}

fn decode_value(
    cell_type: CellType,
    text: &str,
    addr: CellAddr,
    part: &str,
    shared: &SharedStrings,
    date_system: DateSystem,
    guide: &mut Option<Arc<str>>,
) -> OoxmlResult<Option<CellValue>> {
    match cell_type {
        CellType::Number => {
            if text.trim().is_empty() {
                return Ok(None);
            }
            Ok(Some(CellValue::Number(parse_number(
                part,
                addr,
                text.trim(),
            )?)))
        }
        CellType::SharedString => {
            let index = shared_index(part, addr, text)?;
            *guide = shared.guides.get(&index).cloned();
            Ok(Some(CellValue::text(shared.copy(part, index)?)))
        }
        CellType::Str | CellType::InlineStr => {
            let mut text = text.to_owned();
            crate::xstring::decode(&mut text, 0);
            Ok(Some(CellValue::Text(text)))
        }
        CellType::Bool => {
            let trimmed = text.trim();
            let value = parse_xsd_bool(trimmed).ok_or_else(|| {
                invalid_cell(
                    part,
                    addr,
                    format!("invalid boolean cell value {trimmed:?}"),
                )
            })?;
            Ok(Some(CellValue::boolean(value)))
        }
        CellType::Error => {
            let trimmed = text.trim();
            let error = ExcelError::parse(trimmed).map_err(|_| {
                invalid_cell(
                    part,
                    addr,
                    format!("unknown Excel error literal {trimmed:?}"),
                )
            })?;
            Ok(Some(CellValue::error(error)))
        }
        CellType::Date => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Err(invalid_cell(part, addr, "empty ISO date cell value"));
            }
            let serial = parse_iso_date_serial(trimmed, date_system).map_err(|detail| {
                invalid_cell(part, addr, format!("invalid ISO date: {detail}"))
            })?;
            let value = CellValue::number(serial).map_err(|_| {
                invalid_cell(
                    part,
                    addr,
                    format!("non-finite date serial for {trimmed:?}"),
                )
            })?;
            Ok(Some(value))
        }
    }
}

fn parse_iso_date_serial(input: &str, system: DateSystem) -> Result<f64, String> {
    let (date_part, time_part) = match input.find(['T', 't']) {
        Some(index) => (&input[..index], Some(&input[index + 1..])),
        None => (input, None),
    };
    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() != 3 {
        return Err(format!("expected YYYY-MM-DD date, found {date_part:?}"));
    }
    let year_text = date_parts[0];
    let month_text = date_parts[1];
    let day_text = date_parts[2];
    if year_text.len() != 4
        || month_text.len() != 2
        || day_text.len() != 2
        || !year_text.bytes().all(|b| b.is_ascii_digit())
        || !month_text.bytes().all(|b| b.is_ascii_digit())
        || !day_text.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("invalid date components in {date_part:?}"));
    }
    let year = year_text
        .parse::<i32>()
        .map_err(|_| format!("invalid year {year_text:?}"))?;
    let month = month_text
        .parse::<u8>()
        .map_err(|_| format!("invalid month {month_text:?}"))?;
    let day = day_text
        .parse::<u8>()
        .map_err(|_| format!("invalid day {day_text:?}"))?;
    let date = CivilDate::new(year, month, day).map_err(|error| error.to_string())?;

    let serial = if let Some(time_with_zone) = time_part {
        let time_text = strip_timezone(time_with_zone)?;
        let (clock_text, fraction_text) = match time_text.split_once('.') {
            Some((clock, fraction)) => (clock, Some(fraction)),
            None => (time_text, None),
        };
        let clock_parts: Vec<&str> = clock_text.split(':').collect();
        if clock_parts.len() != 2 && clock_parts.len() != 3 {
            return Err(format!("invalid time {time_text:?}"));
        }
        let hour = parse_two_digits(clock_parts[0], "hour")?;
        let minute = parse_two_digits(clock_parts[1], "minute")?;
        let second = if clock_parts.len() == 3 {
            parse_two_digits(clock_parts[2], "second")?
        } else {
            0
        };
        let nanos = match fraction_text {
            Some(fraction) => parse_fraction_nanos(fraction)?,
            None => 0,
        };
        let time =
            CivilTime::new(hour, minute, second, nanos).map_err(|error| error.to_string())?;
        system
            .date_time_to_serial(date, time)
            .map_err(|error| error.to_string())?
    } else {
        system
            .date_to_serial(date)
            .map_err(|error| error.to_string())?
    };
    if serial.is_finite() {
        Ok(serial)
    } else {
        Err("non-finite date serial".to_owned())
    }
}

fn parse_two_digits(text: &str, field: &str) -> Result<u8, String> {
    if text.len() != 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid {field} {text:?}"));
    }
    text.parse::<u8>()
        .map_err(|_| format!("invalid {field} {text:?}"))
}

fn parse_fraction_nanos(text: &str) -> Result<u32, String> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid fractional seconds {text:?}"));
    }
    let mut nanos_text = String::with_capacity(9);
    for byte in text.bytes().take(9) {
        nanos_text.push(char::from(byte));
    }
    while nanos_text.len() < 9 {
        nanos_text.push('0');
    }
    nanos_text
        .parse::<u32>()
        .map_err(|_| format!("invalid fractional seconds {text:?}"))
}

fn strip_timezone(time: &str) -> Result<&str, String> {
    if let Some(stripped) = time.strip_suffix('Z').or_else(|| time.strip_suffix('z')) {
        return Ok(stripped);
    }
    if let Some(index) = time.find(['+', '-']) {
        let base = &time[..index];
        let offset = &time[index + 1..];
        if offset.len() != 5
            || offset.as_bytes().get(2) != Some(&b':')
            || !offset[..2].bytes().all(|b| b.is_ascii_digit())
            || !offset[3..].bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!("invalid timezone offset in {time:?}"));
        }
        let hours = offset[..2]
            .parse::<u8>()
            .map_err(|_| format!("invalid timezone offset in {time:?}"))?;
        let minutes = offset[3..]
            .parse::<u8>()
            .map_err(|_| format!("invalid timezone offset in {time:?}"))?;
        if hours > 23 || minutes > 59 {
            return Err(format!("invalid timezone offset in {time:?}"));
        }
        return Ok(base);
    }
    Ok(time)
}
