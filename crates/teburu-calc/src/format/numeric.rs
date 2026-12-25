//! Render fixed, scientific and fractional number formats.

use super::{DigitKind, ExpSign, FormatError, Locale, Piece, Section};

struct NumericPattern {
    integer: Vec<DigitKind>,
    fraction: Vec<DigitKind>,
    grouping: bool,
    scale_commas: usize,
    percents: usize,
    exponent: Option<(ExpSign, usize, usize)>,
    fraction_slash: Option<usize>,
}

fn analyze_numeric(pieces: &[Piece]) -> NumericPattern {
    let mut pattern = NumericPattern {
        integer: Vec::new(),
        fraction: Vec::new(),
        grouping: false,
        scale_commas: 0,
        percents: 0,
        exponent: None,
        fraction_slash: None,
    };
    let mut seen_decimal = false;
    let mut seen_exponent = false;
    let mut seen_integer_digit = false;
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Digit(kind) => {
                if seen_exponent {
                    continue;
                }
                if seen_decimal {
                    pattern.fraction.push(*kind);
                } else {
                    pattern.integer.push(*kind);
                    seen_integer_digit = true;
                }
            }
            Piece::Decimal => seen_decimal = true,
            Piece::Comma => {
                if seen_decimal {
                    // Commas after the decimal placeholders are always scaling
                    // commas (`#,##0.0,,`).
                    pattern.scale_commas += 1;
                    continue;
                }
                let later_integer_digit = pieces[index + 1..]
                    .iter()
                    .take_while(|piece| {
                        !matches!(
                            piece,
                            Piece::Decimal | Piece::Exponent { .. } | Piece::Slash
                        )
                    })
                    .any(|piece| matches!(piece, Piece::Digit(_)));
                if seen_integer_digit && later_integer_digit {
                    pattern.grouping = true;
                } else {
                    pattern.scale_commas += 1;
                }
            }
            Piece::Percent => pattern.percents += 1,
            Piece::Slash => pattern.fraction_slash = Some(index),
            Piece::Exponent { sign, digits } => {
                pattern.exponent = Some((*sign, *digits, index));
                seen_exponent = true;
            }
            _ => {}
        }
    }
    pattern
}

pub(super) fn render_number(
    section: &Section,
    magnitude: f64,
    auto_sign: bool,
    locale: &Locale,
) -> Result<String, FormatError> {
    let pattern = analyze_numeric(&section.pieces);
    if pattern.fraction_slash.is_some() {
        return render_fraction(section, magnitude, &pattern, locale);
    }
    let mut magnitude = magnitude;
    for _ in 0..pattern.scale_commas {
        magnitude /= 1000.0;
    }
    for _ in 0..pattern.percents {
        magnitude *= 100.0;
    }
    if !magnitude.is_finite() {
        return Err(FormatError::NonFinite);
    }
    if let Some((sign, digits, _index)) = pattern.exponent {
        return render_scientific(
            section, magnitude, auto_sign, locale, &pattern, sign, digits,
        );
    }
    let core = format_fixed_core(magnitude, &pattern.integer, &pattern.fraction, locale);
    Ok(emit_numeric(section, &core, auto_sign, locale, &pattern))
}

struct FixedCore {
    sign: &'static str,
    integer: String,
    fraction: String,
    has_decimal: bool,
    exponent: Option<String>,
}

