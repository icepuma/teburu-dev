use super::{
    BTreeMap, COMPILE_MAX_ARRAY_CELLS, CompiledModule, CompiledProcedure, ConstSpec, GlobalDef,
    MethodGroup, ModuleDecl, ModuleKind, ParseError, ParsedModule, ParserLimits, ProcedureKind,
    Program, Rc, RuntimeError, SymbolDiagnostic, SymbolIndex, SymbolSeverity, UdtDecl, UdtDef,
    UdtFieldDef, Value, VbaProject, VbaType, Visibility, auto_new_class, compile_diag,
    compile_procedure, const_eval_expr, error_number, eval_bounds_const, fixed_bounds_cells,
    pick_procedure, resolve_const_type, resolve_type_from_parts, resolve_variable_type,
};

impl Program {
    /// Parses and compiles a single standard module named `Module1`.
    ///
    /// # Errors
    ///
    /// Returns the first [`ParseError`] in `source`.
    pub fn from_source(source: &str) -> Result<Self, ParseError> {
        let module = crate::parser::parse_module_named_structured(
            source,
            Some("Module1"),
            &ParserLimits::default(),
        )?;
        Ok(Self::from_parsed(vec![ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module,
        }]))
    }

    /// Parses and compiles all modules in a [`VbaProject`].
    ///
    /// # Errors
    ///
    /// Returns the first [`ParseError`] encountered across modules.
    pub fn from_project(project: &VbaProject, limits: &ParserLimits) -> Result<Self, ParseError> {
        let parsed = crate::symbols::project_module_results(project, limits, true)
            .map(|(_, result)| result)
            .collect::<Result<_, _>>()?;
        Ok(Self::from_parsed(parsed))
    }

    /// Compiles parsed modules into an immutable program.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    pub fn from_parsed(parsed: Vec<ParsedModule>) -> Self {
        let index = SymbolIndex::from_parsed(&parsed);
        let mut diagnostics: Vec<SymbolDiagnostic> = index
            .diagnostics
            .iter()
            .filter(|diag| diag.severity == SymbolSeverity::Error)
            .cloned()
            .collect();
        let mut modules: Vec<CompiledModule> = parsed.iter().map(CompiledModule::new).collect();
        let mut udt_defs: BTreeMap<String, Rc<UdtDef>> = BTreeMap::new();
        let mut env: BTreeMap<String, Value> = BTreeMap::new();

        // 1. Evaluate enum members (implicit incrementing values).
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Enum(enum_decl) = decl {
                    let mut next_value: i64 = 0;
                    for member in &enum_decl.members {
                        let value = match &member.value {
                            Some(expr) => match const_eval_expr(expr, &env) {
                                Ok(value) => {
                                    if let Ok(number) = value
                                        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                                    {
                                        number
                                    } else {
                                        diagnostics.push(compile_diag(
                                            "vba.compile.non_constant_expression",
                                            format!(
                                                "enum member '{}' value is not an integer",
                                                member.name
                                            ),
                                            &parsed_module.name,
                                            None,
                                            Some(member.span),
                                        ));
                                        next_value
                                    }
                                }
                                Err(detail) => {
                                    diagnostics.push(compile_diag(
                                        "vba.compile.non_constant_expression",
                                        format!("enum member '{}': {detail}", member.name),
                                        &parsed_module.name,
                                        None,
                                        Some(member.span),
                                    ));
                                    next_value
                                }
                            },
                            None => next_value,
                        };
                        next_value = value.saturating_add(1);
                        modules[module_idx]
                            .enum_members
                            .insert(member.name.to_ascii_lowercase(), value);
                        env.insert(member.name.to_ascii_lowercase(), Value::Long(value as i32));
                    }
                }
            }
        }

        // 2. Collect module-level constant specs and evaluate iteratively.
        let mut pending_consts: Vec<(usize, ConstSpec, Visibility)> = Vec::new();
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Const(const_decl) = decl {
                    let visibility = const_decl.visibility.unwrap_or(Visibility::Private);
                    for spec in &const_decl.decls {
                        pending_consts.push((module_idx, spec.clone(), visibility));
                    }
                }
            }
        }
        let mut progress = true;
        while progress {
            progress = false;
            let mut still_pending = Vec::new();
            for (module_idx, spec, visibility) in pending_consts {
                match const_eval_expr(&spec.value, &env) {
                    Ok(value) => {
                        let ty = resolve_const_type(&spec, &modules[module_idx]);
                        let value = match ty {
                            Some(ty) => match value.coerce_to(&ty) {
                                Ok(value) => value,
                                Err(error) => {
                                    diagnostics.push(compile_diag(
                                        "vba.compile.constant_conversion",
                                        format!("constant '{}': {error}", spec.name),
                                        &modules[module_idx].name,
                                        None,
                                        Some(spec.span),
                                    ));
                                    ty.default_value()
                                }
                            },
                            None => value,
                        };
                        let lower = spec.name.to_ascii_lowercase();
                        modules[module_idx]
                            .constants
                            .insert(lower.clone(), (value.clone(), visibility));
                        env.insert(lower, value);
                        progress = true;
                    }
                    Err(_) => still_pending.push((module_idx, spec, visibility)),
                }
            }
            pending_consts = still_pending;
        }
        for (module_idx, spec, _) in pending_consts {
            diagnostics.push(compile_diag(
                "vba.compile.non_constant_expression",
                format!("constant '{}' is not a constant expression", spec.name),
                &modules[module_idx].name,
                None,
                Some(spec.span),
            ));
            let lower = spec.name.to_ascii_lowercase();
            modules[module_idx]
                .constants
                .insert(lower.clone(), (Value::Empty, Visibility::Private));
            env.insert(lower, Value::Empty);
        }

        // 3. Build UDT definitions.
        let mut raw_udts: Vec<(usize, &UdtDecl)> = Vec::new();
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Type(udt) = decl {
                    raw_udts.push((module_idx, udt));
                }
            }
        }
        for (module_idx, udt) in &raw_udts {
            let fields: Vec<UdtFieldDef> = udt
                .fields
                .iter()
                .map(|field| {
                    let ty = resolve_type_from_parts(
                        field.type_name.as_ref(),
                        field.suffix,
                        &field.name,
                        &udt.name,
                        &parsed[*module_idx].name,
                        &modules[*module_idx],
                        &udt_defs,
                    )
                    .unwrap_or(VbaType::Variant);
                    let fixed_bounds = if field.is_array {
                        match &field.bounds {
                            Some(bounds) if !bounds.is_empty() => {
                                match eval_bounds_const(
                                    bounds,
                                    modules[*module_idx].options.base,
                                    &env,
                                ) {
                                    Ok(parsed_bounds) => Some(parsed_bounds),
                                    Err(detail) => {
                                        diagnostics.push(compile_diag(
                                            "vba.compile.constant_required",
                                            format!(
                                                "array field '{}.{}': {detail}",
                                                udt.name, field.name
                                            ),
                                            &modules[*module_idx].name,
                                            None,
                                            Some(field.span),
                                        ));
                                        None
                                    }
                                }
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    UdtFieldDef {
                        name: field.name.clone(),
                        name_lower: field.name.to_ascii_lowercase(),
                        ty,
                        is_array: field.is_array,
                        fixed_bounds,
                    }
                })
                .collect();
            let visibility = udt.visibility.unwrap_or(Visibility::Private);
            let total_cells: usize = fields
                .iter()
                .filter_map(|field| field.fixed_bounds.as_ref())
                .map(|bounds| fixed_bounds_cells(bounds))
                .fold(0usize, usize::saturating_add);
            let fields = if total_cells > COMPILE_MAX_ARRAY_CELLS {
                diagnostics.push(compile_diag(
                    "vba.compile.array_too_large",
                    format!(
                        "UDT '{}' fixed-array fields exceed compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}",
                        udt.name
                    ),
                    &modules[*module_idx].name,
                    None,
                    Some(udt.span),
                ));
                fields
                    .into_iter()
                    .map(|mut field| {
                        field.fixed_bounds = None;
                        field
                    })
                    .collect()
            } else {
                fields
            };
            let def = Rc::new(UdtDef {
                name: udt.name.clone(),
                fields,
                visibility,
            });
            let lower = udt.name.to_ascii_lowercase();
            udt_defs.insert(lower.clone(), Rc::clone(&def));
            modules[*module_idx].udts.insert(lower, def);
        }

        // 4. Build module-level variable definitions.
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            let mut globals = Vec::new();
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Variable(var) = decl {
                    let visibility = var.visibility.unwrap_or(Visibility::Private);
                    for spec in &var.decls {
                        let mut ty = resolve_variable_type(
                            spec,
                            &parsed_module.name,
                            &modules[module_idx],
                            &udt_defs,
                        );
                        if var.is_with_events {
                            ty = VbaType::Object;
                        }
                        let fixed_bounds = if spec.is_array {
                            match &spec.bounds {
                                Some(bounds) if !bounds.is_empty() => {
                                    match eval_bounds_const(
                                        bounds,
                                        modules[module_idx].options.base,
                                        &env,
                                    ) {
                                        Ok(bounds) => Some(bounds),
                                        Err(detail) => {
                                            diagnostics.push(compile_diag(
                                                "vba.compile.constant_required",
                                                format!("array '{}': {detail}", spec.name),
                                                &modules[module_idx].name,
                                                None,
                                                Some(spec.span),
                                            ));
                                            None
                                        }
                                    }
                                }
                                _ => None,
                            }
                        } else {
                            None
                        };
                        globals.push(GlobalDef {
                            auto_new: auto_new_class(spec),
                            declared_class: spec
                                .type_name
                                .as_ref()
                                .map(|t| t.name.to_ascii_lowercase()),
                            name: spec.name.clone(),
                            name_lower: spec.name.to_ascii_lowercase(),
                            ty,
                            is_array: spec.is_array,
                            fixed_bounds,
                            visibility,
                            is_with_events: var.is_with_events,
                            span: spec.span,
                        });
                    }
                }
            }
            let total_global_cells: usize = globals
                .iter()
                .filter_map(|global| global.fixed_bounds.as_ref())
                .map(|bounds| fixed_bounds_cells(bounds))
                .fold(0usize, usize::saturating_add);
            let mut globals = if total_global_cells > COMPILE_MAX_ARRAY_CELLS {
                diagnostics.push(compile_diag(
                    "vba.compile.array_too_large",
                    format!(
                        "module '{}' fixed arrays exceed compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}",
                        parsed_module.name
                    ),
                    &parsed_module.name,
                    None,
                    None,
                ));
                for global in &mut globals {
                    global.fixed_bounds = None;
                }
                globals
            } else {
                globals
            };
            modules[module_idx].globals = std::mem::take(&mut globals);
        }

        // 5. Compile procedures.
        let mut procedures: Vec<Rc<CompiledProcedure>> = Vec::new();
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Procedure(proc) = decl {
                    let (compiled, compile_diags) = compile_procedure(
                        module_idx,
                        parsed_module,
                        proc,
                        &modules[module_idx],
                        &udt_defs,
                        &env,
                    );
                    diagnostics.extend(compile_diags);
                    let index = procedures.len();
                    procedures.push(Rc::new(compiled));
                    let group = modules[module_idx]
                        .methods
                        .entry(proc.name.to_ascii_lowercase())
                        .or_insert_with(MethodGroup::new);
                    match proc.kind {
                        ProcedureKind::Sub | ProcedureKind::Event => {
                            group.sub_indices.push(index);
                        }
                        ProcedureKind::Function => group.function_indices.push(index),
                        ProcedureKind::PropertyGet => group.property_get_indices.push(index),
                        ProcedureKind::PropertyLet => group.property_let_indices.push(index),
                        ProcedureKind::PropertySet => group.property_set_indices.push(index),
                    }
                }
            }
        }

        let has_sheet_change_handlers = modules.iter().any(|module| {
            module.kind == ModuleKind::Document
                && (module.methods.contains_key("workbook_sheetchange")
                    || module.methods.contains_key("worksheet_change"))
        });
        let has_sheet_calculate_handlers = modules.iter().any(|module| {
            module.kind == ModuleKind::Document
                && (module.methods.contains_key("workbook_sheetcalculate")
                    || module.methods.contains_key("worksheet_calculate"))
        });

        Self {
            parsed,
            index,
            modules: modules.into_iter().map(Rc::new).collect(),
            procedures,
            udt_defs,
            diagnostics,
            has_sheet_change_handlers,
            has_sheet_calculate_handlers,
        }
    }

    /// Returns the module/procedure/event symbol index.
    #[must_use]
    pub const fn index(&self) -> &SymbolIndex {
        &self.index
    }

    /// Returns all semantic, sandbox, and compile diagnostics.
    #[must_use]
    pub fn diagnostics(&self) -> &[SymbolDiagnostic] {
        &self.diagnostics
    }

    /// Returns parsed module ASTs in program order.
    #[must_use]
    pub fn parsed_modules(&self) -> &[ParsedModule] {
        &self.parsed
    }

    /// Lists callable procedure names as `Module.Procedure` strings.
    #[must_use]
    pub fn procedure_names(&self) -> Vec<String> {
        self.procedures
            .iter()
            .map(|proc| format!("{}.{}", proc.source_module_name, proc.name))
            .collect()
    }

    pub(super) fn module_index(&self, name: &str) -> Option<usize> {
        self.modules
            .iter()
            .position(|module| module.name_lower == name.to_ascii_lowercase())
    }

    pub(super) fn find_run_procedure(
        &self,
        module_qualifier: Option<&str>,
        name: &str,
    ) -> Result<usize, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if let Some(qualifier) = module_qualifier {
            let Some(module_idx) = self.module_index(qualifier) else {
                return Err(RuntimeError::vba_error(
                    error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                ));
            };
            let group = self.modules[module_idx].methods.get(&lower);
            let Some(group) = group else {
                return Err(RuntimeError::vba_error(
                    error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                ));
            };
            return pick_procedure(group, &self.procedures)
                .ok_or_else(|| RuntimeError::vba_error(error_number::SUB_OR_FUNCTION_NOT_DEFINED));
        }
        let mut same_module_matches = Vec::new();
        let mut other_matches = Vec::new();
        for (module_idx, module) in self.modules.iter().enumerate() {
            if let Some(group) = module.methods.get(&lower) {
                let Some(index) = pick_procedure(group, &self.procedures) else {
                    continue;
                };
                if module_idx == 0 {
                    same_module_matches.push(index);
                } else if self.procedures[index].visibility != Visibility::Private
                    && module.kind != ModuleKind::Class
                {
                    other_matches.push(index);
                } else if module.kind != ModuleKind::Class
                    && self.procedures[index].visibility == Visibility::Private
                {
                    // private procedures in other modules are not host-callable
                }
            }
        }
        if same_module_matches.len() == 1 && other_matches.is_empty() {
            return Ok(same_module_matches[0]);
        }
        if !same_module_matches.is_empty() && other_matches.is_empty() {
            return Ok(same_module_matches[0]);
        }
        if same_module_matches.is_empty() && other_matches.len() == 1 {
            return Ok(other_matches[0]);
        }
        if same_module_matches.is_empty() && other_matches.len() > 1 {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("procedure '{name}' is ambiguous across modules"),
            ));
        }
        if same_module_matches.is_empty() && other_matches.is_empty() {
            // Try any accessible standard/document/form procedure including module 0.
            let mut all = Vec::new();
            for module in &self.modules {
                if module.kind == ModuleKind::Class {
                    continue;
                }
                if let Some(group) = module.methods.get(&lower)
                    && let Some(index) = pick_procedure(group, &self.procedures)
                    && self.procedures[index].visibility != Visibility::Private
                {
                    all.push(index);
                }
            }
            if all.len() == 1 {
                return Ok(all[0]);
            }
            if all.len() > 1 {
                return Err(RuntimeError::vba(
                    error_number::INVALID_CALL,
                    format!("procedure '{name}' is ambiguous across modules"),
                ));
            }
        }
        if same_module_matches.is_empty() && other_matches.is_empty() {
            // Single private module-0 procedure is still callable by host.
            if let Some(group) = self.modules.first().and_then(|m| m.methods.get(&lower))
                && let Some(index) = pick_procedure(group, &self.procedures)
            {
                return Ok(index);
            }
        }
        Err(RuntimeError::vba_error(
            error_number::SUB_OR_FUNCTION_NOT_DEFINED,
        ))
    }
}
