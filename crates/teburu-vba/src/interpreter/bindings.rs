use super::{
    Expr, ExprKind, Frame, Interpreter, ModuleKind, ObjectRef, ObjectSlot, ProcedureKind, Rc,
    RefCell, RuntimeError, Span, Value, VbaType, Visibility, denied_builtin, error_number,
    module_global_type, select_procedure_from_group,
};

#[inline]
pub(super) fn with_ascii_lower<R>(name: &str, f: impl FnOnce(&str) -> R) -> R {
    let bytes = name.as_bytes();
    if !bytes.iter().any(u8::is_ascii_uppercase) {
        return f(name);
    }
    if bytes.len() <= 64 && bytes.is_ascii() {
        let mut buf = [0u8; 64];
        for (dst, &src) in buf.iter_mut().zip(bytes) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) {
            return f(lower);
        }
    }
    let owned = name.to_ascii_lowercase();
    f(&owned)
}

impl Interpreter {
    pub(super) fn find_variable_cell(
        &self,
        frame: &Frame,
        name_lower: &str,
    ) -> Option<Rc<RefCell<Value>>> {
        if let Some(cell) = frame.locals.get(name_lower) {
            return Some(Rc::clone(cell));
        }
        if let Some(ObjectRef::Class(id)) = &frame.this_obj
            && let Some(ObjectSlot::Class(instance)) = self.objects.get(*id)
            && let Some(cell) = instance.fields.get(name_lower)
        {
            return Some(Rc::clone(cell));
        }
        if let Some(cell) = self
            .module_state
            .get(frame.module_idx)
            .and_then(|state| state.vars.get(name_lower))
        {
            return Some(Rc::clone(cell));
        }
        // Public/Friend globals in other non-class modules.
        for (module_idx, module) in self.program.modules.iter().enumerate() {
            if module_idx == frame.module_idx || module.kind == ModuleKind::Class {
                continue;
            }
            if let Some(global) = module
                .globals
                .iter()
                .find(|global| global.name_lower == *name_lower)
            {
                if global.visibility == Visibility::Private {
                    continue;
                }
                if let Some(cell) = self
                    .module_state
                    .get(module_idx)
                    .and_then(|state| state.vars.get(name_lower))
                {
                    return Some(Rc::clone(cell));
                }
            }
        }
        None
    }

    pub(super) fn variable_type(&self, frame: &Frame, name_lower: &str) -> VbaType {
        if let Some(ty) = frame.local_types.get(name_lower) {
            return ty.clone();
        }
        if let Some(ObjectRef::Class(id)) = &frame.this_obj
            && let Some(ObjectSlot::Class(instance)) = self.objects.get(*id)
            && let Some(ty) = instance.field_types.get(name_lower)
        {
            return ty.clone();
        }
        if let Some(ty) = module_global_type(&self.program.modules[frame.module_idx], name_lower) {
            return ty;
        }
        for (module_idx, module) in self.program.modules.iter().enumerate() {
            if module_idx == frame.module_idx || module.kind == ModuleKind::Class {
                continue;
            }
            if let Some(global) = module
                .globals
                .iter()
                .find(|global| global.name_lower == *name_lower)
                && global.visibility != Visibility::Private
            {
                return if global.is_array {
                    VbaType::Array(Box::new(global.ty.clone()))
                } else {
                    global.ty.clone()
                };
            }
        }
        VbaType::Variant
    }

    pub(super) fn resolve_variable_cell(
        &self,
        frame: &mut Frame,
        name: &str,
        suffix: Option<char>,
        create_if_implicit: bool,
    ) -> Result<Rc<RefCell<Value>>, RuntimeError> {
        with_ascii_lower(name, |lower| {
            self.resolve_variable_cell_lower(frame, name, lower, suffix, create_if_implicit)
        })
    }