fn format_fixed_core(
    magnitude: f64,
    integer_placeholders: &[DigitKind],
    fraction_placeholders: &[DigitKind],
    locale: &Locale,
) -> FixedCore {
    let decimals = fraction_placeholders.len();
    let magnitude = round_for_display(magnitude, decimals);
    let fixed = format!("{magnitude:.decimals$}");
    let (integer_raw, fraction_raw) = match fixed.split_once('.') {
        Some((left, right)) => (left.to_owned(), right.to_owned()),
        None => (fixed, String::new()),
    };
    let mut integer = integer_raw.clone();
    let required_integer = integer_placeholders
        .iter()
        .filter(|kind| **kind == DigitKind::Zero)
        .count();
    let min_integer_digits = required_integer.max(if integer_placeholders.is_empty() {
        if magnitude >= 1.0 { 1 } else { 0 }
    } else {
        0
    });
    while integer.len() < min_integer_digits {
        integer.insert(0, '0');
    }
    // Trim integer leading zeros when no `0` placeholders require them.
    if required_integer == 0 && !integer_placeholders.is_empty() {
        while integer.len() > 1 && integer.starts_with('0') {
            integer.remove(0);
        }
        if integer == "0"
            && integer_placeholders
                .iter()
                .all(|kind| *kind != DigitKind::Question)
        {
            integer.clear();
        }
    }
    if integer.is_empty() && magnitude >= 1.0 {
        integer.push('0');
    }
    let (fraction, has_decimal) = format_fraction(decimals, &fraction_raw, fraction_placeholders);
    let _ = locale;
    FixedCore {
        sign: "",
        integer,
        fraction,
        has_decimal: has_decimal || !fraction_placeholders.is_empty(),
        exponent: None,
    }
}

fn round_for_display(magnitude: f64, decimals: usize) -> f64 {
    // Excel displays at most 15 significant digits. Parse a 15-significant-digit
    // scientific rendering first so decimal ties such as 2.675 are rounded as
    // the decimal literal the user sees, not the exact binary approximation.
    let cleaned = format!("{magnitude:.14e}")
        .parse::<f64>()
        .unwrap_or(magnitude);
    if cleaned == 0.0 || !cleaned.is_finite() {
        return 0.0;
    }
    let decimals = decimals.min(308);
    let factor = 10f64.powi(i32::try_from(decimals).unwrap_or(308));
    let scaled = cleaned * factor;
    if factor.is_finite() && scaled.is_finite() && scaled.abs() < 1e15 {
        let epsilon = scaled.abs().max(1.0) * 1e-12;
        ((scaled + 0.5 + epsilon).floor()) / factor
    } else {
        cleaned
    }
}

fn format_fraction(
    decimals: usize,
    fraction_raw: &str,
    placeholders: &[DigitKind],
) -> (String, bool) {
    if decimals == 0 {
        return (String::new(), false);
    }
    let mut digits: Vec<char> = fraction_raw.chars().collect();
    digits.resize(decimals, '0');
    let mut required = false;
    for (index, kind) in placeholders.iter().enumerate().rev() {
        let Some(digit) = digits.get(index).copied() else {
            continue;
        };
        match kind {
            DigitKind::Zero => {
                required = true;
                break;
            }
            DigitKind::Hash | DigitKind::Question => {
                if digit == '0' {
                    if let Some(slot) = digits.get_mut(index) {
                        *slot = if *kind == DigitKind::Question {
                            ' '
                        } else {
                            '\0'
                        };
                    }
                } else {
                    break;
                }
            }
        }
    }
    if required {
        // Keep required trailing zeros, but optional placeholders after a
        // required zero still trim.
        let last_required = placeholders
            .iter()
            .rposition(|kind| *kind == DigitKind::Zero)
            .unwrap_or(0);
        for (index, kind) in placeholders.iter().enumerate() {
            if index > last_required
                && *kind != DigitKind::Zero
                && digits.get(index) == Some(&'0')
                && let Some(slot) = digits.get_mut(index)
            {
                *slot = if *kind == DigitKind::Question {
                    ' '
                } else {
                    '\0'
                };
            }
        }
    }
    while digits.last() == Some(&'\0') {
        digits.pop();
    }
    while digits.len() > decimals {
        digits.pop();
    }
    let text: String = digits
        .iter()
        .map(|ch| if *ch == '\0' { ' ' } else { *ch })
        .collect();
    (text, true)
}

fn group_integer(integer: &str, separator: char) -> String {
    if integer.len() <= 3 {
        return integer.to_owned();
    }
    let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
    let first = integer.len() % 3;
    for (index, ch) in integer.chars().enumerate() {
        if index > 0 && (index == first || (index > first && (index - first).is_multiple_of(3))) {
            grouped.push(separator);
        }
        grouped.push(ch);
    }
    grouped
}

