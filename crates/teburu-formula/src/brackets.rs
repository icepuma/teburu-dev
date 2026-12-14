//! Small bracket-group scanning helper shared by the lexer and structured
//! reference parser.

/// Scans a balanced `[` ... `]` group starting at byte offset `start`.
///
/// Nested brackets increase the depth. An apostrophe escapes the following
/// character inside a group so escaped `']'` sequences do not close the group.
/// Returns the byte index one past the matching `]`, or `None` if the group is
/// unterminated.
pub(crate) fn scan_bracket_end(source: &str, start: usize) -> Option<usize> {
    if !source.get(start..)?.starts_with('[') {
        return None;
    }
    let mut depth = 1usize;
    let mut pos = start + 1;
    while pos < source.len() {
        let ch = source.get(pos..)?.chars().next()?;
        let next = pos + ch.len_utf8();
        if ch == '\'' {
            // Escape the next character; keep scanning after it.
            if next >= source.len() {
                return None;
            }
            let escaped = source.get(next..)?.chars().next()?;
            pos = next + escaped.len_utf8();
            continue;
        }
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(next);
                }
            }
            _ => {}
        }
        pos = next;
    }
    None
}
