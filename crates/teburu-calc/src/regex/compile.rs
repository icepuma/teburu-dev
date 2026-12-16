use super::{Compiler, Expr, Inst, REGEX_MAX_GROUPS, REGEX_MAX_INSTRUCTIONS, RegexError};

impl Compiler {
    pub(super) fn new() -> Self {
        Self {
            insts: Vec::new(),
            slots: 0,
        }
    }

    pub(super) fn emit(&mut self, inst: Inst) -> Result<usize, RegexError> {
        if self.insts.len() >= REGEX_MAX_INSTRUCTIONS {
            return Err(RegexError::PatternTooComplex {
                limit: REGEX_MAX_INSTRUCTIONS,
            });
        }
        let index = self.insts.len();
        self.insts.push(inst);
        Ok(index)
    }

    pub(super) fn compile(&mut self, expr: &Expr) -> Result<(), RegexError> {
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
        if let Some(maximum) = max {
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
        } else {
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
        Ok(())
    }
}

pub(super) fn validate_backrefs(expr: &Expr, groups: usize) -> Result<(), RegexError> {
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
