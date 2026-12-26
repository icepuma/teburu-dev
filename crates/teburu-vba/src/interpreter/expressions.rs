use super::{
    BTreeMap, ClassInstance, CollectionInstance, Expr, ExprKind, Frame, Interpreter, Literal,
    ModuleKind, ObjectRef, ObjectSlot, PipeArray, PreparedArg, ProcedureKind, Rc, RefCell,
    RuntimeError, Span, Value, VbaArray, VbaType, Visibility, datetime, denied_builtin,
    error_number, number_literal_to_value, stack,
};

use crate::ast::BinaryOp;

impl Interpreter {
    #[inline(never)]
    pub(super) fn execute_call_statement(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
        span: Span,
    ) -> Result<(), RuntimeError> {
        match &expr.kind {
            ExprKind::Call { callee, args } => {
                self.eval_call(frame, callee, args, expr.span, true)?;
                Ok(())
            }
            ExprKind::Name { name, suffix } => {
                self.execute_name_statement(frame, name, *suffix, span)
            }
            ExprKind::Member { object, name, bang } => {
                self.eval_member_call(frame, object, name, *bang, &[], expr.span, true)?;
                Ok(())
            }
            ExprKind::WithMember { name, bang } => {
                self.execute_with_member_statement(frame, expr, name, *bang)
            }
            _ => {
                let _ = self.eval_expr(frame, expr)?;
                Ok(())
            }
        }
    }

    #[inline(never)]
    fn execute_name_statement(
        &mut self,
        frame: &mut Frame,
        name: &str,
        suffix: Option<char>,
        span: Span,
    ) -> Result<(), RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if let Some((code, description)) = denied_builtin(&lower) {
            return Err(RuntimeError::Denied {
                code,
                construct: name.to_string(),
                detail: format!("{description} is blocked by the VBA sandbox"),
            });
        }
        if let Some(cell) = self.find_variable_cell(frame, &lower) {
            let _ = cell;
            // Bare variable expression statement: evaluate for side
            // effects and discard.
            let _ = self.resolve_name_value(frame, name, suffix, span)?;
            return Ok(());
        }
        if let Some(proc_index) = self.find_unqualified_procedure(frame, &lower, true)? {
            self.invoke_procedure(proc_index, &[], None)?;
            return Ok(());
        }
        if let Some((proc_index, this_obj)) = self.find_class_own_member_procedure(frame, &lower) {
            self.invoke_procedure(proc_index, &[], this_obj)?;
            return Ok(());
        }
        if crate::stdlib::is_builtin_function(&lower) {
            let _ = self.dispatch_builtin(frame, name, &lower, Vec::new(), span)?;
            return Ok(());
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
        if self.program.modules[frame.module_idx].options.explicit {
            return Err(RuntimeError::UndefinedName {
                name: name.to_string(),
            });
        }
        Ok(())
    }

    #[inline(never)]
    fn execute_with_member_statement(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
        name: &str,
        bang: bool,
    ) -> Result<(), RuntimeError> {
        let with_value = frame
            .with_stack
            .last()
            .map(|(value, _)| (**value).clone())
            .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
        if let Some((index, this)) =
            self.interface_member(frame, expr, &with_value, name, |group| {
                super::select_procedure_from_group(group, true)
            })?
        {
            self.invoke_procedure(index, &[], Some(this))?;
        } else {
            self.eval_value_member_call(frame, &with_value, name, bang, &[], expr.span, true)?;
        }
        Ok(())
    }

    pub(crate) fn eval_expr(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
    ) -> Result<Value, RuntimeError> {
        self.tick()?;
        let mut expr = expr;
        while let ExprKind::Paren(inner) = &expr.kind {
            self.tick()?;
            expr = inner;
        }
        let value = self.with_stack(stack::EXPRESSION, |this| this.eval_expr_kind(frame, expr))?;
        self.check_string_value(&value)?;
        Ok(value)
    }

