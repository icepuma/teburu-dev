//! Bounded in-house regular-expression engine for the `REGEX*` functions.
//!
//! See `docs/adr/0023-regex-engine-fit.md` for the engine-fit decision. The
//! supported dialect is a deterministic subset of common regular-expression
//! syntax:
//!
//! * literals, `.` (any character except `\n`/`\r`), escaped metacharacters,
//!   `\n`, `\r`, `\t`, `\f`, `\v`, `\0`, `\xHH`, `\uHHHH`;
//! * character classes `[...]` / `[^...]` with ranges and escapes
//!   `\d`, `\D`, `\w`, `\W`, `\s`, `\S` (Unicode-aware predicates);
//! * anchors `^`, `$`, `\A`, `\z`, and word boundaries `\b`, `\B`;
//! * groups `(...)` (capturing) and `(?:...)` (non-capturing), alternation
//!   `|`, backreferences `\1`..`\9`;
//! * greedy and lazy quantifiers `*`, `+`, `?`, `{m}`, `{m,}`, `{m,n}`.
//!
//! Not supported (rejected with a syntax error): look-around, atomic/possessive
//! quantifiers, inline flags, named capture groups, conditionals, and `\Q`
//! quoting. Matching uses a bounded recursive backtracking VM with per-call
//! step, recursion-depth, pattern-size, and input-size caps. Exhausting a cap
//! returns a typed [`RegexError`] instead of hanging; there is no exponential
//! work beyond the deterministic step budget.
//!
//! Matching operates on Unicode scalar values (`char`). Case-insensitive mode
//! uses simple Unicode lowercase comparison; ranges in case-insensitive mode
//! use ASCII case folding. This scope is intentionally documented and tracked
//! in `docs/functions/PARITY-NOTES.md` (`REGEX-*`).

use std::fmt;

/// Maximum pattern length in Unicode scalar values.
pub const REGEX_MAX_PATTERN_CHARS: usize = 4_096;
/// Maximum input text length in Unicode scalar values.
pub const REGEX_MAX_INPUT_CHARS: usize = 32_767;
/// Maximum backtracking VM steps per public match call.
pub const REGEX_MAX_STEPS: u64 = 200_000;
/// Maximum recursion depth inside the VM/parser.
pub const REGEX_MAX_DEPTH: usize = 512;
/// Maximum number of capturing groups.
pub const REGEX_MAX_GROUPS: usize = 64;
/// Maximum number of compiled instructions.
pub const REGEX_MAX_INSTRUCTIONS: usize = 20_000;
/// Maximum bounded repetition count.
pub const REGEX_MAX_REPEAT: u32 = 1_000;

/// Typed regex compilation or execution error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegexError {
    /// Pattern syntax is invalid.
    Syntax(String),
    /// Input text exceeds [`REGEX_MAX_INPUT_CHARS`].
    InputTooLong {
        /// Actual length in characters.
        length: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Pattern exceeds [`REGEX_MAX_PATTERN_CHARS`].
    PatternTooLong {
        /// Actual length in characters.
        length: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Pattern nesting/groups/instructions exceed bounded compilation limits.
    PatternTooComplex {
        /// Configured cap.
        limit: usize,
    },
    /// Backtracking step budget was exhausted (for example a ReDoS pattern).
    LimitExceeded {
        /// Step limit reached.
        limit: u64,
    },
}

impl fmt::Display for RegexError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(message) => write!(formatter, "invalid regular expression: {message}"),
            Self::InputTooLong { length, limit } => {
                write!(
                    formatter,
                    "regex input length {length} exceeds limit {limit}"
                )
            }
            Self::PatternTooLong { length, limit } => {
                write!(
                    formatter,
                    "regex pattern length {length} exceeds limit {limit}"
                )
            }
            Self::PatternTooComplex { limit } => {
                write!(formatter, "regex pattern complexity exceeds limit {limit}")
            }
            Self::LimitExceeded { limit } => {
                write!(
                    formatter,
                    "regex backtracking budget exhausted (limit {limit})"
                )
            }
        }
    }
}

impl std::error::Error for RegexError {}

/// One successful match with character-index spans.
///
/// `groups[0]` is always the whole match; capturing groups follow in opening
/// parenthesis order. Spans are zero-based Unicode scalar indices into the
/// input text (`[start, end)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexMatch {
    /// Start character index of the whole match.
    pub start: usize,
    /// End character index (exclusive) of the whole match.
    pub end: usize,
    /// Capturing-group spans (`groups[0]` is the whole match).
    pub groups: Vec<Option<(usize, usize)>>,
}

impl RegexMatch {
    /// Returns the matched text slice for group `index`.
    #[must_use]
    pub fn group_text(&self, chars: &[char], index: usize) -> Option<String> {
        let (start, end) = self.groups.get(index).copied().flatten()?;
        chars.get(start..end).map(|slice| slice.iter().collect())
    }
}

