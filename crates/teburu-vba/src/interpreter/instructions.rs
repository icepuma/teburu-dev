use super::{
    CompiledProcedure, ErrState, ErrorMode, Expr, Frame, Interpreter, LoopState, OnErrorAction, Op,
    OpOutcome, Rc, ResumeKind, RuntimeError, Value, VbaType, convert_for_slot, error_number, stack,
};

impl Interpreter {
    pub(super) fn jump_to(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        pc: &mut usize,
        target: usize,
    ) {
        *pc = target;
        let with_depth = code.with_depths.get(target).copied().unwrap_or(0) as usize;
        if frame.with_stack.len() > with_depth {
            frame.with_stack.truncate(with_depth);
        }
        let for_depth = code.for_depths.get(target).copied().unwrap_or(0) as usize;
        if frame.for_stack.len() > for_depth {
            frame.for_stack.truncate(for_depth);
        }
    }

    pub(super) fn handle_runtime_error(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        pc: usize,
        error: RuntimeError,
        new_pc: &mut usize,
    ) -> Result<(), RuntimeError> {
        let RuntimeError::Vba {
            number,
            description,
            source,
        } = &error
        else {
            return Err(error);
        };
        // Record Err state for any VBA error, even if unhandled, so callers
        // can inspect it after a failed run.
        let source_text = source
            .clone()
            .unwrap_or_else(|| format!("{}.{}", code.source_module_name, code.name));
        self.err = ErrState {
            number: *number,
            description: description.clone(),
            source: source_text,
            help_file: String::new(),
            help_context: 0,
            last_dll_error: 0,
            line: code.op_lines.get(pc).copied().unwrap_or(0),
        };
        if frame.in_handler {
            return Err(error);
        }
        match &frame.error_mode {
            ErrorMode::None => Err(error),
            ErrorMode::ResumeNext => {
                frame.last_error_pc = Some(pc);
                *new_pc = pc + 1;
                Ok(())
            }
            ErrorMode::GoTo(target) => {
                let key = target.key();
                let Some(&target_pc) = code.labels.get(&key) else {
                    return Err(RuntimeError::vba(
                        error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                        format!("label '{key}' is not defined"),
                    ));
                };
                frame.last_error_pc = Some(pc);
                frame.in_handler = true;
                self.jump_to(frame, code, new_pc, target_pc);
                Ok(())
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    pub(super) fn execute_op(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        pc: usize,
        op: &Op,
    ) -> Result<OpOutcome, RuntimeError> {
        match op {
            Op::Nop => Ok(OpOutcome::Next),
            Op::Assign {
                target,
                value,
                set,
                span,
            } => {
                let _ = span;
                let value = self.eval_expr(frame, value)?;
                self.assign_target(frame, target, value, *set)?;
                Ok(OpOutcome::Next)
            }
            Op::CallStmt { expr, span } => {
                self.execute_call_statement(frame, expr, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::Jump { target } => Ok(OpOutcome::Jump(*target)),
            Op::JumpIfFalse { cond, target, .. } => {
                let value = self.eval_expr(frame, cond)?;
                let flag = value.to_bool()?;
                if flag {
                    Ok(OpOutcome::Next)
                } else {
                    Ok(OpOutcome::Jump(*target))
                }
            }
            Op::JumpIfTrue { cond, target, .. } => {
                let value = self.eval_expr(frame, cond)?;
                let flag = value.to_bool()?;
                if flag {
                    Ok(OpOutcome::Jump(*target))
                } else {
                    Ok(OpOutcome::Next)
                }
            }
            Op::SetTemp { slot, value } => {
                let value = self.eval_expr(frame, value)?;
                if let Some(temp) = frame.temps.get(*slot) {
                    *temp.borrow_mut() = value;
                }
                Ok(OpOutcome::Next)
            }
            Op::ForInit {
                variable,
                start,
                end,
                step,
                ..
            } => self.execute_for_init(frame, variable, start, end, step.as_ref()),
            Op::ForTest { exit_target, .. } => self.execute_for_test(frame, *exit_target),
            Op::ForNext { test_target, .. } => self.execute_for_next(frame, *test_target),
            Op::ForEachInit {
                variable,
                collection,
                ..
            } => self.execute_for_each_init(frame, variable, collection),
            Op::ForEachTest { exit_target, .. } => self.execute_for_each_test(frame, *exit_target),
            Op::ForEachNext { test_target, .. } => {
                let Some(LoopState::ForEach { index, .. }) = frame.for_stack.last_mut() else {
                    return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
                };
                *index += 1;
                Ok(OpOutcome::Jump(*test_target))
            }
            Op::WithPush { expr, .. } => self.execute_with_push(frame, expr),
            Op::WithPop => {
                frame.with_stack.pop();
                Ok(OpOutcome::Next)
            }
            Op::GoSub { target } => {
                frame.gosub_stack.push(pc + 1);
                Ok(OpOutcome::Jump(*target))
            }
            Op::ReturnFromGoSub { .. } => {
                let Some(return_pc) = frame.gosub_stack.pop() else {
                    return Err(RuntimeError::vba_error(error_number::RETURN_WITHOUT_GOSUB));
                };
                Ok(OpOutcome::Jump(return_pc))
            }
            Op::ReDim {
                preserve,
                decls,
                base,
                span,
            } => {
                self.execute_redim(frame, *preserve, decls, *base, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::Erase { targets, span } => {
                self.execute_erase(frame, targets, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::OnError { action, .. } => self.execute_on_error(frame, action),
            Op::Resume { kind, .. } => self.execute_resume(frame, code, kind),
            Op::RaiseError { number, .. } => self.execute_raise_error(frame, number),
            Op::File { statement, span } => {
                self.with_stack(stack::FILE_STATEMENT, |this| {
                    this.execute_file_statement(frame, statement, *span)
                })?;
                Ok(OpOutcome::Next)
            }
            Op::RaiseEvent { name, args, span } => {
                self.raise_custom_event(frame, name, args, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::Unsupported {
                operation, detail, ..
            } => Err(unsupported_operation(operation, detail)),
            Op::InvalidLabel { target, .. } => Err(RuntimeError::vba(
                error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                format!("label '{target}' is not defined"),
            )),
            Op::EndProgram => Ok(OpOutcome::EndProgram),
        }
    }

    #[inline(never)]
    fn execute_for_init(
        &mut self,
        frame: &mut Frame,
        variable: &str,
        start: &Expr,
        end: &Expr,
        step: Option<&Expr>,
    ) -> Result<OpOutcome, RuntimeError> {
        let mut pin = None;
        let start_value = self.eval_expr(frame, start)?;
        self.memory.pin_into(&mut pin, &start_value);
        let end_value = self.eval_expr(frame, end)?;
        self.memory.pin_into(&mut pin, &end_value);
        let step_value = match step {
            Some(expr) => self.eval_expr(frame, expr)?,
            None => Value::Integer(1),
        };
        drop(pin);
        let (cell, ty) = super::bindings::with_ascii_lower(variable, |lower| {
            let cell = self.resolve_variable_cell_lower(frame, variable, lower, None, true)?;
            let ty = self.variable_type(frame, lower);
            Ok::<_, RuntimeError>((cell, ty))
        })?;
        let start_converted = convert_for_slot(start_value, &ty)?;
        *cell.borrow_mut() = start_converted;
        let end_value = if matches!(ty, VbaType::Variant) {
            end_value
        } else {
            convert_for_slot(end_value, &ty)?
        };
        let step_value = if matches!(ty, VbaType::Variant) {
            step_value
        } else {
            convert_for_slot(step_value, &ty)?
        };
        let step_sign = match step_value.to_f64() {
            Ok(0.0) => 0,
            Ok(v) if v < 0.0 => -1,
            _ => 1,
        };
        frame.for_stack.push(LoopState::For {
            cell,
            ty,
            end: end_value,
            step: step_value,
            step_sign,
        });
        Ok(OpOutcome::Next)
    }

    #[inline(never)]
    fn execute_for_test(
        &mut self,
        frame: &mut Frame,
        exit_target: usize,
    ) -> Result<OpOutcome, RuntimeError> {
        let Some(LoopState::For {
            cell,
            end,
            step_sign,
            ..
        }) = frame.for_stack.last()
        else {
            return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
        };
        if *step_sign == 0 {
            return Ok(OpOutcome::Next);
        }
        let finished = {
            let current = cell.borrow();
            match (&*current, end) {
                (Value::Long(c), Value::Long(e)) => {
                    if *step_sign < 0 {
                        c < e
                    } else {
                        c > e
                    }
                }
                (Value::Integer(c), Value::Integer(e)) => {
                    if *step_sign < 0 {
                        c < e
                    } else {
                        c > e
                    }
                }
                (Value::Double(c), Value::Double(e)) => {
                    if *step_sign < 0 {
                        c < e
                    } else {
                        c > e
                    }
                }
                _ => {
                    let op = if *step_sign < 0 {
                        crate::ast::BinaryOp::Lt
                    } else {
                        crate::ast::BinaryOp::Gt
                    };
                    let cmp = current.binary(&op, end, self.compare_mode(frame))?;
                    matches!(cmp, Value::Bool(true))
                }
            }
        };
        if finished {
            Ok(OpOutcome::Jump(exit_target))
        } else {
            Ok(OpOutcome::Next)
        }
    }

    #[inline(never)]
    fn execute_for_next(
        &mut self,
        frame: &mut Frame,
        test_target: usize,
    ) -> Result<OpOutcome, RuntimeError> {
        let Some(LoopState::For { cell, ty, step, .. }) = frame.for_stack.last() else {
            return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
        };
        {
            let mut current = cell.borrow_mut();
            match (&mut *current, step, ty) {
                (Value::Long(c), Value::Long(s), VbaType::Long | VbaType::Variant) => {
                    if let Some(next) = c.checked_add(*s) {
                        *c = next;
                        return Ok(OpOutcome::Jump(test_target));
                    }
                }
                (Value::Integer(c), Value::Integer(s), VbaType::Integer | VbaType::Variant) => {
                    if let Some(next) = c.checked_add(*s) {
                        *c = next;
                        return Ok(OpOutcome::Jump(test_target));
                    }
                }
                (Value::Double(c), Value::Double(s), VbaType::Double | VbaType::Variant) => {
                    let next = *c + *s;
                    if next.is_finite() {
                        *c = next;
                        return Ok(OpOutcome::Jump(test_target));
                    }
                }
                _ => {}
            }
        }
        let current = cell.borrow().clone();
        let next = current.binary(&crate::ast::BinaryOp::Add, step, self.compare_mode(frame))?;
        let converted = convert_for_slot(next, ty)?;
        *cell.borrow_mut() = converted;
        Ok(OpOutcome::Jump(test_target))
    }

    #[inline(never)]
    fn execute_for_each_init(
        &mut self,
        frame: &mut Frame,
        variable: &str,
        collection: &Expr,
    ) -> Result<OpOutcome, RuntimeError> {
        let value = self.eval_expr(frame, collection)?;
        let items = Rc::new(self.collect_iterable(&value)?);
        self.memory.add_loop(&items);
        let variable_lower = variable.to_ascii_lowercase();
        frame.for_stack.push(LoopState::ForEach {
            variable: variable_lower,
            items,
            index: 0,
        });
        Ok(OpOutcome::Next)
    }

    #[inline(never)]
    fn execute_for_each_test(
        &mut self,
        frame: &mut Frame,
        exit_target: usize,
    ) -> Result<OpOutcome, RuntimeError> {
        let Some(LoopState::ForEach {
            variable,
            items,
            index,
        }) = frame.for_stack.last()
        else {
            return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
        };
        if *index >= items.len() {
            return Ok(OpOutcome::Jump(exit_target));
        }
        let variable = variable.clone();
        let item = items[*index].clone();
        let cell = self.resolve_variable_cell_lower(frame, &variable, &variable, None, true)?;
        let ty = self.variable_type(frame, &variable);
        let item = self.own_value(item, 1)?;
        *cell.borrow_mut() = convert_for_slot(item, &ty)?;
        Ok(OpOutcome::Next)
    }

    #[inline(never)]
    fn execute_with_push(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
    ) -> Result<OpOutcome, RuntimeError> {
        let value = self.eval_expr(frame, expr)?;
        if matches!(value, Value::Object(None)) {
            return Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET));
        }
        let view = self.receiver_class(frame, expr).map(str::to_owned);
        let rc = Rc::new(value);
        self.memory.add_value(&rc);
        frame.with_stack.push((rc, view));
        Ok(OpOutcome::Next)
    }

    #[inline(never)]
    fn execute_on_error(
        &mut self,
        frame: &mut Frame,
        action: &OnErrorAction,
    ) -> Result<OpOutcome, RuntimeError> {
        match action {
            OnErrorAction::ResumeNext => frame.error_mode = ErrorMode::ResumeNext,
            OnErrorAction::GoToZero => frame.error_mode = ErrorMode::None,
            OnErrorAction::GoTo(target) => {
                frame.error_mode = ErrorMode::GoTo(target.clone());
            }
            OnErrorAction::GoToMinusOne => {
                frame.in_handler = false;
                frame.last_error_pc = None;
                self.err = ErrState::default();
            }
        }
        Ok(OpOutcome::Next)
    }

    #[inline(never)]
    fn execute_resume(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        kind: &ResumeKind,
    ) -> Result<OpOutcome, RuntimeError> {
        let Some(last_pc) = frame.last_error_pc else {
            return Err(RuntimeError::vba_error(error_number::RESUME_WITHOUT_ERROR));
        };
        let target = match kind {
            ResumeKind::Retry => last_pc,
            ResumeKind::Next => last_pc + 1,
            ResumeKind::Label(target) => match code.labels.get(&target.key()).copied() {
                Some(pc) => pc,
                None => {
                    return Err(RuntimeError::vba(
                        error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                        format!("label '{}' is not defined", target.key()),
                    ));
                }
            },
        };
        frame.in_handler = false;
        frame.last_error_pc = None;
        self.err = ErrState::default();
        Ok(OpOutcome::Jump(target))
    }

    #[inline(never)]
    fn execute_raise_error(
        &mut self,
        frame: &mut Frame,
        number: &Expr,
    ) -> Result<OpOutcome, RuntimeError> {
        let value = self.eval_expr(frame, number)?;
        let number = value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
        if number == 0 {
            self.err = ErrState::default();
            return Ok(OpOutcome::Next);
        }
        Err(RuntimeError::vba_error(number))
    }
}

#[cold]
#[inline(never)]
fn unsupported_operation(operation: &str, detail: &str) -> RuntimeError {
    let code = match operation {
        "open" | "close" | "print" | "write" | "input" | "line" | "kill" | "mkdir" | "rmdir"
        | "chdir" | "chdrive" | "filecopy" | "name" | "seek" | "lock" | "unlock" | "reset" => {
            "vba.capability.file_unavailable"
        }
        _ => "vba.runtime.unsupported_feature",
    };
    RuntimeError::Unsupported {
        code,
        feature: operation.to_string(),
        detail: detail.to_string(),
    }
}
