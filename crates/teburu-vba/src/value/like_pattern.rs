use super::{LikeToken, OptionCompare, Value, ValueError, error_number};

fn compile_like_pattern(pattern: &str, fold: bool) -> Result<Vec<LikeToken>, ValueError> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        let normalized = if fold { fold_char(ch) } else { ch };
        match normalized {
            '?' => {
                tokens.push(LikeToken::AnyOne);
                index += 1;
            }
            '*' => {
                if !matches!(tokens.last(), Some(LikeToken::AnySeq)) {
                    tokens.push(LikeToken::AnySeq);
                }
                index += 1;
            }
            '#' => {
                tokens.push(LikeToken::Digit);
                index += 1;
            }
            '[' => {
                index += 1;
                let mut negated = false;
                if index < chars.len() && (chars[index] == '!' || chars[index] == '^') {
                    negated = true;
                    index += 1;
                }
                let mut ranges = Vec::new();
                let mut closed = false;
                while index < chars.len() {
                    if chars[index] == ']' {
                        closed = true;
                        index += 1;
                        break;
                    }
                    let start = if fold {
                        fold_char(chars[index])
                    } else {
                        chars[index]
                    };
                    index += 1;
                    if index + 1 < chars.len() && chars[index] == '-' && chars[index + 1] != ']' {
                        index += 1;
                        let end = if fold {
                            fold_char(chars[index])
                        } else {
                            chars[index]
                        };
                        index += 1;
                        ranges.push((start, end));
                    } else {
                        ranges.push((start, start));
                    }
                }
                if !closed {
                    return Err(ValueError::invalid_pattern(
                        "unterminated character class in Like pattern",
                    ));
                }
                tokens.push(LikeToken::Class { negated, ranges });
            }
            other => {
                tokens.push(LikeToken::Literal(other));
                index += 1;
            }
        }
    }
    Ok(tokens)
}

fn fold_char(ch: char) -> char {
    ch.to_lowercase().next().unwrap_or(ch)
}

impl LikeToken {
    pub(super) fn accepts(&self, c: char) -> bool {
        match self {
            Self::AnySeq | Self::AnyOne => true,
            Self::Digit => c.is_ascii_digit(),
            Self::Literal(ch) => c == *ch,
            Self::Class { negated, ranges } => {
                ranges.iter().any(|&(start, end)| {
                    if start <= end {
                        (start..=end).contains(&c)
                    } else {
                        c >= start || c <= end
                    }
                }) != *negated
            }
        }
    }
}

fn like_match_tokens(text: &str, tokens: &[LikeToken], fold: bool) -> bool {
    let chars = text.chars().map(|ch| if fold { fold_char(ch) } else { ch });
    if !tokens.iter().any(|t| matches!(t, LikeToken::AnySeq)) {
        return text.chars().count() == tokens.len()
            && tokens.iter().zip(chars).all(|(t, c)| t.accepts(c));
    }
    // Each pattern prefix needs only the previous row and the current left cell.
    let mut matched = vec![false; tokens.len() + 1];
    matched[0] = true;
    // The compiler collapses adjacent stars.
    matched[1] = matches!(tokens.first(), Some(LikeToken::AnySeq));
    for c in chars {
        let mut diagonal = std::mem::take(&mut matched[0]);
        for (j, token) in tokens.iter().enumerate() {
            let above = matched[j + 1];
            matched[j + 1] = if matches!(token, LikeToken::AnySeq) {
                matched[j] || above
            } else {
                diagonal && token.accepts(c)
            };
            diagonal = above;
        }
    }
    matched[tokens.len()]
}

pub(super) fn like_values(
    left: &Value,
    right: &Value,
    compare: OptionCompare,
) -> Result<Value, ValueError> {
    if matches!(left, Value::Null) || matches!(right, Value::Null) {
        return Ok(Value::Null);
    }
    let text = left.to_vba_string()?;
    let pattern = right.to_vba_string()?;
    let fold = matches!(compare, OptionCompare::Text | OptionCompare::Database);
    if pattern.len() > 65_536
        || (pattern.contains('*') && text.len().saturating_mul(pattern.len()) > 16 * 1024 * 1024)
    {
        return Err(ValueError::new(
            error_number::OUT_OF_MEMORY,
            "Like comparison budget exceeded",
        ));
    }
    let tokens = compile_like_pattern(&pattern, fold)?;
    Ok(Value::Bool(like_match_tokens(&text, &tokens, fold)))
}