#[derive(Debug, Clone)]
enum ClassAtom {
    Char(char),
    Range(char, char),
    Digit,
    NotDigit,
    Word,
    NotWord,
    Space,
    NotSpace,
}

#[derive(Debug, Clone)]
struct CharClass {
    negated: bool,
    atoms: Vec<ClassAtom>,
}

#[derive(Debug, Clone)]
enum Expr {
    Empty,
    Char(char),
    Any,
    Class(CharClass),
    AnchorStart,
    AnchorEnd,
    WordBoundary(bool),
    Group(usize, Box<Expr>),
    Concat(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        expr: Box<Expr>,
        min: u32,
        max: Option<u32>,
        lazy: bool,
    },
    Backref(usize),
}

#[derive(Debug, Clone)]
enum Inst {
    Char(char),
    Any,
    Class(CharClass),
    AnchorStart,
    AnchorEnd,
    WordBoundary(bool),
    SaveStart(usize),
    SaveEnd(usize),
    Backref(usize),
    Split(usize, usize),
    Jump(usize),
    SavePos(usize),
    AssertProgress(usize),
    Match,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    groups: usize,
    depth: usize,
}

impl Parser {
    fn new(pattern: &str) -> Result<Self, RegexError> {
        let chars: Vec<char> = pattern.chars().collect();
        if chars.len() > REGEX_MAX_PATTERN_CHARS {
            return Err(RegexError::PatternTooLong {
                length: chars.len(),
                limit: REGEX_MAX_PATTERN_CHARS,
            });
        }
        Ok(Self {
            chars,
            pos: 0,
            groups: 0,
            depth: 0,
        })
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse(mut self) -> Result<(Expr, usize, usize), RegexError> {
        let expr = self.parse_alt()?;
        if self.pos < self.chars.len() {
            return Err(RegexError::Syntax(format!(
                "unexpected '{}'",
                self.chars[self.pos]
            )));
        }
        let tokens = self.groups;
        Ok((expr, tokens, 0))
    }

    fn parse_alt(&mut self) -> Result<Expr, RegexError> {
        self.depth += 1;
        if self.depth > REGEX_MAX_DEPTH {
            return Err(RegexError::PatternTooComplex {
                limit: REGEX_MAX_DEPTH,
            });
        }
        let mut alternatives = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            alternatives.push(self.parse_concat()?);
        }
        self.depth -= 1;
        if alternatives.len() == 1 {
            Ok(alternatives.remove(0))
        } else {
            Ok(Expr::Alt(alternatives))
        }
    }

