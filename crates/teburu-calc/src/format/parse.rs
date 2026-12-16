use super::{
    AmPmStyle, Condition, ConditionOp, DatePart, DigitKind, ElapsedUnit, ExpSign, FormatError,
    MAX_FORMAT_SECTIONS, Piece, Section,
};

pub(super) fn parse_code(code: &str) -> Result<Vec<Section>, FormatError> {
    if code.is_empty() {
        return Err(FormatError::EmptyCode);
    }
    let chars: Vec<char> = code.chars().collect();
    let mut raw_sections: Vec<(Option<Condition>, Vec<Piece>)> = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut condition: Option<Condition> = None;
    let mut index = 0usize;
    let mut quoted = false;
    while index < chars.len() {
        let ch = chars[index];
        if quoted {
            if ch == '"' {
                quoted = false;
            } else {
                push_literal(&mut pieces, ch);
            }
            index += 1;
            continue;
        }
        match ch {
            ';' => {
                raw_sections.push((condition.take(), std::mem::take(&mut pieces)));
                if raw_sections.len() > MAX_FORMAT_SECTIONS {
                    return Err(FormatError::TooManySections);
                }
                index += 1;
            }
            '"' => {
                quoted = true;
                index += 1;
            }
            '\\' => {
                if let Some(next) = chars.get(index + 1) {
                    push_literal(&mut pieces, *next);
                    index += 2;
                } else {
                    push_literal(&mut pieces, '\\');
                    index += 1;
                }
            }
            '_' => {
                // Spacing token: approximate the width of the skipped character.
                if let Some(next) = chars.get(index + 1) {
                    let _ = next;
                    push_literal(&mut pieces, ' ');
                    index += 2;
                } else {
                    push_literal(&mut pieces, '_');
                    index += 1;
                }
            }
            '*' => {
                // Fill token: without a column width, emit the fill character
                // once (documented approximation).
                if let Some(next) = chars.get(index + 1) {
                    push_literal(&mut pieces, *next);
                    index += 2;
                } else {
                    push_literal(&mut pieces, '*');
                    index += 1;
                }
            }
            '[' => {
                let mut end = index + 1;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end >= chars.len() {
                    return Err(FormatError::UnterminatedBracket);
                }
                let content: String = chars[index + 1..end].iter().collect();
                if let Some(parsed) = parse_condition(&content)? {
                    if condition.replace(parsed).is_some() {
                        return Err(FormatError::InvalidCondition);
                    }
                } else if let Some(unit) = parse_elapsed(&content) {
                    pieces.push(Piece::Elapsed(elapsed_width(&content), unit));
                } else if let Some(Some(symbol)) = parse_currency_bracket(&content) {
                    push_literal(&mut pieces, symbol);
                } else if parse_currency_bracket(&content).is_some() {
                    // Locale-only currency bracket, for example `[$-409]`.
                } else {
                    // Colors, locale identifiers, DBNum, and unknown metadata are
                    // accepted and ignored for text output.
                }
                index = end + 1;
            }
            '@' => {
                pieces.push(Piece::At);
                index += 1;
            }
            '0' => {
                pieces.push(Piece::Digit(DigitKind::Zero));
                index += 1;
            }
            '#' => {
                pieces.push(Piece::Digit(DigitKind::Hash));
                index += 1;
            }
            '?' => {
                pieces.push(Piece::Digit(DigitKind::Question));
                index += 1;
            }
            '.' => {
                pieces.push(Piece::Decimal);
                index += 1;
            }
            ',' => {
                pieces.push(Piece::Comma);
                index += 1;
            }
            '%' => {
                pieces.push(Piece::Percent);
                index += 1;
            }
            '/' => {
                pieces.push(Piece::Slash);
                index += 1;
            }
            'A' | 'a' => {
                if let Some((style, consumed)) = parse_ampm(&chars[index..]) {
                    pieces.push(Piece::AmPm(style));
                    index += consumed;
                } else {
                    push_literal(&mut pieces, ch);
                    index += 1;
                }
            }
            'G' | 'g' => {
                if matches_word(&chars[index..], "General") {
                    pieces.push(Piece::General);
                    index += "General".chars().count();
                } else {
                    push_literal(&mut pieces, ch);
                    index += 1;
                }
            }
            'E' | 'e' => {
                if let Some((piece, consumed)) = parse_exponent(&chars[index..]) {
                    pieces.push(piece);
                    index += consumed;
                } else {
                    push_literal(&mut pieces, ch);
                    index += 1;
                }
            }
            _ if ch.eq_ignore_ascii_case(&'y') => {
                let (count, consumed) = run_length(&chars[index..], 'y');
                pieces.push(Piece::Date(DatePart::Year(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'m') => {
                let (count, consumed) = run_length(&chars[index..], 'm');
                pieces.push(Piece::Date(DatePart::Month(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'d') => {
                let (count, consumed) = run_length(&chars[index..], 'd');
                pieces.push(Piece::Date(DatePart::Day(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'h') => {
                let (count, consumed) = run_length(&chars[index..], 'h');
                pieces.push(Piece::Date(DatePart::Hour(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'s') => {
                let (count, consumed) = run_length(&chars[index..], 's');
                pieces.push(Piece::Date(DatePart::Second(count)));
                index += consumed;
            }
            _ if ch.eq_ignore_ascii_case(&'n') => {
                let (count, consumed) = run_length(&chars[index..], 'n');
                pieces.push(Piece::Date(DatePart::Minute(count)));
                index += consumed;
            }
            ' ' => {
                push_literal(&mut pieces, ' ');
                index += 1;
            }
            _ => {
                push_literal(&mut pieces, ch);
                index += 1;
            }
        }
    }
    if quoted {
        return Err(FormatError::UnterminatedQuote);
    }
    raw_sections.push((condition, pieces));
    if raw_sections.len() > MAX_FORMAT_SECTIONS {
        return Err(FormatError::TooManySections);
    }
    if raw_sections.is_empty() {
        return Err(FormatError::EmptyCode);
    }
    let mut sections = Vec::with_capacity(raw_sections.len());
    for (condition, pieces) in raw_sections {
        let pieces = classify_minutes(&pieces)?;
        sections.push(Section { condition, pieces });
    }
    Ok(sections)
}

fn push_literal(pieces: &mut Vec<Piece>, ch: char) {
    match pieces.last_mut() {
        Some(Piece::Literal(text)) => text.push(ch),
        _ => pieces.push(Piece::Literal(ch.to_string())),
    }
}

fn run_length(chars: &[char], needle: char) -> (usize, usize) {
    let mut count = 1usize;
    while count < chars.len() && chars[count].eq_ignore_ascii_case(&needle) {
        count += 1;
    }
    (count, count)
}

fn matches_word(chars: &[char], word: &str) -> bool {
    let word_chars: Vec<char> = word.chars().collect();
    chars.len() >= word_chars.len()
        && chars
            .iter()
            .zip(word_chars.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn parse_ampm(chars: &[char]) -> Option<(AmPmStyle, usize)> {
    let exact = |word: &str| {
        let word_chars: Vec<char> = word.chars().collect();
        chars.len() >= word_chars.len() && chars[..word_chars.len()] == word_chars[..]
    };
    for (text, style) in [
        ("AM/PM", AmPmStyle::AmPm),
        ("am/pm", AmPmStyle::LowerAmPm),
        ("A/P", AmPmStyle::Ap),
        ("a/p", AmPmStyle::LowerAp),
    ] {
        if exact(text) {
            return Some((style, text.chars().count()));
        }
    }
    for (text, style) in [("AM/PM", AmPmStyle::AmPm), ("A/P", AmPmStyle::Ap)] {
        if matches_word(chars, text) {
            return Some((style, text.chars().count()));
        }
    }
    None
}

fn parse_exponent(chars: &[char]) -> Option<(Piece, usize)> {
    let sign = match chars.get(1) {
        Some('+') => ExpSign::Plus,
        Some('-') => ExpSign::Minus,
        _ => return None,
    };
    let mut count = 0usize;
    let mut index = 2usize;
    while let Some(ch) = chars.get(index) {
        match ch {
            '0' | '#' | '?' => {
                count += 1;
                index += 1;
            }
            _ => break,
        }
    }
    if count == 0 {
        return None;
    }
    Some((
        Piece::Exponent {
            sign,
            digits: count,
        },
        index,
    ))
}

fn parse_condition(content: &str) -> Result<Option<Condition>, FormatError> {
    let trimmed = content.trim();
    let (op, rest) = if let Some(rest) = trimmed.strip_prefix(">=") {
        (ConditionOp::GreaterEqual, rest)
    } else if let Some(rest) = trimmed.strip_prefix("<=") {
        (ConditionOp::LessEqual, rest)
    } else if let Some(rest) = trimmed.strip_prefix("<>") {
        (ConditionOp::NotEqual, rest)
    } else if let Some(rest) = trimmed.strip_prefix('>') {
        (ConditionOp::Greater, rest)
    } else if let Some(rest) = trimmed.strip_prefix('<') {
        (ConditionOp::Less, rest)
    } else if let Some(rest) = trimmed.strip_prefix('=') {
        (ConditionOp::Equal, rest)
    } else {
        // Colors, locale ids, elapsed units and other bracket metadata are not
        // conditions.
        return Ok(None);
    };
    let value = rest
        .trim()
        .parse::<f64>()
        .map_err(|_| FormatError::InvalidCondition)?;
    if !value.is_finite() {
        return Err(FormatError::InvalidCondition);
    }
    Ok(Some(Condition { op, value }))
}

fn parse_elapsed(content: &str) -> Option<ElapsedUnit> {
    let trimmed = content.trim();
    if trimmed.eq_ignore_ascii_case("h") || trimmed.eq_ignore_ascii_case("hh") {
        Some(ElapsedUnit::Hours)
    } else if trimmed.eq_ignore_ascii_case("m") || trimmed.eq_ignore_ascii_case("mm") {
        Some(ElapsedUnit::Minutes)
    } else if trimmed.eq_ignore_ascii_case("s") || trimmed.eq_ignore_ascii_case("ss") {
        Some(ElapsedUnit::Seconds)
    } else {
        None
    }
}

fn elapsed_width(content: &str) -> usize {
    content.trim().chars().count().max(1)
}

/// Parses `[$symbol-locale]` currency brackets.
///
/// Returns `None` for non-currency brackets and `Some(None)` for locale-only
/// identifiers such as `[$-409]`.
fn parse_currency_bracket(content: &str) -> Option<Option<char>> {
    let rest = content.strip_prefix('$')?;
    let symbol = rest.split('-').next().unwrap_or("");
    let mut chars = symbol.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(Some(ch)),
        _ => Some(None),
    }
}

fn classify_minutes(pieces: &[Piece]) -> Result<Vec<Piece>, FormatError> {
    fn is_minute(pieces: &[Piece], index: usize) -> bool {
        // `m`/`mm` immediately after an hour token, or immediately before a
        // second token, is a minute. Other `m` tokens are months.
        let previous = pieces[..index].iter().rev().find_map(|piece| match piece {
            Piece::Date(part) => Some(*part),
            Piece::Elapsed(_, unit) => match unit {
                ElapsedUnit::Hours => Some(DatePart::Hour(1)),
                ElapsedUnit::Minutes => Some(DatePart::Minute(1)),
                ElapsedUnit::Seconds => Some(DatePart::Second(1)),
            },
            _ => None,
        });
        if matches!(previous, Some(DatePart::Hour(_))) {
            return true;
        }
        let next = pieces[index + 1..].iter().find_map(|piece| match piece {
            Piece::Date(part) => Some(*part),
            Piece::Elapsed(_, unit) => match unit {
                ElapsedUnit::Hours => Some(DatePart::Hour(1)),
                ElapsedUnit::Minutes => Some(DatePart::Minute(1)),
                ElapsedUnit::Seconds => Some(DatePart::Second(1)),
            },
            _ => None,
        });
        matches!(next, Some(DatePart::Second(_)))
    }

    let mut result = Vec::with_capacity(pieces.len());
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Date(DatePart::Month(count)) if is_minute(pieces, index) => {
                result.push(Piece::Date(DatePart::Minute(*count)));
            }
            other => result.push(other.clone()),
        }
    }
    Ok(result)
}

pub(super) fn select_numeric_section(
    sections: &[Section],
    value: f64,
) -> Option<(&Section, f64, bool)> {
    let has_conditions = sections.iter().any(|section| section.condition.is_some());
    if has_conditions {
        if let Some(section) = sections.iter().find(|section| {
            section
                .condition
                .is_some_and(|condition| condition.matches(value))
        }) {
            return Some((section, value.abs(), false));
        }
        if let Some(section) = sections.iter().find(|section| section.condition.is_none()) {
            return Some((section, value.abs(), false));
        }
        return None;
    }
    match sections.len() {
        0 => None,
        1 => Some((&sections[0], value.abs(), value < 0.0)),
        2 => {
            if value < 0.0 {
                Some((&sections[1], value.abs(), false))
            } else {
                Some((&sections[0], value, false))
            }
        }
        _ => {
            if value > 0.0 {
                Some((&sections[0], value, false))
            } else if value < 0.0 {
                Some((&sections[1], value.abs(), false))
            } else {
                Some((&sections[2], 0.0, false))
            }
        }
    }
}