    pub(super) fn resolve_variable_cell_lower(
        &self,
        frame: &mut Frame,
        name: &str,
        lower: &str,
        suffix: Option<char>,
        create_if_implicit: bool,
    ) -> Result<Rc<RefCell<Value>>, RuntimeError> {
        if frame.const_names.is_empty()
            && let Some(cell) = frame.locals.get(lower)
        {
            return Ok(Rc::clone(cell));
        }
        if self.is_constant_name(frame, lower) {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("cannot assign to constant '{name}'"),
            ));
        }
        if let Some(cell) = self.find_variable_cell(frame, lower) {
            return Ok(cell);
        }
        let module = &self.program.modules[frame.module_idx];
        if !create_if_implicit || module.options.explicit {
            return Err(RuntimeError::UndefinedName { name: name.into() });
        }
        let ty = suffix
            .and_then(VbaType::from_suffix)
            .or_else(|| module.default_types.get(&lower.chars().next()?).cloned())
            .unwrap_or(VbaType::Variant);
        let cell = Rc::new(RefCell::new(ty.default_value()));
        self.memory.add_local(&cell);
        let key = lower.to_string();
        frame.locals.insert(key.clone(), Rc::clone(&cell));
        frame.local_types.insert(key, ty);
        Ok(cell)
    }

    pub(super) fn is_constant_name(&self, frame: &Frame, lower: &str) -> bool {
        if frame.const_names.contains(lower) {
            return true;
        }
        if self.program.modules[frame.module_idx]
            .constants
            .contains_key(lower)
        {
            return true;
        }
        self.program.modules[frame.module_idx]
            .enum_members
            .contains_key(lower)
    }

    pub(super) fn module_qualifier(&self, frame: &Frame, expr: &Expr) -> Option<usize> {
        let ExprKind::Name { name, .. } = &expr.kind else {
            return None;
        };
        with_ascii_lower(name, |lower| {
            if self.model.form(lower).is_some() {
                return None;
            }
            if frame.locals.contains_key(lower)
                || frame.const_names.contains(lower)
                || self.find_variable_cell(frame, lower).is_some()
                || self.is_constant_name(frame, lower)
                || crate::stdlib::is_builtin_name(lower)
                || crate::stdlib::intrinsic_constant(lower).is_some()
            {
                return None;
            }
            self.program.module_index(name)
        })
    }

    // Instantiate on read, never on a Set target. Setting Nothing re-arms the declaration.
    pub(super) fn read_binding(
        &mut self,
        frame: &Frame,
        cell: &Rc<RefCell<Value>>,
        lower: &str,
        owner: Option<usize>,
    ) -> Result<Value, RuntimeError> {
        let current = cell.borrow().clone();
        if !matches!(current, Value::Object(None)) {
            return Ok(current);
        }
        let class = if owner.is_none() && frame.locals.contains_key(lower) {
            frame
                .code
                .locals
                .iter()
                .find(|var| var.name_lower == lower)
                .and_then(|var| var.auto_new.clone())
        } else {
            let module = owner
                .or_else(|| {
                    self.module_state.iter().position(|state| {
                        state.vars.get(lower).is_some_and(|c| Rc::ptr_eq(c, cell))
                    })
                })
                .unwrap_or(frame.module_idx);
            self.program.modules[module]
                .globals
                .iter()
                .find(|var| var.name_lower == lower)
                .and_then(|var| var.auto_new.clone())
        };
        let Some(class) = class else {
            return Ok(current);
        };
        let instance = self.eval_new(frame, &class)?;
        *cell.borrow_mut() = instance.clone();
        Ok(instance)
    }

    pub(super) fn resolve_name_value(
        &mut self,
        frame: &mut Frame,
        name: &str,
        suffix: Option<char>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        with_ascii_lower(name, |lower| {
            if let Some(cell) = self.find_variable_cell(frame, lower) {
                return self.read_binding(frame, &cell, lower, None);
            }
            if let Some(value) = frame.consts.get(lower) {
                return Ok(value.clone());
            }
            if let Some((value, _)) = self.program.modules[frame.module_idx].constants.get(lower) {
                return Ok(value.clone());
            }
            if let Some(value) = self.program.modules[frame.module_idx]
                .enum_members
                .get(lower)
            {
                return Ok(Value::Long(*value as i32));
            }
            for (module_idx, module) in self.program.modules.iter().enumerate() {
                if module_idx == frame.module_idx {
                    continue;
                }
                if let Some((value, visibility)) = module.constants.get(lower)
                    && *visibility != Visibility::Private
                {
                    return Ok(value.clone());
                }
                if let Some(value) = module.enum_members.get(lower) {
                    return Ok(Value::Long(*value as i32));
                }
                if module.kind != ModuleKind::Class
                    && let Some(global) = module
                        .globals
                        .iter()
                        .find(|global| global.name_lower == lower)
                    && global.visibility != Visibility::Private
                    && let Some(cell) = self
                        .module_state
                        .get(module_idx)
                        .and_then(|state| state.vars.get(lower))
                {
                    return Ok(cell.borrow().clone());
                }
            }
            if let Some(value) = crate::stdlib::intrinsic_constant(lower) {
                return Ok(value);
            }
            if lower == "err" {
                return Ok(Value::Object(Some(ObjectRef::Err)));
            }
            if self.model.form(lower).is_some()
                && let Some(value) = self.allocate_builtin_object(lower)
            {
                return Ok(value);
            }
            if self.model.is_enabled()
                && let Some(sheet) = self.model.resolve_sheet(name)
            {
                let index = self
                    .model
                    .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
                return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
            }
            if denied_builtin(lower).is_some() {
                let (code, description) = denied_builtin(lower).expect("checked");
                return Err(RuntimeError::Denied {
                    code,
                    construct: name.to_string(),
                    detail: format!("{description} is blocked by the VBA sandbox"),
                });
            }
            // Zero-argument user procedure in scope.
            if let Some(proc_index) = self.find_unqualified_procedure(frame, lower, false)? {
                let proc = self.program.procedures[proc_index].clone();
                if proc.kind == ProcedureKind::Function || proc.kind == ProcedureKind::PropertyGet {
                    return self.invoke_procedure(proc_index, &[], None);
                }
            }
            if crate::stdlib::is_builtin_function(lower) {
                return self.dispatch_builtin(frame, name, lower, Vec::new(), span);
            }
            if let Some((proc_index, this_obj)) = self.find_class_own_member_procedure(frame, lower)
            {
                let proc = self.program.procedures[proc_index].clone();
                if matches!(
                    proc.kind,
                    ProcedureKind::Function | ProcedureKind::PropertyGet
                ) {
                    return self.invoke_procedure(proc_index, &[], this_obj);
                }
            }
            if crate::symbols::is_host_placeholder(lower) {
                if let Some(value) = self.allocate_builtin_object(lower) {
                    return Ok(value);
                }
                return Ok(Value::Object(Some(ObjectRef::Host(name.to_string()))));
            }
            if self.program.modules[frame.module_idx].options.explicit {
                return Err(RuntimeError::UndefinedName {
                    name: name.to_string(),
                });
            }
            let cell = self.resolve_variable_cell_lower(frame, name, lower, suffix, true)?;
            Ok(cell.borrow().clone())
        })
    }

    pub(crate) fn allocate_builtin_object(&mut self, lower: &str) -> Option<Value> {
        use crate::object_model::{CollectionKind, HostObject};
        if !self.model.is_enabled() {
            return None;
        }
        let object = match lower {
            "application" => HostObject::Application,
            "activeworkbook" => return Some(self.model.active_book()),
            "thisworkbook" => HostObject::Workbook,
            "activechart" => return Some(self.model.active_chart()),
            "activesheet" => {
                let sheet = self.model.active_sheet_name();
                HostObject::Worksheet { name: sheet }
            }
            "workbooks" => HostObject::Collection {
                kind: CollectionKind::Workbooks,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "worksheets" => HostObject::Collection {
                kind: CollectionKind::Worksheets,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "sheets" => HostObject::Collection {
                kind: CollectionKind::Sheets,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "names" => HostObject::Collection {
                kind: CollectionKind::Names,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "worksheetfunction" => HostObject::WorksheetFunction,
            _ => {
                if let Some(definition) = self.model.form(lower) {
                    HostObject::Form {
                        name: definition.name.clone(),
                    }
                } else {
                    let module = self.program.modules.iter().find(|module| {
                        module.kind == ModuleKind::Form && module.name_lower == lower
                    })?;
                    HostObject::Form {
                        name: module.name.clone(),
                    }
                }
            }
        };
        let index = self.model.alloc(object);
        Some(Value::Object(Some(ObjectRef::HostObject(index))))
    }

    pub(super) fn find_unqualified_procedure(
        &self,
        frame: &Frame,
        lower: &str,
        allow_sub: bool,
    ) -> Result<Option<usize>, RuntimeError> {
        let current_idx = frame.module_idx;
        let module = &self.program.modules[current_idx];
        if let Some(group) = module.methods.get(lower) {
            if let Some(index) = select_procedure_from_group(group, allow_sub) {
                return Ok(Some(index));
            }
            if group.any().is_some() {
                return Ok(None);
            }
        }
        let mut matches = Vec::new();
        for (module_idx, other) in self.program.modules.iter().enumerate() {
            if module_idx == current_idx || other.kind == ModuleKind::Class {
                continue;
            }
            if let Some(group) = other.methods.get(lower)
                && let Some(index) = select_procedure_from_group(group, allow_sub)
                && self.program.procedures[index].visibility != Visibility::Private
            {
                matches.push(index);
            }
        }
        if matches.len() > 1 {
            let proc = self.program.procedures[matches[0]].clone();
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("procedure '{}' is ambiguous across modules", proc.name),
            ));
        }
        Ok(matches.first().copied())
    }

    pub(super) fn find_class_own_member_procedure(
        &self,
        frame: &Frame,
        lower: &str,
    ) -> Option<(usize, Option<ObjectRef>)> {
        let this_obj = frame.this_obj.clone()?;
        let ObjectRef::Class(id) = &this_obj else {
            return None;
        };
        let Some(ObjectSlot::Class(instance)) = self.objects.get(*id) else {
            return None;
        };
        let module = &self.program.modules[instance.module_idx];
        let group = module.methods.get(lower)?;
        let index = group
            .function()
            .or_else(|| group.sub())
            .or_else(|| group.getter())?;
        Some((index, Some(this_obj)))
    }
}