    fn parse_concat(&mut self) -> Result<Expr, RegexError> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_repeat()?);
        }
        match items.len() {
            0 => Ok(Expr::Empty),
            1 => Ok(items.remove(0)),
            _ => Ok(Expr::Concat(items)),
        }
    }

    fn parse_repeat(&mut self) -> Result<Expr, RegexError> {
        let atom = self.parse_atom()?;
        let quantifier = match self.peek() {
            Some('*') => {
                self.pos += 1;
                Some((0, None))
            }
            Some('+') => {
                self.pos += 1;
                Some((1, None))
            }
            Some('?') => {
                self.pos += 1;
                Some((0, Some(1)))
            }
            Some('{') => {
                self.pos += 1;
                let min = self.parse_number()?;
                let max = match self.peek() {
                    Some('}') => {
                        self.pos += 1;
                        Some(min)
                    }
                    Some(',') => {
                        self.pos += 1;
                        if self.peek() == Some('}') {
                            self.pos += 1;
                            None
                        } else {
                            let maximum = self.parse_number()?;
                            if self.peek() != Some('}') {
                                return Err(RegexError::Syntax(
                                    "unterminated repetition".to_owned(),
                                ));
                            }
                            self.pos += 1;
                            if maximum < min {
                                return Err(RegexError::Syntax(
                                    "repetition maximum is smaller than minimum".to_owned(),
                                ));
                            }
                            Some(maximum)
                        }
                    }
                    _ => return Err(RegexError::Syntax("invalid repetition".to_owned())),
                };
                if min > REGEX_MAX_REPEAT || max.is_some_and(|value| value > REGEX_MAX_REPEAT) {
                    return Err(RegexError::PatternTooComplex {
                        limit: REGEX_MAX_REPEAT as usize,
                    });
                }
                Some((min, max))
            }
            _ => None,
        };
        let Some((min, max)) = quantifier else {
            return Ok(atom);
        };
        let lazy = if self.peek() == Some('?') {
            self.pos += 1;
            true
        } else {
            false
        };
        if matches!(self.peek(), Some('*' | '+' | '?' | '{')) {
            return Err(RegexError::Syntax(
                "multiple consecutive quantifiers are not supported".to_owned(),
            ));
        }
        if matches!(
            atom,
            Expr::AnchorStart | Expr::AnchorEnd | Expr::WordBoundary(_)
        ) {
            return Err(RegexError::Syntax(
                "cannot apply a quantifier to an anchor".to_owned(),
            ));
        }
        Ok(Expr::Repeat {
            expr: Box::new(atom),
            min,
            max,
            lazy,
        })
    }

    fn parse_number(&mut self) -> Result<u32, RegexError> {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(RegexError::Syntax("expected a number".to_owned()));
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse::<u32>()
            .map_err(|_| RegexError::Syntax("repetition count is too large".to_owned()))
    }

    fn parse_atom(&mut self) -> Result<Expr, RegexError> {
        let Some(ch) = self.next() else {
            return Err(RegexError::Syntax("unexpected end of pattern".to_owned()));
        };
        match ch {
            '(' => {
                if self.peek() == Some('?') {
                    self.pos += 1;
                    if self.peek() == Some(':') {
                        self.pos += 1;
                        let inner = self.parse_alt()?;
                        if self.next() != Some(')') {
                            return Err(RegexError::Syntax("unterminated group".to_owned()));
                        }
                        return Ok(inner);
                    }
                    return Err(RegexError::Syntax(
                        "only non-capturing (?:...) groups are supported".to_owned(),
                    ));
                }
                self.groups += 1;
                if self.groups > REGEX_MAX_GROUPS {
                    return Err(RegexError::PatternTooComplex {
                        limit: REGEX_MAX_GROUPS,
                    });
                }
                let index = self.groups;
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err(RegexError::Syntax("unterminated group".to_owned()));
                }
                Ok(Expr::Group(index, Box::new(inner)))
            }
            ')' => Err(RegexError::Syntax("unmatched ')'".to_owned())),
            '[' => self.parse_class(),
            '.' => Ok(Expr::Any),
            '^' => Ok(Expr::AnchorStart),
            '$' => Ok(Expr::AnchorEnd),
            '\\' => self.parse_escape(false),
            '*' | '+' | '?' | '{' => Err(RegexError::Syntax(format!(
                "quantifier '{ch}' has no target"
            ))),
            other => Ok(Expr::Char(other)),
        }
    }

    fn parse_escape(&mut self, in_class: bool) -> Result<Expr, RegexError> {
        let Some(ch) = self.next() else {
            return Err(RegexError::Syntax("trailing backslash".to_owned()));
        };
        match ch {
            'd' => Ok(Expr::Class(CharClass {
                negated: false,
                atoms: vec![ClassAtom::Digit],
            })),
            'D' => Ok(Expr::Class(CharClass {
                negated: false,
                atoms: vec![ClassAtom::NotDigit],
            })),
            'w' => Ok(Expr::Class(CharClass {
                negated: false,
                atoms: vec![ClassAtom::Word],
            })),
            'W' => Ok(Expr::Class(CharClass {
                negated: false,
                atoms: vec![ClassAtom::NotWord],
            })),
            's' => Ok(Expr::Class(CharClass {
                negated: false,
                atoms: vec![ClassAtom::Space],
            })),
            'S' => Ok(Expr::Class(CharClass {
                negated: false,
                atoms: vec![ClassAtom::NotSpace],
            })),
            'b' if !in_class => Ok(Expr::WordBoundary(true)),
            'B' if !in_class => Ok(Expr::WordBoundary(false)),
            'A' if !in_class => Ok(Expr::AnchorStart),
            'z' | 'Z' if !in_class => Ok(Expr::AnchorEnd),
            'n' => Ok(Expr::Char('\n')),
            'r' => Ok(Expr::Char('\r')),
            't' => Ok(Expr::Char('\t')),
            'f' => Ok(Expr::Char('\u{000C}')),
            'v' => Ok(Expr::Char('\u{000B}')),
            '0' => Ok(Expr::Char('\0')),
            'b' if in_class => Ok(Expr::Char('\u{0008}')),
            'x' => {
                let value = self.parse_hex(2)?;
                char::from_u32(value)
                    .map(Expr::Char)
                    .ok_or_else(|| RegexError::Syntax("invalid hex escape".to_owned()))
            }
            'u' => {
                let value = self.parse_hex(4)?;
                char::from_u32(value)
                    .map(Expr::Char)
                    .ok_or_else(|| RegexError::Syntax("invalid unicode escape".to_owned()))
            }
            '1'..='9' if !in_class => {
                let index = ch.to_digit(10).unwrap_or(1) as usize;
                Ok(Expr::Backref(index))
            }
            other => Ok(Expr::Char(other)),
        }
    }

    fn parse_hex(&mut self, digits: usize) -> Result<u32, RegexError> {
        let mut value = 0u32;
        for _ in 0..digits {
            let Some(ch) = self.next() else {
                return Err(RegexError::Syntax("incomplete hex escape".to_owned()));
            };
            let digit = ch
                .to_digit(16)
                .ok_or_else(|| RegexError::Syntax("invalid hex escape".to_owned()))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_class(&mut self) -> Result<Expr, RegexError> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut atoms = Vec::new();
        let mut first = true;
        loop {
            let Some(ch) = self.peek() else {
                return Err(RegexError::Syntax(
                    "unterminated character class".to_owned(),
                ));
            };
            if ch == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            let item = self.parse_class_atom()?;
            if let ClassAtom::Char(start) = item
                && self.peek() == Some('-')
                && self
                    .chars
                    .get(self.pos + 1)
                    .is_some_and(|next| *next != ']')
            {
                self.pos += 1;
                let end_item = self.parse_class_atom()?;
                let ClassAtom::Char(end) = end_item else {
                    return Err(RegexError::Syntax(
                        "invalid range in character class".to_owned(),
                    ));
                };
                if start > end {
                    return Err(RegexError::Syntax(
                        "reversed range in character class".to_owned(),
                    ));
                }
                atoms.push(ClassAtom::Range(start, end));
            } else {
                atoms.push(item);
            }
        }
        if atoms.is_empty() {
            return Err(RegexError::Syntax("empty character class".to_owned()));
        }
        Ok(Expr::Class(CharClass { negated, atoms }))
    }

    fn parse_class_atom(&mut self) -> Result<ClassAtom, RegexError> {
        let Some(ch) = self.next() else {
            return Err(RegexError::Syntax(
                "unterminated character class".to_owned(),
            ));
        };
        if ch == '\\' {
            let Some(escaped) = self.next() else {
                return Err(RegexError::Syntax("trailing backslash".to_owned()));
            };
            return match escaped {
                'd' => Ok(ClassAtom::Digit),
                'D' => Ok(ClassAtom::NotDigit),
                'w' => Ok(ClassAtom::Word),
                'W' => Ok(ClassAtom::NotWord),
                's' => Ok(ClassAtom::Space),
                'S' => Ok(ClassAtom::NotSpace),
                'n' => Ok(ClassAtom::Char('\n')),
                'r' => Ok(ClassAtom::Char('\r')),
                't' => Ok(ClassAtom::Char('\t')),
                'f' => Ok(ClassAtom::Char('\u{000C}')),
                'v' => Ok(ClassAtom::Char('\u{000B}')),
                'b' => Ok(ClassAtom::Char('\u{0008}')),
                '0' => Ok(ClassAtom::Char('\0')),
                'x' => {
                    let value = self.parse_hex(2)?;
                    char::from_u32(value)
                        .map(ClassAtom::Char)
                        .ok_or_else(|| RegexError::Syntax("invalid hex escape".to_owned()))
                }
                'u' => {
                    let value = self.parse_hex(4)?;
                    char::from_u32(value)
                        .map(ClassAtom::Char)
                        .ok_or_else(|| RegexError::Syntax("invalid unicode escape".to_owned()))
                }
                other => Ok(ClassAtom::Char(other)),
            };
        }
        Ok(ClassAtom::Char(ch))
    }
}

