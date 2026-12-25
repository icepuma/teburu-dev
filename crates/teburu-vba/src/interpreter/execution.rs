use super::{
    ArrayDim, BTreeMap, BTreeSet, CompiledProcedure, ErrState, ErrorMode, Frame, Interpreter,
    ObjectRef, OpOutcome, PassMode, PipeArray, PreparedArg, ProcedureKind, Rc, RefCell,
    RuntimeError, Span, Value, VbaArray, VbaType, convert_for_slot, error_number, stack,
};

impl Interpreter {
    /// Run one due timer only when its name matches the host authorization.
    /// No implicit dispatch occurs. A failed invocation consumes the timer.
    ///
    /// # Errors
    /// Rejects missing or mismatched timers and targets other than a public
    /// parameterless Sub in a standard module. Propagates execution errors.
    pub fn run_ready_procedure(&mut self, authorized: &str) -> Result<(), RuntimeError> {
        if !self
            .model
            .ready_procedure()
            .is_some_and(|s| s.eq_ignore_ascii_case(authorized))
        {
            return Err(RuntimeError::vba(1004, "No matching ready procedure"));
        }
        let (module, name) = authorized
            .split_once('.')
            .map_or((None, authorized), |(m, n)| (Some(m), n));
        let index = self.program.find_run_procedure(module, name)?;
        let procedure =
            self.program.procedures.get(index).ok_or_else(|| {
                RuntimeError::vba_error(error_number::SUB_OR_FUNCTION_NOT_DEFINED)
            })?;
        if procedure.kind != ProcedureKind::Sub
            || procedure.visibility != super::Visibility::Public
            || !procedure.params.is_empty()
            || self
                .program
                .modules
                .get(procedure.module_idx)
                .is_none_or(|m| m.kind != super::ModuleKind::Standard)
        {
            return Err(RuntimeError::vba(5, "Invalid OnTime target"));
        }
        self.model.take_ready_procedure();
        self.run(authorized, &[]).map(|_| ())
    }

    /// Runs a named procedure (optionally `Module.Proc`) with positional
    /// arguments passed by value, returning its result.
    ///
    /// # Errors
    ///
    /// Returns a typed [`RuntimeError`] for parse-free lookup failures,
    /// uncaught VBA errors, sandbox denials, capability gaps, or limits.
    pub fn run(&mut self, procedure: &str, args: &[Value]) -> Result<Value, RuntimeError> {
        self.limits.validate()?;
        self.steps = 0;
        self.call_depth = 0;
        self.stack_units = 0;
        self.stopped = false;
        self.err = ErrState::default();
        let (qualifier, name) = match procedure.split_once('.') {
            Some((module, name)) => (Some(module), name),
            None => (None, procedure),
        };
        let proc_index = self.program.find_run_procedure(qualifier, name)?;
        let prepared: Vec<PreparedArg> = args
            .iter()
            .map(|value| PreparedArg {
                name: None,
                value: Some(value.clone()),
                lvalue: None,
                span: Span::new(0, 0, 1, 1, 1, 1),
            })
            .collect();
        let result = self.invoke_procedure(proc_index, &prepared, None);
        self.model.reset_cancel_key();
        let result = result?;
        if self.stopped {
            Ok(Value::Empty)
        } else {
            Ok(result)
        }
    }

    pub(super) fn invoke_procedure(
        &mut self,
        proc_index: usize,
        prepared: &[PreparedArg],
        this_obj: Option<ObjectRef>,
    ) -> Result<Value, RuntimeError> {
        self.call_depth += 1;
        if self.call_depth > self.limits.max_call_depth {
            self.call_depth = self.call_depth.saturating_sub(1);
            return Err(RuntimeError::CallDepthExceeded {
                limit: self.limits.max_call_depth,
            });
        }
        let units = if this_obj.is_some() {
            stack::CALL + stack::CLASS_CALL
        } else {
            stack::CALL
        };
        let result = self.with_stack(units, |this| {
            this.execute_procedure(proc_index, prepared, this_obj)
        });
        self.call_depth = self.call_depth.saturating_sub(1);
        result
    }

