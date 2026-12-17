use super::{
    Expr, ExprKind, Frame, Interpreter, ModuleDecl, ProcedureKind, RuntimeError, Span, Value,
    denied_builtin, error_number, select_procedure_from_group,
};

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
                let (with_value, _) = frame
                    .with_stack
                    .last()
                    .cloned()
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                if let Some((index, this)) =
                    self.interface_member(frame, callee, &with_value, name, |group| {
                        select_procedure_from_group(group, allow_sub)
                    })?
                {
                    let prepared = self.prepare_args(frame, args)?;
                    return self.invoke_procedure(index, &prepared, Some(this));
                }
                self.eval_value_member_call(frame, &with_value, name, *bang, args, span, allow_sub)
            }
            _ => {
                let callee_value = self.eval_expr(frame, callee)?;
                self.apply_value_call(frame, &callee_value, args, span)
            }
        }
    }

    fn eval_name_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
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
        if lower == frame.code.name_lower {
            let proc_index = {
                let module = &self.program.modules[frame.module_idx];
                module
                    .methods
                    .get(&lower)
                    .and_then(|group| select_procedure_from_group(group, allow_sub))
            };
            if let Some(proc_index) = proc_index {
                let prepared = self.prepare_args(frame, args)?;
                let result =
                    self.invoke_procedure(proc_index, &prepared, frame.this_obj.clone())?;
                self.check_string_value(&result)?;
                return Ok(result);
            }
        }
        if let Some(cell) = self.find_variable_cell(frame, &lower) {
            let value = self.read_binding(frame, &cell, &lower, None)?;
            return self.apply_value_call(frame, &value, args, span);
        }
        if frame.const_names.contains(&lower) {
            let value = frame.consts.get(&lower).cloned().unwrap_or(Value::Empty);
            return self.apply_value_call(frame, &value, args, span);
        }
        if let Some(proc_index) = self.find_unqualified_procedure(frame, &lower, allow_sub)? {
            let proc = self.program.procedures[proc_index].clone();
            if !allow_sub && proc.kind == ProcedureKind::Sub {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Sub '{name}' cannot be used in an expression"),
                ));
            }
            let prepared = self.prepare_args(frame, args)?;
            let result = self.invoke_procedure(proc_index, &prepared, frame.this_obj.clone())?;
            self.check_string_value(&result)?;
            return Ok(result);
        }
        if let Some((proc_index, this_obj)) = self.find_class_own_member_procedure(frame, &lower) {
            let proc = self.program.procedures[proc_index].clone();
            if !allow_sub && proc.kind == ProcedureKind::Sub {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Sub '{name}' cannot be used in an expression"),
                ));
            }
            let prepared = self.prepare_args(frame, args)?;
            let result = self.invoke_procedure(proc_index, &prepared, this_obj)?;
            self.check_string_value(&result)?;
            return Ok(result);
        }
        if crate::stdlib::is_builtin_function(&lower) {
            let values = self.eval_builtin_args(frame, args)?;
            let result = self.dispatch_builtin(frame, name, &lower, values, span)?;
            self.check_string_value(&result)?;
            return Ok(result);
        }
        if matches!(
            lower.as_str(),
            "range" | "cells" | "sheets" | "worksheets" | "workbooks" | "names" | "load" | "unload"
        ) {
            return self.eval_host_name_call(frame, name, &lower, args, span);
        }
        if let Some(proc_index) = self.find_declared_procedure(&lower) {
            let _ = proc_index;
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
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            if arg.name.is_some() {
                return Err(RuntimeError::vba_error(
                    error_number::NAMED_ARGUMENT_NOT_FOUND,
                ));
            }
            match &arg.value {
                Some(expr) => values.push(self.eval_expr(frame, expr)?),
                None => values.push(Value::Missing),
            }
        }
        Ok(values)
    }
}
