use super::{
    CharClass, ClassAtom, Expr, Parser, REGEX_MAX_DEPTH, REGEX_MAX_GROUPS, REGEX_MAX_PATTERN_CHARS,
    REGEX_MAX_REPEAT, RegexError,
};

impl Parser {
    pub(super) fn new(pattern: &str) -> Result<Self, RegexError> {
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

    pub(super) fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    pub(super) fn parse(mut self) -> Result<(Expr, usize, usize), RegexError> {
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
