use super::{
    Expr, ExprKind, Frame, Interpreter, ModuleDecl, ObjectRef, ProcedureKind, RuntimeError, Span,
    Value, denied_builtin, error_number, select_procedure_from_group, stack,
};

/// Target of a call through an unqualified name.
enum NameCall {
    Procedure(usize, Option<ObjectRef>),
    Value(Value),
    Builtin(String),
    Host(String),
}

impl Interpreter {
    pub(super) fn eval_call(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        match &callee.kind {
            ExprKind::Name { name, .. } => self.eval_name_call(frame, name, args, span, allow_sub),
            ExprKind::Member { object, name, bang } => {
                self.eval_member_call(frame, object, name, *bang, args, span, allow_sub)
            }
            ExprKind::WithMember { name, bang } => {
                self.eval_with_member_call(frame, callee, name, *bang, args, allow_sub)
            }
            _ => {
                let callee_value = self.eval_expr(frame, callee)?;
                self.apply_value_call(frame, &callee_value, args, span)
            }
        }
    }

    #[inline(never)]
    fn eval_with_member_call(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        name: &str,
        bang: bool,
        args: &[crate::ast::Arg],
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        let with_value = frame
            .with_stack
            .last()
            .map(|(value, _)| (**value).clone())
            .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
        if let Some((index, this)) =
            self.interface_member(frame, callee, &with_value, name, |group| {
                select_procedure_from_group(group, allow_sub)
            })?
        {
            return self.invoke_with_args(frame, index, args, Some(this));
        }
        self.eval_value_member_call(frame, &with_value, name, bang, args, callee.span, allow_sub)
    }

    #[inline(never)]
    fn eval_name_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        // Arguments and procedures recurse, so the lookup and its error paths
        // live in a separate function.
        match self.resolve_name_call(frame, name, allow_sub)? {
            NameCall::Procedure(index, this) => self.invoke_with_args(frame, index, args, this),
            NameCall::Value(value) => self.apply_value_call(frame, &value, args, span),
            NameCall::Builtin(lower) => self.call_builtin(frame, name, &lower, args, span),
            NameCall::Host(lower) => self.eval_host_name_call(frame, name, &lower, args, span),
        }
    }

    /// Evaluates the arguments and calls the procedure.
    #[inline(never)]
    pub(super) fn invoke_with_args(
        &mut self,
        frame: &mut Frame,
        index: usize,
        args: &[crate::ast::Arg],
        this: Option<ObjectRef>,
    ) -> Result<Value, RuntimeError> {
        let prepared = self.prepare_args(frame, args)?;
        self.invoke_procedure(index, &prepared, this)
    }

    #[inline(never)]
    fn call_builtin(
        &mut self,
        frame: &mut Frame,
        name: &str,
        lower: &str,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let values = self.eval_builtin_args(frame, args)?;
        if lower == "callbyname" {
            // This function runs macro code. Skip the large dispatch frame.
            return self.builtin_call_by_name(&values);
        }
        let result = self.dispatch_builtin(frame, name, lower, values, span)?;
        self.check_string_value(&result)?;
        Ok(result)
    }

    #[inline(never)]
    fn resolve_name_call(
        &mut self,
        frame: &Frame,
        name: &str,
        allow_sub: bool,
    ) -> Result<NameCall, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if lower != "createobject"
            && lower != "getobject"
            && let Some((code, description)) = denied_builtin(&lower)
        {
            return Err(RuntimeError::Denied {
                code,
                construct: name.to_string(),
                detail: format!("{description} is blocked by the VBA sandbox"),
            });
        }
        // Recursive call to the current procedure (function return variable
        // has the same name, but call syntax targets the procedure).
        if lower == frame.code.name_lower
            && let Some(index) = self.program.modules[frame.module_idx]
                .methods
                .get(&lower)
                .and_then(|group| select_procedure_from_group(group, allow_sub))
        {
            return Ok(NameCall::Procedure(index, frame.this_obj.clone()));
        }
        if let Some(cell) = self.find_variable_cell(frame, &lower) {
            return Ok(NameCall::Value(
                self.read_binding(frame, &cell, &lower, None)?,
            ));
        }
        if frame.const_names.contains(&lower) {
            return Ok(NameCall::Value(
                frame.consts.get(&lower).cloned().unwrap_or(Value::Empty),
            ));
        }
        let procedure = match self.find_unqualified_procedure(frame, &lower, allow_sub)? {
            Some(index) => Some((index, frame.this_obj.clone())),
            None => self.find_class_own_member_procedure(frame, &lower),
        };
        if let Some((index, this)) = procedure {
            if !allow_sub && self.program.procedures[index].kind == ProcedureKind::Sub {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Sub '{name}' cannot be used in an expression"),
                ));
            }
            return Ok(NameCall::Procedure(index, this));
        }
        if crate::stdlib::is_builtin_function(&lower) {
            return Ok(NameCall::Builtin(lower));
        }
        if matches!(
            lower.as_str(),
            "range" | "cells" | "sheets" | "worksheets" | "workbooks" | "names" | "load" | "unload"
        ) {
            return Ok(NameCall::Host(lower));
        }
        if self.find_declared_procedure(&lower).is_some() {
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.declare_blocked",
                construct: name.to_string(),
                detail: "external Declare call is blocked in the sandbox".to_string(),
            });
        }
        if crate::symbols::is_host_placeholder(&lower) {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: name.to_string(),
                detail: "host/application object model is not implemented in this slice"
                    .to_string(),
            });
        }
        Err(RuntimeError::vba_error(
            error_number::SUB_OR_FUNCTION_NOT_DEFINED,
        ))
    }

    pub(super) fn find_declared_procedure(&self, lower: &str) -> Option<String> {
        for parsed in &self.program.parsed {
            for decl in &parsed.module.declarations {
                if let ModuleDecl::Declare(external) = decl
                    && external.name.eq_ignore_ascii_case(lower)
                {
                    return Some(external.name.clone());
                }
            }
        }
        None
    }

    pub(super) fn eval_builtin_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<Value>, RuntimeError> {
        self.with_stack(stack::ARGUMENTS, |this| {
            let mut values = Vec::with_capacity(args.len());
            let mut pin = None;
            let multi = args.len() > 1;
            for arg in args {
                if arg.name.is_some() {
                    return Err(RuntimeError::vba_error(
                        error_number::NAMED_ARGUMENT_NOT_FOUND,
                    ));
                }
                match &arg.value {
                    Some(expr) => {
                        let value = this.eval_expr(frame, expr)?;
                        if multi {
                            this.memory.pin_into(&mut pin, &value);
                        }
                        values.push(value);
                    }
                    None => values.push(Value::Missing),
                }
            }
            Ok(values)
        })
    }
}