    fn execute_procedure(
        &mut self,
        proc_index: usize,
        prepared: &[PreparedArg],
        this_obj: Option<ObjectRef>,
    ) -> Result<Value, RuntimeError> {
        let code =
            Rc::clone(self.program.procedures.get(proc_index).ok_or_else(|| {
                RuntimeError::vba_error(error_number::SUB_OR_FUNCTION_NOT_DEFINED)
            })?);
        // Setup and completion are separate functions to keep the recursive
        // part of a call small on the native stack.
        let mut frame = self.new_frame(&code, prepared, this_obj)?;
        self.with_live_frame(&mut frame, |this, frame| this.execute_ops(frame, &code))?;
        if self.stopped {
            return Ok(Value::Empty);
        }
        self.finish_procedure(&frame, &code)
    }

    #[inline(never)]
    fn new_frame(
        &mut self,
        code: &Rc<CompiledProcedure>,
        prepared: &[PreparedArg],
        this_obj: Option<ObjectRef>,
    ) -> Result<Box<Frame>, RuntimeError> {
        let module_idx = code.module_idx;
        let mut frame = Frame {
            code: Rc::clone(code),
            module_idx,
            this_obj,
            locals: BTreeMap::new(),
            local_types: BTreeMap::new(),
            fixed_arrays: BTreeSet::new(),
            consts: BTreeMap::new(),
            const_names: BTreeSet::new(),
            copy_out: Vec::new(),
            with_stack: Vec::new(),
            temps: vec![Value::Empty; code.temp_count],
            for_stack: Vec::new(),
            gosub_stack: Vec::new(),
            error_mode: ErrorMode::None,
            in_handler: false,
            last_error_pc: None,
        };

        // Constants.
        for (name, value) in &code.constants {
            frame.consts.insert(name.clone(), value.clone());
            frame.const_names.insert(name.clone());
        }

        // Local variable initialization.
        for local in &code.locals {
            let ty = if local.is_array {
                VbaType::Array(Box::new(local.ty.clone()))
            } else {
                local.ty.clone()
            };
            let value = if local.is_array {
                match &local.fixed_bounds {
                    Some(bounds) => {
                        let cells: usize = bounds.iter().map(ArrayDim::len).product();
                        self.check_array_cells(cells)?;
                        VbaArray::new(bounds.clone(), local.ty.clone())?.pipe_array()
                    }
                    None => VbaArray::unallocated(local.ty.clone()).pipe_array(),
                }
            } else {
                self.default_value_for_type(&local.ty)
            };
            let value = if local.is_static {
                let key = format!(
                    "{}:{}:{}",
                    self.program.modules[module_idx].name_lower, code.name_lower, local.name_lower
                );
                let cell = self
                    .static_locals
                    .entry(key)
                    .or_insert_with(|| Rc::new(RefCell::new(value)));
                Rc::clone(cell)
            } else {
                Rc::new(RefCell::new(value))
            };
            if local.is_array && local.fixed_bounds.is_some() {
                frame.fixed_arrays.insert(local.name_lower.clone());
            }
            frame.locals.insert(local.name_lower.clone(), value);
            frame.local_types.insert(local.name_lower.clone(), ty);
        }

        // Bind parameters.
        self.bind_parameters(&mut frame, prepared)?;

        // Ensure the return variable exists with the declared return type.
        if !frame.locals.contains_key(&code.name_lower) {
            let value = self.default_value_for_type(&code.return_type);
            frame
                .locals
                .insert(code.name_lower.clone(), Rc::new(RefCell::new(value)));
            frame
                .local_types
                .insert(code.name_lower.clone(), code.return_type.clone());
        }
        Ok(Box::new(frame))
    }