struct Compiler {
    insts: Vec<Inst>,
    slots: usize,
}

impl Compiler {
    fn new() -> Self {
        Self {
            insts: Vec::new(),
            slots: 0,
        }
    }

    fn emit(&mut self, inst: Inst) -> Result<usize, RegexError> {
        if self.insts.len() >= REGEX_MAX_INSTRUCTIONS {
            return Err(RegexError::PatternTooComplex {
                limit: REGEX_MAX_INSTRUCTIONS,
            });
        }
        let index = self.insts.len();
        self.insts.push(inst);
        Ok(index)
    }

    fn compile(&mut self, expr: &Expr) -> Result<(), RegexError> {
        match expr {
            Expr::Empty => {}
            Expr::Char(ch) => {
                self.emit(Inst::Char(*ch))?;
            }
            Expr::Any => {
                self.emit(Inst::Any)?;
            }
            Expr::Class(class) => {
                self.emit(Inst::Class(class.clone()))?;
            }
            Expr::AnchorStart => {
                self.emit(Inst::AnchorStart)?;
            }
            Expr::AnchorEnd => {
                self.emit(Inst::AnchorEnd)?;
            }
            Expr::WordBoundary(positive) => {
                self.emit(Inst::WordBoundary(*positive))?;
            }
            Expr::Backref(index) => {
                self.emit(Inst::Backref(*index))?;
            }
            Expr::Group(index, inner) => {
                self.emit(Inst::SaveStart(*index))?;
                self.compile(inner)?;
                self.emit(Inst::SaveEnd(*index))?;
            }
            Expr::Concat(items) => {
                for item in items {
                    self.compile(item)?;
                }
            }
            Expr::Alt(alternatives) => {
                self.compile_alt(alternatives)?;
            }
            Expr::Repeat {
                expr,
                min,
                max,
                lazy,
            } => {
                self.compile_repeat(expr, *min, *max, *lazy)?;
            }
        }
        Ok(())
    }

