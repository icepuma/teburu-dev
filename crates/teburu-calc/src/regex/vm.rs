use super::{CharClass, ClassAtom, Inst, REGEX_MAX_DEPTH, REGEX_MAX_STEPS, RegexError, Vm};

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

impl Vm<'_> {
    fn charge(&mut self) -> Result<(), RegexError> {
        *self.steps += 1;
        if *self.steps > self.step_limit {
            return Err(RegexError::LimitExceeded {
                limit: self.step_limit,
            });
        }
        Ok(())
    }

    pub(super) fn run(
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
