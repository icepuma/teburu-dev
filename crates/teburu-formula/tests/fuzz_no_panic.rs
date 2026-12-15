//! Deterministic pseudo-fuzz tests asserting the lexer, parser, printer, and
//! structured-reference parser never panic and preserve round-trip properties.

use teburu_formula::{Limits, lex, parse_formula, parse_structured_reference};

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            usize::try_from(self.next_u64() % (bound as u64)).unwrap_or(0)
        }
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

const FRAGMENTS: &[&str] = &[
    "=",
    "+",
    "-",
    "*",
    "/",
    "^",
    "&",
    "%",
    ":",
    ",",
    ";",
    "@",
    "#",
    "(",
    ")",
    "{",
    "}",
    "[",
    "]",
    "!",
    "<",
    ">",
    "<=",
    ">=",
    "<>",
    "=",
    "1",
    "42",
    ".5",
    "1e3",
    "1e9999",
    "\"a\"",
    "\"\"",
    "\"unterminated",
    "TRUE",
    "FALSE",
    "#N/A",
    "#DIV/0!",
    "#BOGUS",
    "A1",
    "$B$2",
    "XFD1048576",
    "XFE1",
    "Sheet1",
    "'Sheet 1'",
    "'Sheet''1'",
    "Table1",
    "[Col]",
    "[[#Headers],[Col]]",
    "[@Col]",
    "SUM",
    "IF",
    "LOG10",
    "R1C1",
    "RC1",
    "R[1]C[-2]",
    "名前",
    "_xlfn.XLOOKUP",
    "_xlpm.x",
    "'",
    "\"",
    "\\",
    "?",
    " ",
    "  ",
];

#[test]
fn fragment_fuzz_never_panics_and_roundtrips() {
    let mut rng = Rng::new(0x5eed_1234_abcd_ef01);
    let limits = Limits::default();
    for _ in 0..4000 {
        let parts = 1 + rng.below(14);
        let mut formula = String::new();
        for _ in 0..parts {
            formula.push_str(rng.choose::<&str>(FRAGMENTS));
        }
        if lex(&formula).is_ok() {
            // Lexer must not panic; parser returns Ok or a spanned error.
            let _ = lex(&formula);
        }
        match parse_formula(&formula) {
            Ok(parsed) => {
                let printed = parsed.to_string();
                let reparsed = parse_formula(&printed).unwrap_or_else(|error| {
                    panic!("printed formula {printed:?} from {formula:?} failed: {error}")
                });
                assert_eq!(
                    reparsed, parsed,
                    "roundtrip AST mismatch: input {formula:?} printed {printed:?}"
                );
                assert_eq!(reparsed.to_string(), printed);
            }
            Err(error) => {
                assert!(error.span.start <= error.span.end);
                let _ = error.code();
            }
        }
    }
    let _ = limits;
}

#[test]
fn arbitrary_character_fuzz_never_panics() {
    let alphabet: Vec<char> = "=+-*/^&%:,;@#(){}[]!<>\"'\\?._$ A1β名\n\t"
        .chars()
        .collect();
    let mut rng = Rng::new(0xdead_beef_0bad_f00d);
    for _ in 0..3000 {
        let len = rng.below(40);
        let mut text = String::new();
        for _ in 0..len {
            text.push(*rng.choose(&alphabet));
        }
        let _ = lex(&text);
        if let Ok(parsed) = parse_formula(&text) {
            let printed = parsed.to_string();
            let reparsed = parse_formula(&printed)
                .unwrap_or_else(|error| panic!("{text:?} -> {printed:?}: {error}"));
            assert_eq!(reparsed, parsed, "input {text:?}");
            assert_eq!(reparsed.to_string(), printed);
        }
    }
}

#[test]
fn structured_reference_fuzz_never_panics_and_roundtrips() {
    let alphabet: Vec<char> = "[]#@',: ABCDabc012_!'.\t".chars().collect();
    let mut rng = Rng::new(0x1234_5678_9abc_def0);
    for _ in 0..3000 {
        let len = rng.below(30);
        let mut text = String::new();
        for _ in 0..len {
            text.push(*rng.choose(&alphabet));
        }
        match parse_structured_reference(&text) {
            Ok(reference) => {
                let printed = reference.to_formula_text();
                let reparsed = parse_structured_reference(&printed)
                    .unwrap_or_else(|error| panic!("{text:?} printed {printed:?} failed: {error}"));
                assert_eq!(reparsed, reference, "input {text:?} printed {printed:?}");
                assert_eq!(reparsed.to_formula_text(), printed);
            }
            Err(error) => {
                assert!(error.span.start <= error.span.end);
            }
        }
    }
}