    fn compile_alt(&mut self, alternatives: &[Expr]) -> Result<(), RegexError> {
        if alternatives.is_empty() {
            return Ok(());
        }
        if alternatives.len() == 1 {
            return self.compile(&alternatives[0]);
        }
        let split_index = self.emit(Inst::Split(0, 0))?;
        let left_start = self.insts.len();
        self.compile(&alternatives[0])?;
        let jump_index = self.emit(Inst::Jump(0))?;
        let right_start = self.insts.len();
        self.compile_alt(&alternatives[1..])?;
        let end = self.insts.len();
        self.insts[split_index] = Inst::Split(left_start, right_start);
        self.insts[jump_index] = Inst::Jump(end);
        Ok(())
    }

    fn compile_repeat(
        &mut self,
        expr: &Expr,
        min: u32,
        max: Option<u32>,
        lazy: bool,
    ) -> Result<(), RegexError> {
        for _ in 0..min {
            self.compile(expr)?;
        }
        match max {
            Some(maximum) => {
                for _ in min..maximum {
                    let split_index = self.emit(Inst::Split(0, 0))?;
                    let body_start = self.insts.len();
                    self.compile(expr)?;
                    let after = self.insts.len();
                    self.insts[split_index] = if lazy {
                        Inst::Split(after, body_start)
                    } else {
                        Inst::Split(body_start, after)
                    };
                }
            }
            None => {
                let slot = self.slots;
                self.slots += 1;
                if self.slots > REGEX_MAX_GROUPS {
                    return Err(RegexError::PatternTooComplex {
                        limit: REGEX_MAX_GROUPS,
                    });
                }
                let split_index = self.emit(Inst::Split(0, 0))?;
                let body_start = self.insts.len();
                self.emit(Inst::SavePos(slot))?;
                self.compile(expr)?;
                self.emit(Inst::AssertProgress(slot))?;
                self.emit(Inst::Jump(split_index))?;
                let after = self.insts.len();
                self.insts[split_index] = if lazy {
                    Inst::Split(after, body_start)
                } else {
                    Inst::Split(body_start, after)
                };
            }
        }
        Ok(())
    }
}

