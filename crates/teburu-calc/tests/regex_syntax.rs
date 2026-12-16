//! Regex grammar boundaries for text functions.
use teburu_calc::regex::{Regex, RegexError};

#[test]
fn escapes_match_the_same_characters_in_classes_and_atoms() {
    for (escape, yes, no) in [
        (r"\d", "5", "a"),
        (r"\D", "a", "5"),
        (r"\w", "_", "!"),
        (r"\W", "!", "a"),
        (r"\s", "\n", "x"),
        (r"\S", "x", " "),
        (r"\t", "\t", "t"),
        (r"\r", "\r", "r"),
        (r"\n", "\n", "n"),
        (r"\v", "\u{b}", "v"),
        (r"\f", "\u{c}", "f"),
        (r"\0", "\0", "0"),
        (r"\x41", "A", "a"),
        (r"\u03bb", "λ", "L"),
        (r"\.", ".", "x"),
    ] {
        for pattern in [format!(r"\A{escape}\z"), format!(r"^[{escape}]$")] {
            let regex = Regex::new(&pattern, false).unwrap();
            assert_eq!(regex.source(), pattern);
            assert!(!regex.is_case_insensitive());
            assert!(regex.is_match(yes).unwrap(), "{pattern}");
            assert!(!regex.is_match(no).unwrap(), "{pattern}");
        }
    }
}

#[test]
fn malformed_patterns_return_syntax_errors() {
    for pattern in [
        "\\",
        r"\x",
        r"\u002",
        r"\xZZ",
        r"\uD800",
        r"[\uD800]",
        r"[a-\d]",
        r"[z-a]",
        r"[a\",
        r"[a",
        r"a{2,1}",
        r"a{1,2",
        r"a{",
        r"a{2x",
        r"*a",
        r"(",
        r")",
    ] {
        assert!(
            matches!(Regex::new(pattern, false), Err(RegexError::Syntax(_))),
            "{pattern}"
        );
    }
}

#[test]
fn bounded_and_open_repetition_respect_word_boundaries() {
    for (pattern, yes, no) in [
        (r"\A\w{2,3}\Z", "cat", "four"),
        (r"^\w{2,}$", "four", "a"),
        (r"\ba\Bb\b", "ab", "a b"),
        (r"^[\b]$", "\u{8}", "b"),
    ] {
        let regex = Regex::new(pattern, true).unwrap();
        assert!(regex.is_match(yes).unwrap(), "{pattern}");
        assert!(!regex.is_match(no).unwrap(), "{pattern}");
    }
}
