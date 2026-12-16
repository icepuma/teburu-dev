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

mod compile;
mod parse;
mod vm;

use compile::validate_backrefs;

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

struct Compiler {
    insts: Vec<Inst>,
    slots: usize,
}

struct Vm<'a> {
    insts: &'a [Inst],
    chars: &'a [char],
    case_insensitive: bool,
    steps: &'a mut u64,
    step_limit: u64,
    depth: usize,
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
mod tests;
