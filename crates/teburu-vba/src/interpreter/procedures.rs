use super::{
    BTreeMap, BTreeSet, COMPILE_MAX_ARRAY_CELLS, CompileCtx, CompiledModule, CompiledProcedure,
    FixupKind, LocalDef, Op, ParamDef, ParsedModule, PassMode, Procedure, Rc, Stmt, StmtKind,
    SymbolDiagnostic, TypeRef, UdtDef, Value, VbaType, auto_new_class, compile_block, compile_diag,
    const_eval_expr, eval_bounds_const, fixed_bounds_cells, resolve_const_type,
    resolve_type_ref_simple,
};

#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
pub(super) fn compile_procedure(
    module_idx: usize,
    parsed_module: &ParsedModule,
    proc: &Procedure,
    module: &CompiledModule,
    udt_defs: &BTreeMap<String, Rc<UdtDef>>,
    global_env: &BTreeMap<String, Value>,
) -> (CompiledProcedure, Vec<SymbolDiagnostic>) {
    let mut diagnostics = Vec::new();
    let mut compile_env = global_env.clone();
    for (name, (value, _)) in &module.constants {
        compile_env.insert(name.clone(), value.clone());
    }
    let mut locals: Vec<LocalDef> = Vec::new();
    let mut local_names: BTreeSet<String> = BTreeSet::new();
    let mut constants: Vec<(String, Value)> = Vec::new();
    let mut const_names: BTreeSet<String> = BTreeSet::new();
    let base = module.options.base;

    let resolve_type = |type_ref: Option<&TypeRef>, suffix: Option<char>| -> VbaType {
        if let Some(type_ref) = type_ref {
            let ty = resolve_type_ref_simple(type_ref);
            if let VbaType::UserDefined(name) = &ty {
                let lower = name.to_ascii_lowercase();
                if module.udts.contains_key(&lower) || udt_defs.contains_key(&lower) {
                    return VbaType::UserDefined(name.clone());
                }
                return VbaType::Object;
            }
            return ty;
        }
        suffix
            .and_then(VbaType::from_suffix)
            .unwrap_or(VbaType::Variant)
    };

    collect_proc_locals(
        &proc.body,
        &proc.name,
        proc.is_static,
        module,
        &mut locals,
        &mut local_names,
        &mut constants,
        &mut const_names,
        &mut compile_env,
        &mut diagnostics,
        &resolve_type,
        base,
    );

    let return_type = resolve_type(proc.return_type.as_ref(), proc.suffix);
    let return_lower = proc.name.to_ascii_lowercase();
    if !local_names.contains(&return_lower) {
        locals.push(LocalDef {
            auto_new: None,
            declared_class: proc
                .return_type
                .as_ref()
                .map(|t| t.name.to_ascii_lowercase()),
            name: proc.name.clone(),
            name_lower: return_lower.clone(),
            ty: return_type.clone(),
            is_array: false,
            fixed_bounds: None,
            is_static: false,
        });
        local_names.insert(return_lower);
    }

    let mut params = Vec::new();
    let mut param_seen = BTreeSet::new();
    for param in &proc.params {
        let ty = resolve_type(param.type_name.as_ref(), param.suffix);
        let default = match &param.default {
            Some(expr) => match const_eval_expr(expr, &compile_env) {
                Ok(value) => Some(match value.coerce_to(&ty) {
                    Ok(value) => value,
                    Err(error) => {
                        diagnostics.push(compile_diag(
                            "vba.compile.constant_conversion",
                            format!("default for parameter '{}': {error}", param.name),
                            &parsed_module.name,
                            Some(&proc.name),
                            Some(param.span),
                        ));
                        ty.default_value()
                    }
                }),
                Err(detail) => {
                    diagnostics.push(compile_diag(
                        "vba.compile.non_constant_expression",
                        format!(
                            "default for parameter '{}' is not constant: {detail}",
                            param.name
                        ),
                        &parsed_module.name,
                        Some(&proc.name),
                        Some(param.span),
                    ));
                    None
                }
            },
            None => None,
        };
        let lower = param.name.to_ascii_lowercase();
        param_seen.insert(lower.clone());
        params.push(ParamDef {
            declared_class: param
                .type_name
                .as_ref()
                .map(|t| t.name.to_ascii_lowercase()),
            name: param.name.clone(),
            name_lower: lower,
            ty,
            is_array: param.is_array,
            pass_mode: param.pass_mode.unwrap_or(PassMode::ByRef),
            optional: param.optional,
            param_array: param.param_array,
            default,
        });
    }
    // Parameters shadow any same-named locals.
    locals.retain(|local| !param_seen.contains(&local.name_lower));
    let local_total_cells: usize = locals
        .iter()
        .filter_map(|local| local.fixed_bounds.as_ref())
        .map(|bounds| fixed_bounds_cells(bounds))
        .fold(0usize, usize::saturating_add);
    if local_total_cells > COMPILE_MAX_ARRAY_CELLS {
        diagnostics.push(compile_diag(
            "vba.compile.array_too_large",
            format!(
                "procedure '{}' fixed arrays exceed compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}",
                proc.name
            ),
            &parsed_module.name,
            Some(&proc.name),
            Some(proc.span),
        ));
        for local in &mut locals {
            local.fixed_bounds = None;
        }
    }

    let mut line_numbers = BTreeMap::new();
    collect_line_number_map(&proc.body, &mut line_numbers);
    let mut ctx = CompileCtx {
        module,
        procedure: &proc.name,
        ops: Vec::new(),
        op_lines: Vec::new(),
        line_numbers,
        current_line: 0,
        with_depth: 0,
        for_depth: 0,
        with_depths: Vec::new(),
        for_depths: Vec::new(),
        labels: BTreeMap::new(),
        fixups: Vec::new(),
        temp_count: 0,
        exit_scopes: Vec::new(),
        diagnostics: Vec::new(),
    };
    compile_block(&mut ctx, &proc.body, module.options.compare);
    diagnostics.append(&mut ctx.diagnostics);
    let finalize_labels = ctx.labels.clone();
    for fixup in std::mem::take(&mut ctx.fixups) {
        let key = fixup.target.key();
        if let Some(target) = finalize_labels.get(&key).copied() {
            if let Some(op) = ctx.ops.get_mut(fixup.op_index) {
                match (&fixup.kind, op) {
                    (FixupKind::Jump, Op::Jump { target: slot })
                    | (FixupKind::GoSub, Op::GoSub { target: slot }) => *slot = target,
                    _ => {}
                }
            }
        } else {
            diagnostics.push(compile_diag(
                "vba.compile.label_not_defined",
                format!("label or line number '{key}' is not defined"),
                &parsed_module.name,
                Some(&proc.name),
                Some(fixup.span),
            ));
            if let Some(op) = ctx.ops.get_mut(fixup.op_index) {
                match &fixup.kind {
                    FixupKind::Jump | FixupKind::GoSub => {
                        *op = Op::InvalidLabel {
                            target: key,
                            span: fixup.span,
                        };
                    }
                }
            }
        }
    }

    let compiled = CompiledProcedure {
        module_idx,
        name: proc.name.clone(),
        name_lower: proc.name.to_ascii_lowercase(),
        kind: proc.kind,
        visibility: proc.visibility,
        is_static: proc.is_static,
        is_default: proc.is_default,
        params,
        locals,
        constants,
        return_type,
        ops: ctx.ops,
        op_lines: ctx.op_lines,
        labels: ctx.labels,
        with_depths: ctx.with_depths,
        for_depths: ctx.for_depths,
        temp_count: ctx.temp_count,
        span: proc.span,
        source_module_name: parsed_module.name.clone(),
    };
    (compiled, diagnostics)
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn collect_proc_locals(
    body: &[Stmt],
    proc_name: &str,
    proc_static: bool,
    module: &CompiledModule,
    locals: &mut Vec<LocalDef>,
    local_names: &mut BTreeSet<String>,
    constants: &mut Vec<(String, Value)>,
    const_names: &mut BTreeSet<String>,
    env: &mut BTreeMap<String, Value>,
    diagnostics: &mut Vec<SymbolDiagnostic>,
    resolve_type: &impl Fn(Option<&TypeRef>, Option<char>) -> VbaType,
    base: u8,
) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Dim { is_static, decls } => {
                for spec in decls {
                    let lower = spec.name.to_ascii_lowercase();
                    if !local_names.insert(lower.clone()) {
                        diagnostics.push(compile_diag(
                            "vba.compile.duplicate_local",
                            format!("duplicate local variable '{}'", spec.name),
                            &module.name,
                            Some(proc_name),
                            Some(spec.span),
                        ));
                        continue;
                    }
                    let ty = resolve_type(spec.type_name.as_ref(), spec.suffix);
                    let fixed_bounds = if spec.is_array {
                        match &spec.bounds {
                            Some(bounds) if !bounds.is_empty() => {
                                match eval_bounds_const(bounds, base, env) {
                                    Ok(bounds) => Some(bounds),
                                    Err(detail) => {
                                        diagnostics.push(compile_diag(
                                            "vba.compile.constant_required",
                                            format!("array '{}': {detail}", spec.name),
                                            &module.name,
                                            Some(proc_name),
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
                    locals.push(LocalDef {
                        auto_new: auto_new_class(spec),
                        declared_class: spec
                            .type_name
                            .as_ref()
                            .map(|t| t.name.to_ascii_lowercase()),
                        name: spec.name.clone(),
                        name_lower: lower,
                        ty,
                        is_array: spec.is_array,
                        fixed_bounds,
                        is_static: proc_static || *is_static,
                    });
                }
            }
            StmtKind::Const(decl) => {
                for spec in &decl.decls {
                    let lower = spec.name.to_ascii_lowercase();
                    if !local_names.insert(lower.clone()) {
                        diagnostics.push(compile_diag(
                            "vba.compile.duplicate_local",
                            format!("duplicate local constant '{}'", spec.name),
                            &module.name,
                            Some(proc_name),
                            Some(spec.span),
                        ));
                        continue;
                    }
                    const_names.insert(lower.clone());
                    let value = match const_eval_expr(&spec.value, env) {
                        Ok(value) => {
                            if let Some(ty) = resolve_const_type(spec, module) {
                                value.coerce_to(&ty).unwrap_or_else(|_| ty.default_value())
                            } else {
                                value
                            }
                        }
                        Err(detail) => {
                            diagnostics.push(compile_diag(
                                "vba.compile.non_constant_expression",
                                format!("local constant '{}': {detail}", spec.name),
                                &module.name,
                                Some(proc_name),
                                Some(spec.span),
                            ));
                            Value::Empty
                        }
                    };
                    env.insert(lower.clone(), value.clone());
                    constants.push((lower, value));
                }
            }
            StmtKind::If(if_stmt) => {
                collect_proc_locals(
                    &if_stmt.then_branch,
                    proc_name,
                    proc_static,
                    module,
                    locals,
                    local_names,
                    constants,
                    const_names,
                    env,
                    diagnostics,
                    resolve_type,
                    base,
                );
                for branch in &if_stmt.else_ifs {
                    collect_proc_locals(
                        &branch.body,
                        proc_name,
                        proc_static,
                        module,
                        locals,
                        local_names,
                        constants,
                        const_names,
                        env,
                        diagnostics,
                        resolve_type,
                        base,
                    );
                }
                collect_proc_locals(
                    &if_stmt.else_branch,
                    proc_name,
                    proc_static,
                    module,
                    locals,
                    local_names,
                    constants,
                    const_names,
                    env,
                    diagnostics,
                    resolve_type,
                    base,
                );
            }
            StmtKind::SelectCase(select) => {
                for clause in &select.cases {
                    collect_proc_locals(
                        &clause.body,
                        proc_name,
                        proc_static,
                        module,
                        locals,
                        local_names,
                        constants,
                        const_names,
                        env,
                        diagnostics,
                        resolve_type,
                        base,
                    );
                }
            }
            StmtKind::For(for_stmt) => collect_proc_locals(
                &for_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::ForEach(for_each) => collect_proc_locals(
                &for_each.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::DoLoop(loop_stmt) => collect_proc_locals(
                &loop_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::While(while_stmt) => collect_proc_locals(
                &while_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::With(with_stmt) => collect_proc_locals(
                &with_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            _ => {}
        }
    }
}

fn collect_line_number_map(body: &[Stmt], map: &mut BTreeMap<u32, i64>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Label(crate::ast::JumpTarget::Line(number)) => {
                let value = i64::try_from(*number).unwrap_or(i64::MAX);
                map.insert(stmt.span.start_line, value);
            }
            StmtKind::If(if_stmt) => {
                collect_line_number_map(&if_stmt.then_branch, map);
                for branch in &if_stmt.else_ifs {
                    collect_line_number_map(&branch.body, map);
                }
                collect_line_number_map(&if_stmt.else_branch, map);
            }
            StmtKind::SelectCase(select) => {
                for clause in &select.cases {
                    collect_line_number_map(&clause.body, map);
                }
            }
            StmtKind::For(for_stmt) => collect_line_number_map(&for_stmt.body, map),
            StmtKind::ForEach(for_each) => collect_line_number_map(&for_each.body, map),
            StmtKind::DoLoop(loop_stmt) => collect_line_number_map(&loop_stmt.body, map),
            StmtKind::While(while_stmt) => collect_line_number_map(&while_stmt.body, map),
            StmtKind::With(with_stmt) => collect_line_number_map(&with_stmt.body, map),
            _ => {}
        }
    }
}
