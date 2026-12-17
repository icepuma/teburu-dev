//! Token-based qualifier edits for local workbook changes.
use teburu_core::SheetName;
use teburu_formula::{ParseError, ParseErrorKind, TokenKind, lex};

/// Rename a local sheet qualifier or substitute `#REF!` on deletion.
/// Preserve string literals, formula spelling and external references.
///
/// # Errors
/// Returns an error before mutation on invalid tokens or 3D references.
pub fn rewrite_sheet_qualifier(
    text: &mut String,
    old: &str,
    new: Option<&SheetName>,
) -> Result<(), ParseError> {
    if !text.contains('!') {
        return Ok(());
    }
    let tokens = lex(text)?;
    let mut spans = Vec::new();
    for (i, t) in tokens.iter().enumerate().skip(1) {
        if !matches!(t.kind, TokenKind::Bang) {
            continue;
        }
        let before = &tokens[i - 1];
        if i >= 2 && matches!(tokens[i - 2].kind, TokenKind::Bracket(_)) {
            continue;
        }
        let name = match &before.kind {
            TokenKind::QuotedSheet(s) => s.as_str(),
            _ => &text[before.span.start..before.span.end],
        };
        if name.contains(':') || i >= 2 && matches!(tokens[i - 2].kind, TokenKind::Colon) {
            return Err(ParseError::new(
                ParseErrorKind::InvalidReference,
                "Cannot rewrite a 3D reference",
                before.span,
            ));
        }
        if name.eq_ignore_ascii_case(old) {
            spans.push(before.span.start..t.span.end);
        }
    }
    for span in spans.into_iter().rev() {
        let replacement = new.map_or_else(|| "#REF!".into(), |s| format!("{}!", s.formula_token()));
        text.replace_range(span, &replacement);
    }
    Ok(())
}