    /// Dispatches one expression node. Each arm calls a separate function: this
    /// function recurses, so its native stack frame must stay small.
    fn eval_expr_kind(&mut self, frame: &mut Frame, expr: &Expr) -> Result<Value, RuntimeError> {
        match &expr.kind {
            ExprKind::Literal(literal) => literal_value(literal),
            ExprKind::Name { name, suffix } => {
                self.resolve_name_value(frame, name, *suffix, expr.span)
            }
            ExprKind::Me => me_value(frame),
            ExprKind::Member { object, name, bang } => {
                self.eval_member(frame, object, name, *bang, expr.span)
            }
            ExprKind::WithMember { name, bang } => self.eval_with_member(frame, expr, name, *bang),
            ExprKind::Call { callee, args } => {
                self.eval_call(frame, callee, args, expr.span, false)
            }
            ExprKind::New { class_name } => self.eval_new(frame, class_name),
            ExprKind::Paren(inner) => self.eval_expr(frame, inner),
            ExprKind::Missing => Ok(Value::Missing),
            ExprKind::Unary { op, operand } => self.eval_unary(frame, *op, operand),
            ExprKind::Binary { .. } => self.eval_binary(frame, expr),
            ExprKind::TypeOfIs { expr, type_name } => self.eval_type_of(frame, expr, type_name),
            ExprKind::Temp(slot) => temp_value(frame, *slot),
        }
    }

    #[inline(never)]
    fn eval_member(
        &mut self,
        frame: &mut Frame,
        object: &Expr,
        name: &str,
        bang: bool,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        if let Some(module_idx) = self.module_qualifier(frame, object) {
            let result = self.read_module_member(frame, module_idx, name, span);
            // Only a missing member falls back to the sheet. Other errors, such
            // as a suspension inside a property, belong to the caller.
            let Err(RuntimeError::Vba { number: 438, .. }) = &result else {
                return result;
            };
            let Some(sheet) = self.sheet_for_module(module_idx) else {
                return result;
            };
            let worksheet = self
                .model
                .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
            let pin = self
                .memory
                .pin_value(&Value::Object(Some(ObjectRef::HostObject(worksheet))));
            let result = self.call_host_object_method(worksheet, Some(name), &[]);
            drop(pin);
            if !matches!(&result, Ok(Value::Object(Some(ObjectRef::HostObject(id)))) if *id == worksheet)
            {
                self.model.release(worksheet);
            }
            return result;
        }
        let base = self.eval_expr(frame, object)?;
        let _pin_base = self.memory.pin_value(&base);
        if let Some((index, this)) = self.interface_member(frame, object, &base, name, |group| {
            group.getter().or_else(|| group.function())
        })? {
            return self.invoke_procedure(index, &[], Some(this));
        }
        let result = self.get_member_value(frame, &base, name, bang);
        if let Value::Object(Some(ObjectRef::HostObject(id))) = &base
            && matches!(
                &result,
                Err(RuntimeError::Unsupported { code, .. })
                    if *code == "vba.object.unsupported_member"
                        || *code == "vba.object.r1c1_unsupported"
            )
        {
            return self.call_host_object_method(*id, Some(name), &[]);
        }
        result
    }

    #[inline(never)]
    fn eval_with_member(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
        name: &str,
        bang: bool,
    ) -> Result<Value, RuntimeError> {
        let with_value = frame
            .with_stack
            .last()
            .map(|(value, _)| (**value).clone())
            .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
        if let Some((index, this)) =
            self.interface_member(frame, expr, &with_value, name, |group| {
                group.getter().or_else(|| group.function())
            })?
        {
            return self.invoke_procedure(index, &[], Some(this));
        }
        self.get_member_value(frame, &with_value, name, bang)
    }

    #[inline(never)]
    fn eval_unary(
        &mut self,
        frame: &mut Frame,
        op: crate::ast::UnaryOp,
        operand: &Expr,
    ) -> Result<Value, RuntimeError> {
        let value = self.eval_expr(frame, operand)?;
        Ok(value.unary(op)?)
    }

