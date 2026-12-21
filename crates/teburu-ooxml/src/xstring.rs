//! `_xHHHH_` character escapes in cell strings (`ST_Xstring`).
//!
//! Only escapes for characters that XML 1.0 can carry are recognized. Others,
//! such as `_x0001_`, stay literal in both directions because this crate does
//! not write those characters.

use std::borrow::Cow;

const ESCAPE_LEN: usize = 7;

/// Returns the character of an escape at the start of `bytes`.
fn escape_at(bytes: &[u8]) -> Option<char> {
    let [b'_', b'x', hex @ .., b'_'] = bytes.get(..ESCAPE_LEN)? else {
        return None;
    };
    let code = hex.iter().try_fold(0u32, |code, &digit| {
        Some(code * 16 + char::from(digit).to_digit(16)?)
    })?;
    char::from_u32(code).filter(
        |c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}'),
    )
}

/// Decodes the escapes in `text[from..]`.
pub(crate) fn decode(text: &mut String, from: usize) {
    if !text[from..].contains("_x") {
        return;
    }
    let source = text.split_off(from);
    let mut rest = source.as_str();
    while let Some(at) = rest.find("_x") {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        // An escape is ASCII, so both ends are character boundaries.
        let skip = if let Some(c) = escape_at(rest.as_bytes()) {
            text.push(c);
            ESCAPE_LEN
        } else {
            text.push('_');
            1
        };
        rest = &rest[skip..];
    }
    text.push_str(rest);
}

/// Escapes text that [`decode`] would otherwise change.
pub(crate) fn encode(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut done = 0;
    for (at, _) in text.match_indices("_x") {
        if escape_at(&text.as_bytes()[at..]).is_some() {
            out.push_str(&text[done..at]);
            out.push_str("_x005F_");
            done = at + 1;
        }
    }
    if done == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[done..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_short_combination_round_trips() {
        let tokens = ["_", "x", "_x", "0041", "005F", "0001", "_x0041_", "é", "\r"];
        let mut texts = vec![String::new()];
        for _ in 0..4 {
            let mut next = Vec::new();
            for text in &texts {
                for token in tokens {
                    next.push(format!("{text}{token}"));
                }
            }
            for text in &next {
                let mut decoded = format!("_x0041_{}", encode(text));
                decode(&mut decoded, ESCAPE_LEN);
                assert_eq!(decoded, format!("_x0041_{text}"));
            }
            texts = next;
        }
    }
}