    fn execute_ops(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
    ) -> Result<(), RuntimeError> {
        let mut pc: usize = 0;
        let mut outcome: Result<(), RuntimeError> = Ok(());
        let initial_threshold = (self.limits.max_objects / 2).clamp(1, 16_384);
        let mut sweep_at = initial_threshold;
        loop {
            if self.stopped || pc >= code.ops.len() {
                break;
            }
            if let Err(error) = self.tick().and_then(|()| self.check_memory()) {
                outcome = Err(error);
                break;
            }
            if self.call_depth == 1 && self.model.live_object_count() > sweep_at {
                self.reclaim_host_objects(frame);
                let live = self.model.live_object_count();
                sweep_at = live
                    .max(initial_threshold)
                    .saturating_add((initial_threshold / 2).max(1))
                    .min(self.limits.max_objects);
            }
            if self.model.live_object_count() > self.limits.max_objects {
                if self.call_depth == 1 {
                    self.reclaim_host_objects(frame);
                }
                if self.model.live_object_count() > self.limits.max_objects {
                    outcome = Err(RuntimeError::ObjectLimitExceeded {
                        limit: self.limits.max_objects,
                    });
                    break;
                }
            }
            let op = &code.ops[pc];
            let step_result = match self.model.poll_cancel_key() {
                Some(1) => Ok(OpOutcome::EndProgram),
                Some(2) => Err(RuntimeError::vba(18, "User interrupt occurred")),
                _ => self.execute_op(frame, code, pc, op),
            };
            match step_result {
                Ok(OpOutcome::Next) => {
                    pc += 1;
                }
                Ok(OpOutcome::Jump(target)) => {
                    if target == usize::MAX {
                        break;
                    }
                    if target >= code.ops.len() {
                        break;
                    }
                    self.jump_to(frame, code, &mut pc, target);
                }
                Ok(OpOutcome::EndProgram) => {
                    self.stopped = true;
                    break;
                }
                Err(error) => {
                    if let Err(fatal) = self.handle_runtime_error(frame, code, pc, error, &mut pc) {
                        outcome = Err(fatal);
                        break;
                    }
                }
            }
        }
        outcome
    }

    #[inline(never)]
    fn finish_procedure(
        &self,
        frame: &Frame,
        code: &CompiledProcedure,
    ) -> Result<Value, RuntimeError> {
        // Copy-out ByRef parameters.
        for (lvalue, cell) in &frame.copy_out {
            let value = cell.borrow().clone();
            lvalue.set(value)?;
        }
        // Return value.
        let result = if matches!(
            code.kind,
            ProcedureKind::Function | ProcedureKind::PropertyGet
        ) {
            let value = frame
                .locals
                .get(&code.name_lower)
                .map_or(Value::Empty, |cell| cell.borrow().clone());
            if matches!(code.return_type, VbaType::Variant) {
                value
            } else {
                value.coerce_to(&code.return_type)?
            }
        } else {
            Value::Empty
        };
        self.check_string_value(&result)?;
        Ok(result)
    }