fn validate_backrefs(expr: &Expr, groups: usize) -> Result<(), RegexError> {
    match expr {
        Expr::Backref(index) => {
            if *index == 0 || *index > groups {
                return Err(RegexError::Syntax(format!(
                    "backreference \\{index} refers to an unknown group"
                )));
            }
            Ok(())
        }
        Expr::Group(_, inner) => validate_backrefs(inner, groups),
        Expr::Concat(items) | Expr::Alt(items) => {
            for item in items {
                validate_backrefs(item, groups)?;
            }
            Ok(())
        }
        Expr::Repeat { expr, .. } => validate_backrefs(expr, groups),
        _ => Ok(()),
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn chars_equal(a: char, b: char, case_insensitive: bool) -> bool {
    if a == b {
        return true;
    }
    if !case_insensitive {
        return false;
    }
    a.to_lowercase().eq(b.to_lowercase())
}

fn class_atom_matches(atom: &ClassAtom, ch: char, case_insensitive: bool) -> bool {
    match atom {
        ClassAtom::Char(target) => chars_equal(*target, ch, case_insensitive),
        ClassAtom::Range(start, end) => {
            if !case_insensitive {
                ch >= *start && ch <= *end
            } else {
                let lower = ch.to_ascii_lowercase();
                let start_lower = start.to_ascii_lowercase();
                let end_lower = end.to_ascii_lowercase();
                (ch >= *start && ch <= *end)
                    || (lower >= start_lower && lower <= end_lower)
                    || ch.to_lowercase().eq(start.to_lowercase())
            }
        }
        ClassAtom::Digit => ch.is_numeric(),
        ClassAtom::NotDigit => !ch.is_numeric(),
        ClassAtom::Word => is_word_char(ch),
        ClassAtom::NotWord => !is_word_char(ch),
        ClassAtom::Space => ch.is_whitespace(),
        ClassAtom::NotSpace => !ch.is_whitespace(),
    }
}

fn class_matches(class: &CharClass, ch: char, case_insensitive: bool) -> bool {
    let matched = class
        .atoms
        .iter()
        .any(|atom| class_atom_matches(atom, ch, case_insensitive));
    if class.negated { !matched } else { matched }
}

struct Vm<'a> {
    insts: &'a [Inst],
    chars: &'a [char],
    case_insensitive: bool,
    steps: &'a mut u64,
    step_limit: u64,
    depth: usize,
}

impl<'a> Vm<'a> {
    fn charge(&mut self) -> Result<(), RegexError> {
        *self.steps += 1;
        if *self.steps > self.step_limit {
            return Err(RegexError::LimitExceeded {
                limit: self.step_limit,
            });
        }
        Ok(())
    }

    fn run(
        &mut self,
        pc: usize,
        pos: usize,
        caps: &mut Vec<Option<(usize, usize)>>,
        slots: &mut Vec<Option<usize>>,
    ) -> Result<Option<usize>, RegexError> {
        self.depth += 1;
        if self.depth > REGEX_MAX_DEPTH {
            return Err(RegexError::LimitExceeded {
                limit: REGEX_MAX_STEPS,
            });
        }
        let result = self.run_inner(pc, pos, caps, slots);
        self.depth -= 1;
        result
    }

    fn run_inner(
        &mut self,
        mut pc: usize,
        mut pos: usize,
        caps: &mut Vec<Option<(usize, usize)>>,
        slots: &mut Vec<Option<usize>>,
    ) -> Result<Option<usize>, RegexError> {
        loop {
            self.charge()?;
            let Some(inst) = self.insts.get(pc).cloned() else {
                return Ok(None);
            };
            match inst {
                Inst::Char(target) => {
                    let Some(ch) = self.chars.get(pos).copied() else {
                        return Ok(None);
                    };
                    if !chars_equal(target, ch, self.case_insensitive) {
                        return Ok(None);
                    }
                    pos += 1;
                    pc += 1;
                }
                Inst::Any => {
                    let Some(ch) = self.chars.get(pos).copied() else {
                        return Ok(None);
                    };
                    if ch == '\n' || ch == '\r' {
                        return Ok(None);
                    }
                    pos += 1;
                    pc += 1;
                }
                Inst::Class(class) => {
                    let Some(ch) = self.chars.get(pos).copied() else {
                        return Ok(None);
                    };
                    if !class_matches(&class, ch, self.case_insensitive) {
                        return Ok(None);
                    }
                    pos += 1;
                    pc += 1;
                }
                Inst::AnchorStart => {
                    if pos != 0 {
                        return Ok(None);
                    }
                    pc += 1;
                }
                Inst::AnchorEnd => {
                    if pos != self.chars.len() {
                        return Ok(None);
                    }
                    pc += 1;
                }
                Inst::WordBoundary(positive) => {
                    let before = pos
                        .checked_sub(1)
                        .and_then(|index| self.chars.get(index).copied())
                        .is_some_and(is_word_char);
                    let after = self.chars.get(pos).copied().is_some_and(is_word_char);
                    let boundary = before != after;
                    if boundary != positive {
                        return Ok(None);
                    }
                    pc += 1;
                }
                Inst::SaveStart(index) => {
                    let old = caps.get(index).copied().flatten();
                    if let Some(slot) = caps.get_mut(index) {
                        *slot = Some((pos, old.map_or(pos, |(_, end)| end)));
                    }
                    pc += 1;
                }
                Inst::SaveEnd(index) => {
                    if let Some(slot) = caps.get_mut(index)
                        && let Some((start, _)) = *slot
                    {
                        *slot = Some((start, pos));
                    }
                    pc += 1;
                }
                Inst::Backref(index) => {
                    let Some(Some((start, end))) = caps.get(index).copied() else {
                        return Ok(None);
                    };
                    let length = end.saturating_sub(start);
                    if pos + length > self.chars.len() {
                        return Ok(None);
                    }
                    for offset in 0..length {
                        let expected = self.chars[start + offset];
                        let actual = self.chars[pos + offset];
                        if !chars_equal(expected, actual, self.case_insensitive) {
                            return Ok(None);
                        }
                    }
                    pos += length;
                    pc += 1;
                }
                Inst::Jump(target) => {
                    pc = target;
                }
                Inst::Split(first, second) => {
                    let mut caps_first = caps.clone();
                    let mut slots_first = slots.clone();
                    if let Some(end) = self.run(first, pos, &mut caps_first, &mut slots_first)? {
                        *caps = caps_first;
                        *slots = slots_first;
                        return Ok(Some(end));
                    }
                    let mut caps_second = caps.clone();
                    let mut slots_second = slots.clone();
                    if let Some(end) = self.run(second, pos, &mut caps_second, &mut slots_second)? {
                        *caps = caps_second;
                        *slots = slots_second;
                        return Ok(Some(end));
                    }
                    return Ok(None);
                }
                Inst::SavePos(slot) => {
                    if let Some(entry) = slots.get_mut(slot) {
                        *entry = Some(pos);
                    }
                    pc += 1;
                }
                Inst::AssertProgress(slot) => {
                    let Some(previous) = slots.get(slot).copied().flatten() else {
                        return Ok(None);
                    };
                    if pos <= previous {
                        return Ok(None);
                    }
                    pc += 1;
                }
                Inst::Match => {
                    return Ok(Some(pos));
                }
            }
        }
    }
}

/// Compiled regular expression.
#[derive(Debug, Clone)]
pub struct Regex {
    insts: Vec<Inst>,
    group_count: usize,
    slot_count: usize,
    case_insensitive: bool,
    source: String,
}

impl Regex {
    /// Compiles `pattern`, optionally in case-insensitive mode (`1` in Excel).
    ///
    /// # Errors
    ///
    /// Returns [`RegexError`] for invalid syntax or pattern-size/complexity
    /// limits.
    pub fn new(pattern: &str, case_insensitive: bool) -> Result<Self, RegexError> {
        let parser = Parser::new(pattern)?;
        let (expr, group_count, _) = parser.parse()?;
        validate_backrefs(&expr, group_count)?;
        let mut compiler = Compiler::new();
        compiler.compile(&expr)?;
        compiler.emit(Inst::Match)?;
        Ok(Self {
            insts: compiler.insts,
            group_count,
            slot_count: compiler.slots,
            case_insensitive,
            source: pattern.to_owned(),
        })
    }

    /// Returns the source pattern text.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Returns the number of capturing groups.
    #[must_use]
    pub const fn group_count(&self) -> usize {
        self.group_count
    }

    /// Returns whether matching is case-insensitive.
    #[must_use]
    pub const fn is_case_insensitive(&self) -> bool {
        self.case_insensitive
    }

    fn input_chars(&self, text: &str) -> Result<Vec<char>, RegexError> {
        let chars: Vec<char> = text.chars().collect();
        if chars.len() > REGEX_MAX_INPUT_CHARS {
            return Err(RegexError::InputTooLong {
                length: chars.len(),
                limit: REGEX_MAX_INPUT_CHARS,
            });
        }
        Ok(chars)
    }

    fn find_chars(
        &self,
        chars: &[char],
        start_at: usize,
        steps: &mut u64,
    ) -> Result<Option<RegexMatch>, RegexError> {
        if start_at > chars.len() {
            return Ok(None);
        }
        for start in start_at..=chars.len() {
            let mut caps = vec![None; self.group_count + 1];
            let mut slots = vec![None; self.slot_count];
            let mut vm = Vm {
                insts: &self.insts,
                chars,
                case_insensitive: self.case_insensitive,
                steps: &mut *steps,
                step_limit: REGEX_MAX_STEPS,
                depth: 0,
            };
            if let Some(end) = vm.run(0, start, &mut caps, &mut slots)? {
                caps[0] = Some((start, end));
                return Ok(Some(RegexMatch {
                    start,
                    end,
                    groups: caps,
                }));
            }
        }
        Ok(None)
    }

    /// Returns whether `text` contains a match.
    ///
    /// # Errors
    ///
    /// Returns [`RegexError`] when input or step limits are exceeded.
    pub fn is_match(&self, text: &str) -> Result<bool, RegexError> {
        Ok(self.find(text)?.is_some())
    }

    /// Finds the first match in `text`.
    ///
    /// # Errors
    ///
    /// Returns [`RegexError`] when input or step limits are exceeded.
    pub fn find(&self, text: &str) -> Result<Option<RegexMatch>, RegexError> {
        let chars = self.input_chars(text)?;
        let mut steps = 0u64;
        self.find_chars(&chars, 0, &mut steps)
    }

    /// Finds all non-overlapping matches in `text`.
    ///
    /// # Errors
    ///
    /// Returns [`RegexError`] when input or step limits are exceeded.
    pub fn find_all(&self, text: &str) -> Result<Vec<RegexMatch>, RegexError> {
        let chars = self.input_chars(text)?;
        let mut steps = 0u64;
        let mut matches = Vec::new();
        let mut next_start = 0usize;
        loop {
            if next_start > chars.len() {
                break;
            }
            let Some(found) = self.find_chars(&chars, next_start, &mut steps)? else {
                break;
            };
            matches.push(found.clone());
            if found.end > found.start {
                next_start = found.end;
            } else if found.start == chars.len() {
                break;
            } else {
                next_start = found.start + 1;
            }
            if matches.len() > REGEX_MAX_INPUT_CHARS {
                return Err(RegexError::LimitExceeded {
                    limit: REGEX_MAX_STEPS,
                });
            }
        }
        Ok(matches)
    }

    /// Replaces matches according to `occurrence` (`None` or `Some(0)` = all).
    ///
    /// Returns the replaced string and number of replacements made.
    ///
    /// # Errors
    ///
    /// Returns [`RegexError`] when input or step limits are exceeded.
    pub fn replace<F>(
        &self,
        text: &str,
        occurrence: Option<usize>,
        mut replacement: F,
    ) -> Result<(String, usize), RegexError>
    where
        F: FnMut(&RegexMatch, &[char]) -> String,
    {
        let chars = self.input_chars(text)?;
        let mut steps = 0u64;
        let mut output = String::new();
        let mut last_end = 0usize;
        let mut count = 0usize;
        let mut replacements = 0usize;
        let mut next_start = 0usize;
        let replace_all = matches!(occurrence, None | Some(0));
        loop {
            if next_start > chars.len() {
                break;
            }
            let Some(found) = self.find_chars(&chars, next_start, &mut steps)? else {
                break;
            };
            count += 1;
            let should_replace = replace_all || occurrence == Some(count);
            if should_replace {
                if let Some(slice) = chars.get(last_end..found.start) {
                    output.extend(slice.iter());
                }
                output.push_str(&replacement(&found, &chars));
                last_end = found.end;
                replacements += 1;
                if !replace_all {
                    break;
                }
            }
            if found.end > found.start {
                next_start = found.end;
            } else if found.start == chars.len() {
                break;
            } else {
                next_start = found.start + 1;
                if should_replace {
                    // Ensure a zero-length match does not duplicate the char.
                    if let Some(slice) = chars.get(last_end..next_start) {
                        output.extend(slice.iter());
                    }
                    last_end = next_start;
                }
            }
        }
        if let Some(slice) = chars.get(last_end..chars.len()) {
            output.extend(slice.iter());
        }
        Ok((output, replacements))
    }

    /// Expands an Excel-style replacement template for `found`.
    ///
    /// Supports `$0`/`$&` (whole match), `$1`..`$9`, `${n}` and `$$` for a
    /// literal dollar sign. Unknown group references expand to the empty string.
    #[must_use]
    pub fn expand_replacement(template: &str, found: &RegexMatch, chars: &[char]) -> String {
        let mut output = String::new();
        let template_chars: Vec<char> = template.chars().collect();
        let mut index = 0usize;
        while index < template_chars.len() {
            let ch = template_chars[index];
            if ch != '$' {
                output.push(ch);
                index += 1;
                continue;
            }
            index += 1;
            let Some(next) = template_chars.get(index).copied() else {
                output.push('$');
                break;
            };
            match next {
                '$' => {
                    output.push('$');
                    index += 1;
                }
                '&' => {
                    if let Some(text) = found.group_text(chars, 0) {
                        output.push_str(&text);
                    }
                    index += 1;
                }
                '{' => {
                    index += 1;
                    let start = index;
                    while index < template_chars.len() && template_chars[index] != '}' {
                        index += 1;
                    }
                    if index >= template_chars.len() {
                        output.push('$');
                        break;
                    }
                    let name: String = template_chars[start..index].iter().collect();
                    index += 1;
                    if let Ok(group) = name.parse::<usize>()
                        && let Some(text) = found.group_text(chars, group)
                    {
                        output.push_str(&text);
                    }
                }
                digit if digit.is_ascii_digit() => {
                    if let Some(group) = digit.to_digit(10)
                        && let Some(text) = found.group_text(chars, group as usize)
                    {
                        output.push_str(&text);
                    }
                    index += 1;
                }
                other => {
                    output.push('$');
                    output.push(other);
                    index += 1;
                }
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_literal_and_quantifier_matching() {
        let regex = Regex::new("a+b", false).expect("valid");
        assert!(regex.is_match("caaab").expect("match"));
        assert!(!regex.is_match("caaa").expect("match"));
    }

    #[test]
    fn captures_and_alternation() {
        let regex = Regex::new("(cat|dog)-(\\d+)", false).expect("valid");
        let found = regex.find("xx dog-42 yy").expect("find").expect("some");
        assert_eq!(
            found
                .group_text(&"xx dog-42 yy".chars().collect::<Vec<_>>(), 1)
                .as_deref(),
            Some("dog")
        );
        assert_eq!(
            found
                .group_text(&"xx dog-42 yy".chars().collect::<Vec<_>>(), 2)
                .as_deref(),
            Some("42")
        );
    }

    #[test]
    fn case_insensitive_and_classes() {
        let regex = Regex::new("[a-z]+", true).expect("valid");
        assert!(regex.is_match("ABC").expect("match"));
        let regex = Regex::new("^\\d{2,3}$", false).expect("valid");
        assert!(regex.is_match("123").expect("match"));
        assert!(!regex.is_match("12a").expect("match"));
    }

    #[test]
    fn redos_pattern_hits_step_limit() {
        let regex = Regex::new("(a+)+$", false).expect("valid");
        let input = "a".repeat(40) + "!";
        assert_eq!(
            regex.is_match(&input),
            Err(RegexError::LimitExceeded {
                limit: REGEX_MAX_STEPS
            })
        );
    }

    #[test]
    fn replacement_expansion() {
        let regex = Regex::new("(\\w+)@(\\w+)", false).expect("valid");
        let chars: Vec<char> = "a@b".chars().collect();
        let found = regex.find("a@b").expect("find").expect("some");
        assert_eq!(Regex::expand_replacement("$2-$1", &found, &chars), "b-a");
    }
}