fn emit_numeric(
    section: &Section,
    core: &FixedCore,
    auto_sign: bool,
    locale: &Locale,
    pattern: &NumericPattern,
) -> String {
    let mut result = String::new();
    if auto_sign && core.sign.is_empty() {
        result.push('-');
    }
    result.push_str(core.sign);
    let integer = if pattern.grouping {
        locale.grouping_separator().map_or_else(
            || core.integer.clone(),
            |separator| group_integer(&core.integer, separator),
        )
    } else {
        core.integer.clone()
    };
    let mut wrote_integer = false;
    let mut wrote_fraction = false;
    let mut wrote_exponent = false;
    for piece in &section.pieces {
        match piece {
            Piece::Digit(_) | Piece::Comma => {
                if !wrote_integer && pattern.fraction_slash.is_none() {
                    result.push_str(&integer);
                    wrote_integer = true;
                }
            }
            Piece::Decimal => {
                if core.has_decimal && !wrote_fraction {
                    result.push(locale.decimal_separator());
                    wrote_fraction = true;
                    if !core.fraction.is_empty() {
                        result.push_str(&core.fraction);
                    }
                }
            }
            Piece::Percent => result.push('%'),
            Piece::Literal(text) => result.push_str(text),
            Piece::General => {
                // `General` mixed with other tokens is unusual; use the raw
                // integer/fraction representation already computed.
                if !wrote_integer {
                    result.push_str(&integer);
                    wrote_integer = true;
                }
                if core.has_decimal && !core.fraction.is_empty() {
                    result.push(locale.decimal_separator());
                    result.push_str(&core.fraction);
                }
            }
            Piece::Exponent { .. } => {
                if let Some(exponent) = &core.exponent
                    && !wrote_exponent
                {
                    result.push_str(exponent);
                    wrote_exponent = true;
                }
            }
            Piece::Date(..) | Piece::Elapsed(..) | Piece::AmPm(_) | Piece::At => {}
            Piece::Slash => result.push('/'),
        }
    }
    let has_numeric_pattern = !pattern.integer.is_empty() || !pattern.fraction.is_empty();
    if !wrote_integer && has_numeric_pattern {
        result.insert_str(0, &integer);
    }
    if core.has_decimal && !wrote_fraction && has_numeric_pattern {
        result.push(locale.decimal_separator());
        if !core.fraction.is_empty() {
            result.push_str(&core.fraction);
        }
    }
    result
}

fn render_scientific(
    section: &Section,
    magnitude: f64,
    auto_sign: bool,
    locale: &Locale,
    pattern: &NumericPattern,
    sign: ExpSign,
    digits: usize,
) -> Result<String, FormatError> {
    let decimals = pattern.fraction.len();
    let (mantissa, mut exponent) = if magnitude == 0.0 {
        (0.0, 0i32)
    } else {
        let scientific = format!("{magnitude:.14e}");
        let (mantissa_str, exp_str) = scientific.split_once('e').ok_or(FormatError::NonFinite)?;
        let mut exponent = exp_str.parse::<i32>().map_err(|_| FormatError::NonFinite)?;
        let raw_mantissa = mantissa_str
            .parse::<f64>()
            .map_err(|_| FormatError::NonFinite)?;
        let mut mantissa = round_for_display(raw_mantissa, decimals);
        if mantissa >= 10.0 {
            exponent += 1;
            mantissa /= 10.0;
        }
        (mantissa, exponent)
    };
    if !mantissa.is_finite() {
        return Err(FormatError::NonFinite);
    }
    if exponent == i32::MIN {
        exponent = 0;
    }
    let core = format_fixed_core(mantissa, &pattern.integer, &pattern.fraction, locale);
    let mut exponent_text = String::from("E");
    if exponent < 0 {
        exponent_text.push('-');
    } else if matches!(sign, ExpSign::Plus) {
        exponent_text.push('+');
    }
    let exponent_digits = exponent.unsigned_abs().to_string();
    for _ in 0..digits.saturating_sub(exponent_digits.len()) {
        exponent_text.push('0');
    }
    exponent_text.push_str(&exponent_digits);
    let core = FixedCore {
        exponent: Some(exponent_text),
        ..core
    };
    Ok(emit_numeric(section, &core, auto_sign, locale, pattern))
}