    fn bind_parameters(
        &mut self,
        frame: &mut Frame,
        prepared: &[PreparedArg],
    ) -> Result<(), RuntimeError> {
        let code = Rc::clone(&frame.code);
        let param_count = code.params.len();
        // Map supplied positional/named args to parameter slots.
        let mut assigned: Vec<Option<&PreparedArg>> = vec![None; param_count];
        let mut next_positional = 0usize;
        let mut param_array_args: Vec<&PreparedArg> = Vec::new();
        for arg in prepared {
            if let Some(name) = &arg.name {
                let lower = name.to_ascii_lowercase();
                let Some(index) = code
                    .params
                    .iter()
                    .position(|param| param.name_lower == lower)
                else {
                    return Err(RuntimeError::vba_error(
                        error_number::NAMED_ARGUMENT_NOT_FOUND,
                    ));
                };
                if code.params[index].param_array {
                    param_array_args.push(arg);
                    continue;
                }
                if assigned[index].is_some() {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        format!("argument '{name}' supplied more than once"),
                    ));
                }
                assigned[index] = Some(arg);
            } else {
                // Positional: advance to next unassigned non-paramarray slot.
                while next_positional < param_count
                    && (assigned[next_positional].is_some()
                        || code.params[next_positional].param_array)
                {
                    if code.params[next_positional].param_array {
                        break;
                    }
                    next_positional += 1;
                }
                if next_positional >= param_count {
                    if let Some(param) = code.params.last()
                        && param.param_array
                    {
                        param_array_args.push(arg);
                        continue;
                    }
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                if code.params[next_positional].param_array {
                    param_array_args.push(arg);
                } else {
                    assigned[next_positional] = Some(arg);
                    next_positional += 1;
                }
            }
        }
        let mut param_array_collected: Vec<Value> = Vec::new();
        for arg in param_array_args {
            let value = match &arg.value {
                Some(value) => value.clone(),
                None => Value::Empty,
            };
            param_array_collected.push(value);
        }
        for (index, param) in code.params.iter().enumerate() {
            if param.param_array {
                let elements = std::mem::take(&mut param_array_collected);
                let cells = elements.len();
                self.check_array_cells(cells)?;
                let value = Value::Array(Rc::new(RefCell::new(VbaArray::from_elements(
                    elements,
                    VbaType::Variant,
                ))));
                self.memory.count_value(&value);
                frame
                    .locals
                    .insert(param.name_lower.clone(), Rc::new(RefCell::new(value)));
                frame.local_types.insert(
                    param.name_lower.clone(),
                    VbaType::Array(Box::new(VbaType::Variant)),
                );
                continue;
            }
            let supplied = assigned[index];
            let cell = if let Some(arg) = supplied {
                match arg.value.as_ref() {
                    Some(value) => value.clone(),
                    None => Value::Missing,
                }
            } else if param.optional {
                match &param.default {
                    Some(default) => default.clone(),
                    None => {
                        if matches!(param.ty, VbaType::Variant) {
                            Value::Missing
                        } else {
                            self.default_value_for_type(&param.ty)
                        }
                    }
                }
            } else {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    format!("argument '{}' is not optional", param.name),
                ));
            };
            let is_omitted = supplied.is_some_and(|arg| arg.value.is_none())
                || (supplied.is_none() && param.optional);
            if !is_omitted && !param.is_array {
                self.check_class(param.declared_class.as_deref(), &cell)?;
            }
            let cell = if !is_omitted
                && param.pass_mode == PassMode::ByRef
                && let Some(arg) = supplied
                && let Some(lvalue) = &arg.lvalue
            {
                if param.is_array || matches!(param.ty, VbaType::Variant) {
                    if let Some(cell) = lvalue.cell() {
                        // Coerce initial value for typed arrays only when the
                        // cell is empty; Typed scalar uses copy-out below.
                        frame
                            .locals
                            .insert(param.name_lower.clone(), Rc::clone(&cell));
                        frame.local_types.insert(
                            param.name_lower.clone(),
                            if param.is_array {
                                VbaType::Array(Box::new(param.ty.clone()))
                            } else {
                                param.ty.clone()
                            },
                        );
                        continue;
                    }
                    if param.is_array {
                        let converted = cell.clone();
                        let temp = Rc::new(RefCell::new(converted));
                        frame.copy_out.push((lvalue.clone(), Rc::clone(&temp)));
                        frame.locals.insert(param.name_lower.clone(), temp);
                        frame.local_types.insert(
                            param.name_lower.clone(),
                            VbaType::Array(Box::new(param.ty.clone())),
                        );
                        continue;
                    }
                }
                let converted = convert_for_slot(cell.clone(), &param.ty)?;
                let temp = Rc::new(RefCell::new(converted));
                frame.copy_out.push((lvalue.clone(), Rc::clone(&temp)));
                temp
            } else {
                // `cell` and `prepared` hold the value. More handles mean that
                // the caller still uses it.
                let cell = self.own_value(cell, 2)?;
                let converted = if param.is_array {
                    match cell {
                        Value::Array(_) | Value::Empty => cell,
                        other => other.coerce_to(&param.ty)?,
                    }
                } else {
                    convert_for_slot(cell, &param.ty)?
                };
                Rc::new(RefCell::new(converted))
            };
            frame.locals.insert(param.name_lower.clone(), cell);
            frame.local_types.insert(
                param.name_lower.clone(),
                if param.is_array {
                    VbaType::Array(Box::new(param.ty.clone()))
                } else {
                    param.ty.clone()
                },
            );
        }
        Ok(())
    }
}
