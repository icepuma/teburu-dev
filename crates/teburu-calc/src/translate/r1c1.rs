//! Translate references at the VBA boundary. Preserve original spelling,
//! whitespace, string literals, table fields and worksheet qualifiers.

use teburu_core::{CellAddr, CellRef};
use teburu_formula::{ParseError, ParseErrorKind, TokenKind, lex, parse_formula};

/// Convert R1C1 cell references to A1 notation at the destination cell.
///
/// # Errors
/// Returns a parse error for invalid formulas or coordinates outside the grid.
pub fn from_r1c1(text: &str, origin: CellAddr) -> Result<String, ParseError> {
    let out = convert(text, origin, true)?;
    parse_formula(&out)?;
    Ok(out)
}

/// Convert A1 cell references to R1C1 notation at the source cell.
///
/// # Errors
/// Returns a parse error for invalid A1 formulas.
pub fn to_r1c1(text: &str, origin: CellAddr) -> Result<String, ParseError> {
    parse_formula(text)?;
    convert(text, origin, false)
}

fn convert(text: &str, origin: CellAddr, from: bool) -> Result<String, ParseError> {
    let tokens = lex(text)?;
    let mut out = String::new();
    let mut cursor = 0;
    for (i, t) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1).map(|t| &t.kind);
        let invalid = || {
            ParseError::new(
                ParseErrorKind::InvalidReference,
                "Invalid reference for this notation",
                t.span,
            )
        };
        if t.span.start < cursor {
            continue;
        }
        // Both endpoints of First:Last! are sheet names, even if they
        // also look like columns, rows or cell addresses.
        if matches!(next, Some(TokenKind::Bang))
            || matches!(next, Some(TokenKind::Colon))
                && tokens
                    .get(i + 3)
                    .is_some_and(|t| matches!(t.kind, TokenKind::Bang))
        {
            continue;
        }
        let mut end = t.span.end;
        let mut after = i + 1;
        if from
            && matches!(&t.kind,TokenKind::Identifier(s) if s.eq_ignore_ascii_case("r")||s.eq_ignore_ascii_case("c"))
            && let Some(part) = tokens.get(after)
            && matches!(part.kind, TokenKind::Bracket(_))
            && part.span.start == end
        {
            end = part.span.end;
            after += 1;
        }
        let endpoint = matches!(tokens.get(after).map(|t| &t.kind), Some(TokenKind::Colon))
            || i > 0 && matches!(tokens[i - 1].kind, TokenKind::Colon);
        if endpoint && let Some(replacement) = whole_axis(&text[t.span.start..end], origin, from) {
            out.push_str(&text[cursor..t.span.start]);
            out.push_str(&replacement.ok_or_else(invalid)?);
            cursor = end;
            continue;
        }
        if matches!(next, Some(TokenKind::LParen | TokenKind::Bracket(_))) {
            continue;
        }
        let replacement = match (&t.kind, from) {
            (TokenKind::R1C1(raw), true) => cell(raw, origin).ok_or_else(invalid)?.to_string(),
            (TokenKind::Identifier(raw), true) if raw.eq_ignore_ascii_case("rc") => {
                origin.to_string()
            }
            (TokenKind::CellRef(r), false) => format!(
                "R{}C{}",
                axis(r.row, r.row_abs, origin.row()),
                axis(r.col, r.col_abs, origin.col())
            ),
            (TokenKind::CellRef(_), true) => return Err(invalid()),
            _ => continue,
        };
        out.push_str(&text[cursor..t.span.start]);
        out.push_str(&replacement);
        cursor = t.span.end;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

fn whole_axis(raw: &str, origin: CellAddr, from: bool) -> Option<Option<String>> {
    use teburu_core::address::{column_from_letters, column_to_letters};
    if from {
        let prefix = raw.chars().next()?.to_ascii_uppercase();
        if !matches!(prefix, 'R' | 'C') || raw[1..].contains(['C', 'c']) {
            return None;
        }
        let base = if prefix == 'R' {
            origin.row()
        } else {
            origin.col()
        };
        let (n, absolute) = coordinate(&raw[1..], base)?;
        let part = if prefix == 'R' {
            (1..=teburu_core::MAX_ROWS)
                .contains(&n)
                .then(|| n.to_string())
        } else {
            column_to_letters(n).ok()
        };
        Some(part.map(|part| if absolute { format!("${part}") } else { part }))
    } else {
        let absolute = raw.starts_with('$');
        let part = raw.trim_start_matches('$');
        if let Ok(n) = part.parse::<u32>() {
            Some(Some(format!("R{}", axis(n, absolute, origin.row()))))
        } else {
            let col = column_from_letters(part).ok()?;
            Some(Some(format!("C{}", axis(col, absolute, origin.col()))))
        }
    }
}

fn axis(value: u32, absolute: bool, base: u32) -> String {
    if absolute {
        value.to_string()
    } else if value == base {
        String::new()
    } else {
        format!("[{}]", i64::from(value) - i64::from(base))
    }
}

fn coordinate(raw: &str, base: u32) -> Option<(u32, bool)> {
    if raw.is_empty() {
        Some((base, false))
    } else if let Some(delta) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        Some((base.checked_add_signed(delta.parse().ok()?)?, false))
    } else {
        Some((raw.parse().ok()?, true))
    }
}

fn cell(raw: &str, base: CellAddr) -> Option<CellRef> {
    let (row, col) = raw.get(1..)?.split_once(['c', 'C'])?;
    let (row, ra) = coordinate(row, base.row())?;
    let (col, ca) = coordinate(col, base.col())?;
    Some(CellRef::with_absolute(
        CellAddr::new(row, col).ok()?,
        ca,
        ra,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_d_sheet_names_are_not_axis_references() {
        let origin = CellAddr::new(1, 1).unwrap();
        for (a1, r1c1) in [
            ("=SUM(Jan:Mar!A1)", "=SUM(Jan:Mar!RC)"),
            ("=SUM(R:C!A:B)", "=SUM(R:C!C:C[1])"),
        ] {
            assert_eq!(to_r1c1(a1, origin).unwrap(), r1c1);
            assert_eq!(from_r1c1(r1c1, origin).unwrap(), a1);
        }
    }

    #[test]
    fn qualified_ranges_and_literals_round_trip() {
        let origin = CellAddr::new(4, 3).unwrap();
        let r1c1 = r#"=SUM('Q 1'!R1C[-2]:R[1]C2,RC,RC1,Table1[RC])&"RC""#;
        let a1 = r#"=SUM('Q 1'!A$1:$B5,C4,$A4,Table1[RC])&"RC""#;
        assert_eq!(from_r1c1(r1c1, origin).unwrap(), a1);
        assert_eq!(to_r1c1(a1, origin).unwrap(), r1c1);
        let columns = "=SUM(C[-2]:C[-1],R1:R[1])";
        let a1 = "=SUM(A:B,$1:5)";
        assert_eq!(from_r1c1(columns, origin).unwrap(), a1);
        assert_eq!(to_r1c1(a1, origin).unwrap(), columns);
        for bad in ["=R[-4]C", "=R1C16385", "=R0C1", "=R[2147483648]C", "=A1"] {
            assert!(from_r1c1(bad, origin).is_err(), "{bad}");
        }
    }
}