fn render_fraction(
    section: &Section,
    magnitude: f64,
    pattern: &NumericPattern,
    locale: &Locale,
) -> Result<String, FormatError> {
    let slash = pattern.fraction_slash.ok_or(FormatError::InvalidFraction)?;
    let pieces = &section.pieces;
    let mut first_digit = None;
    for (index, piece) in pieces.iter().enumerate().take(slash) {
        if matches!(piece, Piece::Digit(_)) {
            first_digit = Some(index);
            break;
        }
    }
    let Some(first_digit) = first_digit else {
        return Err(FormatError::InvalidFraction);
    };
    // A space between the leading digit placeholders and the slash separates a
    // whole-number part from the numerator.
    let mut whole_end = None;
    for (index, piece) in pieces.iter().enumerate().take(slash).skip(first_digit) {
        if matches!(piece, Piece::Literal(text) if text.contains(' ')) {
            whole_end = Some(index);
            break;
        }
    }
    let (whole_range, numerator_range) = match whole_end {
        Some(index) => (Some((first_digit, index)), (index + 1, slash)),
        None => (None, (first_digit, slash)),
    };
    let whole_placeholders: Vec<DigitKind> = whole_range
        .map(|(start, end)| {
            pieces[start..end]
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Digit(kind) => Some(*kind),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let numerator_placeholders: Vec<DigitKind> = pieces[numerator_range.0..numerator_range.1]
        .iter()
        .filter_map(|piece| match piece {
            Piece::Digit(kind) => Some(*kind),
            _ => None,
        })
        .collect();
    let denominator_placeholders: Vec<DigitKind> = pieces[slash + 1..]
        .iter()
        .filter_map(|piece| match piece {
            Piece::Digit(kind) => Some(*kind),
            _ => None,
        })
        .collect();
    let fixed_denominator: Option<i64> = pieces[slash + 1..]
        .iter()
        .find_map(|piece| match piece {
            Piece::Literal(text) => text.trim().parse::<i64>().ok(),
            _ => None,
        })
        .filter(|value| *value > 0);
    if denominator_placeholders.is_empty() && fixed_denominator.is_none() {
        return Err(FormatError::InvalidFraction);
    }
    let whole_value = magnitude.trunc();
    let fraction_value = magnitude - whole_value;
    let (numerator, denominator) = best_fraction(
        fraction_value,
        denominator_placeholders.len(),
        fixed_denominator,
    );
    let whole = if whole_range.is_some() {
        format_fixed_core(whole_value, &whole_placeholders, &[], locale).integer
    } else {
        String::new()
    };
    let numerator_text = pad_digits(numerator, &numerator_placeholders, true);
    let denominator_text = if let Some(fixed) = fixed_denominator {
        fixed.to_string()
    } else {
        pad_digits(denominator, &denominator_placeholders, false)
    };
    let skip_fraction = numerator == 0 && whole_range.is_some();
    let mut result = String::new();
    let mut wrote_whole = whole_range.is_none();
    let mut wrote_numerator = false;
    let mut wrote_denominator = false;
    for (index, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Digit(_) => {
                if !wrote_whole
                    && whole_range.is_some_and(|(start, end)| index >= start && index < end)
                {
                    result.push_str(&whole);
                    wrote_whole = true;
                } else if skip_fraction {
                    // Omit a zero numerator in `# ?/?` patterns.
                } else if !wrote_numerator
                    && index >= numerator_range.0
                    && index < numerator_range.1
                {
                    result.push_str(&numerator_text);
                    wrote_numerator = true;
                } else if !wrote_denominator && index > slash && fixed_denominator.is_none() {
                    result.push_str(&denominator_text);
                    wrote_denominator = true;
                }
            }
            Piece::Slash => {
                if skip_fraction {
                    continue;
                }
                if !wrote_numerator {
                    result.push_str(&numerator_text);
                    wrote_numerator = true;
                }
                result.push('/');
            }
            Piece::Literal(text) => {
                if skip_fraction && whole_end.is_some_and(|position| index >= position) {
                    continue;
                }
                result.push_str(text);
            }
            Piece::Percent => result.push('%'),
            Piece::Decimal => result.push(locale.decimal_separator()),
            Piece::Comma
            | Piece::General
            | Piece::At
            | Piece::Exponent { .. }
            | Piece::Date(..)
            | Piece::Elapsed(..)
            | Piece::AmPm(_) => {}
        }
    }
    if fixed_denominator.is_some() && !wrote_denominator {
        // The literal denominator was emitted as part of the literal text.
    }
    Ok(result.trim_end().to_owned())
}

fn pad_digits(value: i64, placeholders: &[DigitKind], right_align: bool) -> String {
    let digits = value.abs().to_string();
    let width = placeholders.len().max(digits.len());
    let mut text = digits;
    if text.len() < width {
        let pad = " ".repeat(width - text.len());
        if right_align {
            text = format!("{pad}{text}");
        } else {
            text.push_str(&pad);
        }
    }
    text
}

pub(super) fn best_fraction(fraction: f64, max_digits: usize, fixed: Option<i64>) -> (i64, i64) {
    if let Some(denominator) = fixed {
        let numerator = (fraction * denominator as f64).round() as i64;
        return (numerator, denominator);
    }
    let limit = (10i64.pow(u32::try_from(max_digits.clamp(1, 6)).unwrap_or(6)) - 1).max(1);
    if fraction <= 0.0 {
        return (0, 1);
    }
    if fraction >= 1.0 {
        return (1, 1);
    }
    // Continued-fraction convergents and final semiconvergent find the best
    // rational approximation with denominator <= `limit` in O(log limit) steps.
    let (mut p0, mut q0) = (0i64, 1i64);
    let (mut p1, mut q1) = (1i64, 0i64);
    let mut x = fraction;
    let mut best = (0i64, 1i64);
    let mut found = false;
    for _ in 0..64 {
        let a_f64 = x.floor();
        if !a_f64.is_finite() || a_f64 < 0.0 {
            break;
        }
        let max_k = if q1 == 0 { i64::MAX } else { (limit - q0) / q1 };
        if a_f64 > max_k as f64 {
            let k = max_k.max(0);
            let cand1 = (p1, q1);
            let cand2 = (k * p1 + p0, k * q1 + q0);
            best = closer_fraction(fraction, cand1, cand2);
            found = true;
            break;
        }
        let a = a_f64 as i64;
        let p2 = a * p1 + p0;
        let q2 = a * q1 + q0;
        p0 = p1;
        q0 = q1;
        p1 = p2;
        q1 = q2;
        let rem = x - a_f64;
        if rem <= 1e-15 {
            break;
        }
        x = 1.0 / rem;
    }
    if !found {
        best = (p1, q1);
    }
    if best.1 == 0 {
        return (0, 1);
    }
    let divisor = gcd_i64(best.0.abs(), best.1);
    if divisor > 1 {
        (best.0 / divisor, best.1 / divisor)
    } else {
        best
    }
}

fn closer_fraction(target: f64, first: (i64, i64), second: (i64, i64)) -> (i64, i64) {
    if first.1 == 0 {
        return second;
    }
    if second.1 == 0 {
        return first;
    }
    let err1 = (target - first.0 as f64 / first.1 as f64).abs();
    let err2 = (target - second.0 as f64 / second.1 as f64).abs();
    if err2 < err1 - 1e-15 { second } else { first }
}

fn gcd_i64(left: i64, right: i64) -> i64 {
    let mut left = left.abs();
    let mut right = right.abs();
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left.max(1)
}