    /// Evaluates a left-associative operator chain in a loop, so a long chain
    /// needs no native recursion.
    #[inline(never)]
    fn eval_binary(&mut self, frame: &mut Frame, expr: &Expr) -> Result<Value, RuntimeError> {
        if let ExprKind::Binary { op, left, right } = &expr.kind
            && !matches!(left.kind, ExprKind::Binary { .. })
        {
            let value = self.eval_expr(frame, left)?;
            let _pin = self.memory.pin_value(&value);
            let value = self.apply_binary(frame, &value, op, right)?;
            drop(_pin);
            self.check_string_value(&value)?;
            return Ok(value);
        }
        let mut pending = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary { op, left, right } = &first.kind {
            if !pending.is_empty() {
                self.tick()?;
            }
            pending.push((op, right));
            first = left;
        }
        let mut value = self.eval_expr(frame, first)?;
        while let Some((op, right)) = pending.pop() {
            let _pin = self.memory.pin_value(&value);
            value = self.apply_binary(frame, &value, op, right)?;
            drop(_pin);
            self.check_string_value(&value)?;
        }
        Ok(value)
    }

    #[inline(never)]
    fn apply_binary(
        &mut self,
        frame: &mut Frame,
        left: &Value,
        op: &BinaryOp,
        right: &Expr,
    ) -> Result<Value, RuntimeError> {
        if matches!(op, BinaryOp::AndAlso | BinaryOp::OrElse) {
            let decided = matches!(op, BinaryOp::OrElse);
            if left.to_bool()? == decided {
                return Ok(Value::Bool(decided));
            }
            return Ok(Value::Bool(self.eval_expr(frame, right)?.to_bool()?));
        }
        let right = self.eval_expr(frame, right)?;
        Ok(left.binary(op, &right, self.compare_mode(frame))?)
    }

