use super::{
    Arc, BTreeMap, BoundExpr, BoundExprKind, CallArg, CallTarget, DIAG_FUNCTION_ARITY,
    DIAG_FUNCTION_UNKNOWN, EvalError, Evaluator, ExcelError, FunctionError, FunctionSymbol,
    Severity, Value,
};

impl Evaluator<'_> {
    pub(super) fn eval_call(
        &mut self,
        callee: Option<&BoundExpr>,
        target: &CallTarget,
        args: &[BoundExpr],
    ) -> Result<Value, EvalError> {
        match target {
            CallTarget::Function(symbol) => self.eval_function_call(symbol, args),
            CallTarget::Local(local) => {
                let callable = self.eval_local_ref(local);
                if let Value::Error(error) = callable {
                    return Ok(Value::Error(error));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let value = self.eval_expr(arg)?;
                    values.push(self.deref_final(value)?);
                }
                self.invoke_lambda(&callable, &values)
            }
            CallTarget::Expression => {
                let Some(callee) = callee else {
                    return Ok(Value::Error(ExcelError::Value));
                };
                let callable = self.eval_expr(callee)?;
                let callable = self.deref_final(callable)?;
                if let Value::Error(error) = callable {
                    return Ok(Value::Error(error));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let value = self.eval_expr(arg)?;
                    values.push(self.deref_final(value)?);
                }
                self.invoke_lambda(&callable, &values)
            }
        }
    }

    fn eval_function_call(
        &mut self,
        symbol: &FunctionSymbol,
        args: &[BoundExpr],
    ) -> Result<Value, EvalError> {
        let resolved = {
            let registry = self.registry;
            let entry = registry
                .lookup(&symbol.canonical_name)
                .or_else(|| registry.lookup(&symbol.raw_name));
            entry.map(|entry| (entry.metadata(), entry.function()))
        };
        let Some((metadata, function)) = resolved else {
            self.push_diag(
                DIAG_FUNCTION_UNKNOWN,
                Severity::Error,
                format!("unknown function '{}'", symbol.raw_name),
            );
            return Ok(Value::Error(ExcelError::Name));
        };
        if !metadata.accepts_arity(args.len()) {
            self.push_diag(
                DIAG_FUNCTION_ARITY,
                Severity::Error,
                format!(
                    "function {} called with {} argument(s); expected {}..{}",
                    metadata.canonical_name,
                    args.len(),
                    metadata.min_args,
                    metadata
                        .max_args
                        .map_or_else(|| "unbounded".to_owned(), |max| max.to_string())
                ),
            );
            return Ok(Value::Error(ExcelError::Value));
        }
        // Include argument time, but count only calls that reach the implementation.
        let start = self
            .profile
            .as_ref()
            .filter(|_| symbol.origin == crate::functions::FunctionOrigin::Builtin)
            .map(|(now, _)| (now(), self.child_ms));
        let call_args: Vec<CallArg<'_>> = match metadata.arg_mode {
            crate::registry::ArgMode::Value => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_expr(arg)?;
                    // Defer only the table read when the remaining arguments
                    // are literals. Keep eager evaluation and error order otherwise.
                    let defer = call_args.len() == 1
                        && self.registry.builtin_only
                        && matches!(metadata.canonical_name.as_str(), "VLOOKUP" | "HLOOKUP")
                        && !matches!(call_args.first(), Some(CallArg::Value(Value::Error(_))))
                        && args.get(2).is_some_and(|arg| matches!(arg.kind, BoundExprKind::Number(n) if n >= 1. && n <= u32::MAX as f64))
                        && args.get(3).is_none_or(|a| {
                            matches!(
                                a.kind,
                                BoundExprKind::Boolean(_)
                                    | BoundExprKind::Missing
                                    | BoundExprKind::Number(_)
                            )
                        })
                        && matches!(&value, Value::Reference(r) if r.single_area().is_some_and(|a| !a.is_single_cell()));
                    let value = if defer {
                        value
                    } else {
                        self.deref_final(value)?
                    };
                    call_args.push(CallArg::Value(value));
                }
                call_args
            }
            crate::registry::ArgMode::Reference => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_expr(arg)?;
                    call_args.push(CallArg::Value(value));
                }
                call_args
            }
            crate::registry::ArgMode::Lazy => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                    } else {
                        call_args.push(CallArg::Lazy(arg));
                    }
                }
                call_args
            }
        };
        let result = function.call(self, &call_args);
        if let Some((start, previous)) = start
            && let Some((now, profile)) = self.profile.as_mut()
        {
            let elapsed = now() - start;
            let own = (elapsed - (self.child_ms - previous)).max(0.);
            self.child_ms = previous + elapsed;
            *profile
                .exclusive_ms
                .entry(symbol.canonical_name.clone())
                .or_default() += own;
            let stat = profile
                .functions
                .entry(symbol.canonical_name.clone())
                .or_default();
            stat.0 += 1;
            stat.1 += elapsed;
        }
        match result {
            Ok(value) => Ok(value),
            Err(FunctionError::Excel(error)) => Ok(Value::Error(error)),
            Err(FunctionError::Eval(error)) => Err(error),
        }
    }

    pub(super) fn invoke_lambda(
        &mut self,
        callable: &Value,
        args: &[Value],
    ) -> Result<Value, EvalError> {
        let closure = match callable {
            Value::Lambda(closure) => Arc::clone(closure),
            Value::Error(error) => return Ok(Value::Error(*error)),
            _ => return Ok(Value::Error(ExcelError::Value)),
        };
        if args.len() > closure.params.len() {
            return Ok(Value::Error(ExcelError::Value));
        }
        self.lambda_depth = self.lambda_depth.saturating_add(1);
        if self.lambda_depth > self.limits.max_formula_depth {
            self.lambda_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let mut param_frame = BTreeMap::new();
        for (index, param) in closure.params.iter().enumerate() {
            let value = args.get(index).cloned().unwrap_or(Value::Missing);
            param_frame.insert(param.id, value);
        }
        let frames = vec![closure.captured.clone(), param_frame];
        let saved = self.replace_context(
            &closure.sheet_id,
            &closure.sheet_name,
            closure.anchor,
            closure.context,
            frames,
        );
        let result = match self.eval_expr(&closure.body) {
            Ok(value) => self.deref_final(value),
            Err(error) => Err(error),
        };
        self.restore_context(saved);
        self.lambda_depth -= 1;
        result
    }
}
