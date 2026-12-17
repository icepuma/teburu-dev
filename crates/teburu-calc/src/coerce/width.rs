//! Shared width conversion for worksheet functions and VBA text searches.
// Index by U+FF61..U+FF9F. All characters in this table use three UTF-8 bytes.
const KANA: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜";

const VOICED: &str = "ガギグゲゴザジズゼゾダヂヅデドバビブベボ";

const SEMI_VOICED: &str = "パピプペポ";

/// Convert full-width Latin characters and kana to half width.
pub fn to_halfwidth(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '　' => out.push(' '),
            '！'..='～' => out.push(char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch)),
            'ヴ' => out.push_str("ｳﾞ"),
            '\u{3099}' => out.push('ﾞ'),
            '\u{309a}' => out.push('ﾟ'),
            '、'..='ヿ' => {
                let (base, mark) = if VOICED.contains(ch) {
                    (ch as u32 - 1, Some('ﾞ'))
                } else if SEMI_VOICED.contains(ch) {
                    (ch as u32 - 2, Some('ﾟ'))
                } else {
                    (ch as u32, None)
                };
                let half = char::from_u32(base)
                    .and_then(|c| KANA.find(c))
                    .and_then(|i| char::from_u32(0xff61 + (i / 3) as u32));
                out.push(half.unwrap_or(ch));
                out.extend(mark);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Convert half-width Latin characters and kana to full width.
pub fn to_fullwidth(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        out.push(match ch {
            ' ' => '　',
            '!'..='~' => char::from_u32(ch as u32 + 0xfee0).unwrap_or(ch),
            '｡'..='ﾟ' => {
                let base = KANA
                    .chars()
                    .nth((ch as u32 - 0xff61) as usize)
                    .unwrap_or(ch);
                let combined = match chars.peek() {
                    Some('ﾞ') if base == 'ウ' => Some('ヴ'),
                    Some('ﾞ') => char::from_u32(base as u32 + 1).filter(|&c| VOICED.contains(c)),
                    Some('ﾟ') => {
                        char::from_u32(base as u32 + 2).filter(|&c| SEMI_VOICED.contains(c))
                    }
                    _ => None,
                };
                if let Some(c) = combined {
                    chars.next();
                    c
                } else {
                    base
                }
            }
            _ => ch,
        });
    }
    out
}