    #[inline(never)]
    fn eval_type_of(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
        type_name: &str,
    ) -> Result<Value, RuntimeError> {
        let value = self.eval_expr(frame, expr)?;
        let matched = match (&value, type_name.to_ascii_lowercase().as_str()) {
            (Value::Object(None), "nothing")
            | (Value::Object(Some(ObjectRef::Collection(_))), "collection")
            | (Value::Object(Some(_)), "object")
            | (Value::Object(Some(ObjectRef::Err)), "errobject") => true,
            (Value::Object(Some(ObjectRef::Class(id))), class_name) => {
                match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => {
                        instance.class_name.eq_ignore_ascii_case(class_name)
                            || self.program.modules[instance.module_idx]
                                .interfaces
                                .iter()
                                .any(|name| name == class_name)
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        Ok(Value::Bool(matched))
    }

    fn read_module_member(
        &mut self,
        frame: &Frame,
        module_idx: usize,
        name: &str,
        _span: Span,
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        let module = Rc::clone(&self.program.modules[module_idx]);
        if let Some(global) = module
            .globals
            .iter()
            .find(|global| global.name_lower == lower)
        {
            if module_idx != frame.module_idx && global.visibility == Visibility::Private {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("member '{}' is private to module '{}'", name, module.name),
                ));
            }
            if module.kind == ModuleKind::Class {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_REQUIRED,
                    format!(
                        "class field '{}.{}' requires an object instance",
                        module.name, name
                    ),
                ));
            }
            if let Some(cell) = self
                .module_state
                .get(module_idx)
                .and_then(|state| state.vars.get(&lower))
            {
                return self.read_binding(frame, &Rc::clone(cell), &lower, Some(module_idx));
            }
        }
        if let Some((value, visibility)) = module.constants.get(&lower) {
            if module_idx != frame.module_idx && *visibility == Visibility::Private {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("constant '{}' is private to module '{}'", name, module.name),
                ));
            }
            return Ok(value.clone());
        }
        if let Some(value) = module.enum_members.get(&lower) {
            return Ok(Value::Long(*value as i32));
        }
        let this_obj = if module_idx == frame.module_idx {
            frame.this_obj.clone()
        } else {
            None
        };
        if let Some(group) = module.methods.get(&lower)
            && let Some(index) = group
                .function()
                .or_else(|| group.getter())
                .or_else(|| group.sub())
        {
            let proc = self.program.procedures.get(index).cloned();
            if let Some(proc) = proc {
                if module_idx != frame.module_idx && proc.visibility == Visibility::Private {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!(
                            "procedure '{}' is private to module '{}'",
                            name, module.name
                        ),
                    ));
                }
                if proc.kind == ProcedureKind::Sub {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Sub '{name}' cannot be used in an expression"),
                    ));
                }
                return self.invoke_procedure(index, &[], this_obj);
            }
        }
        Err(RuntimeError::vba(
            error_number::OBJECT_UNSUPPORTED,
            format!("module '{}' has no member '{}'", module.name, name),
        ))
    }

    pub(super) fn eval_new(
        &mut self,
        frame: &Frame,
        class_name: &str,
    ) -> Result<Value, RuntimeError> {
        if class_name.eq_ignore_ascii_case("collection") {
            return self.create_collection();
        }
        let Some(module_idx) = self
            .program
            .modules
            .iter()
            .position(|module| module.name_lower == class_name.to_ascii_lowercase())
        else {
            return Err(RuntimeError::vba(
                429,
                format!("cannot create object of class '{class_name}'"),
            ));
        };
        if self.program.modules[module_idx].kind != ModuleKind::Class
            && self.program.modules[module_idx].kind != ModuleKind::Form
        {
            return Err(RuntimeError::vba(
                429,
                format!("module '{class_name}' is not a creatable class"),
            ));
        }
        if self.objects.len() >= self.limits.max_objects {
            return Err(RuntimeError::ObjectLimitExceeded {
                limit: self.limits.max_objects,
            });
        }
        let module = Rc::clone(&self.program.modules[module_idx]);
        self.memory.count_fields(module.globals.len());
        let mut fields = BTreeMap::new();
        let mut field_types = BTreeMap::new();
        let mut field_visibility = BTreeMap::new();
        for global in &module.globals {
            let value = if global.is_array {
                match &global.fixed_bounds {
                    Some(bounds) => {
                        let cells = super::fixed_bounds_cells(bounds);
                        self.check_array_cells(cells)?;
                        VbaArray::new(bounds.clone(), global.ty.clone()).map_or_else(
                            |_| VbaArray::unallocated(global.ty.clone()).pipe_array(),
                            PipeArray::pipe_array,
                        )
                    }
                    None => VbaArray::unallocated(global.ty.clone()).pipe_array(),
                }
            } else {
                self.default_value_for_type(&global.ty)
            };
            fields.insert(global.name_lower.clone(), Rc::new(RefCell::new(value)));
            let slot_type = if global.is_array {
                VbaType::Array(Box::new(global.ty.clone()))
            } else {
                global.ty.clone()
            };
            field_types.insert(global.name_lower.clone(), slot_type);
            field_visibility.insert(global.name_lower.clone(), global.visibility);
        }
        let object_id = self.objects.len();
        self.objects.push(ObjectSlot::Class(ClassInstance {
            module_idx,
            class_name: module.name.clone(),
            fields,
            field_types,
            field_visibility,
            terminated: false,
        }));
        let object_ref = ObjectRef::Class(object_id);
        if let Some(group) = module.methods.get("class_initialize")
            && let Some(proc_index) = group.sub().or_else(|| group.function())
        {
            let _ = frame;
            self.invoke_procedure(proc_index, &[], Some(object_ref.clone()))?;
        }
        Ok(Value::Object(Some(object_ref)))
    }

    fn create_collection(&mut self) -> Result<Value, RuntimeError> {
        if self.objects.len() >= self.limits.max_objects {
            return Err(RuntimeError::ObjectLimitExceeded {
                limit: self.limits.max_objects,
            });
        }
        let id = self.objects.len();
        self.objects
            .push(ObjectSlot::Collection(CollectionInstance::default()));
        Ok(Value::Object(Some(ObjectRef::Collection(id))))
    }

    fn get_member_value(
        &mut self,
        frame: &mut Frame,
        object: &Value,
        name: &str,
        bang: bool,
    ) -> Result<Value, RuntimeError> {
        match object {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let Some(object) = self.model.take_object(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                let prev = self.model.enter_dict_slot(id);
                let result = crate::object_model::get_member(&mut self.model, &object, name)
                    .map_err(crate::object_model::ObjectError::into_runtime);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                result
            }
            Value::Object(Some(ObjectRef::Err)) => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "number" => Ok(Value::Long(self.err.number)),
                    "description" => Ok(Value::String(self.err.description.clone())),
                    "source" => Ok(Value::String(self.err.source.clone())),
                    "helpfile" => Ok(Value::String(self.err.help_file.clone())),
                    "helpcontext" => Ok(Value::Long(self.err.help_context)),
                    "lastdllerror" => Ok(Value::Long(self.err.last_dll_error)),
                    _ => Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Err object has no property '{name}'"),
                    )),
                }
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let lower = name.to_ascii_lowercase();
                if lower == "count" {
                    let Some(ObjectSlot::Collection(collection)) = self.objects.get(*id) else {
                        return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                    };
                    return Ok(Value::Long(collection.len() as i32));
                }
                if bang {
                    return self.collection_get(*id, &Value::String(name.to_string()));
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Collection has no property '{name}'"),
                ))
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_ref = ObjectRef::Class(*id);
                // Field access first.
                let (field_info, module_idx) = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => {
                        let field = instance.fields.get(&name.to_ascii_lowercase()).map(|cell| {
                            (
                                Rc::clone(cell),
                                instance
                                    .field_types
                                    .get(&name.to_ascii_lowercase())
                                    .cloned(),
                                instance
                                    .field_visibility
                                    .get(&name.to_ascii_lowercase())
                                    .copied()
                                    .unwrap_or(Visibility::Private),
                            )
                        });
                        (field, instance.module_idx)
                    }
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                if bang {
                    if let Some((cell, _, _)) = &field_info {
                        return self.read_binding(
                            frame,
                            cell,
                            &name.to_ascii_lowercase(),
                            Some(module_idx),
                        );
                    }
                    if let Some(default_get) = self.default_property_getter(module_idx) {
                        let prepared = vec![PreparedArg {
                            name: None,
                            value: Some(Value::String(name.to_string())),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        }];
                        return self.invoke_procedure(default_get, &prepared, Some(object_ref));
                    }
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("object has no member '{name}'"),
                    ));
                }
                if let Some((cell, _ty, visibility)) = field_info {
                    if !self.class_member_accessible(frame, module_idx, visibility, *id) {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("field '{name}' is private"),
                        ));
                    }
                    return self.read_binding(
                        frame,
                        &cell,
                        &name.to_ascii_lowercase(),
                        Some(module_idx),
                    );
                }
                let lower = name.to_ascii_lowercase();
                let group = self.class_method_group_with_implements(module_idx, &lower);
                if let Some(group) = group {
                    if let Some(index) = group.getter().or_else(|| group.function()) {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, *id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("member '{name}' is private"),
                            ));
                        }
                        return self.invoke_procedure(index, &[], Some(object_ref));
                    }
                    if group.sub().is_some() {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("Sub '{name}' cannot be used as a value"),
                        ));
                    }
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no property or field '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let borrowed = udt.borrow();
                let field = borrowed
                    .fields
                    .get(&name.to_ascii_lowercase())
                    .ok_or_else(|| {
                        RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("UDT '{}' has no field '{}'", borrowed.type_name, name),
                        )
                    })?;
                Ok(field.value.clone())
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                format!("value has no member '{name}'"),
            )),
        }
    }
}

#[inline(never)]
fn literal_value(literal: &Literal) -> Result<Value, RuntimeError> {
    Ok(match literal {
        Literal::Number(number) => number_literal_to_value(number)?,
        Literal::String(text) => Value::String(text.clone()),
        Literal::DateLiteral(text) => {
            Value::Date(datetime::parse_date_text(text).ok_or_else(|| {
                RuntimeError::vba(
                    error_number::TYPE_MISMATCH,
                    format!("invalid date literal '#{text}#'"),
                )
            })?)
        }
        Literal::Bool(value) => Value::Bool(*value),
        Literal::Empty => Value::Empty,
        Literal::Null => Value::Null,
        Literal::Nothing => Value::Object(None),
    })
}

#[inline(never)]
fn me_value(frame: &Frame) -> Result<Value, RuntimeError> {
    frame
        .this_obj
        .clone()
        .map(|object| Value::Object(Some(object)))
        .ok_or_else(|| {
            RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "Me is only valid inside a class module",
            )
        })
}

#[inline(never)]
fn temp_value(frame: &Frame, slot: usize) -> Result<Value, RuntimeError> {
    frame
        .temps
        .get(slot)
        .map(|cell| cell.borrow().clone())
        .ok_or_else(|| RuntimeError::vba(error_number::INVALID_CALL, "temporary slot out of range"))
}
