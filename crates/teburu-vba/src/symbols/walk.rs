use super::{
    BodyContext, CaseClause, CasePattern, Expr, ExprKind, ExprRole, ForEachStmt, ForStmt, IfStmt,
    ModuleKind, Resolution, SelectCaseStmt, Span, Stmt, StmtKind, SymbolDiagnostic, SymbolIndex,
    SymbolSeverity, Visibility, denied_builtin, is_host_placeholder, is_intrinsic_name,
};

impl SymbolIndex {
    pub(super) fn walk_body(
        &self,
        body: &[Stmt],
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        for stmt in body {
            self.walk_stmt(stmt, ctx, diagnostics);
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn walk_stmt(
        &self,
        stmt: &Stmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        match &stmt.kind {
            StmtKind::Assign { target, value, .. } => {
                self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
                self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
            }
            StmtKind::Call(expr) => {
                if let ExprKind::Name { name, .. } = &expr.kind {
                    let lower = name.to_ascii_lowercase();
                    if !ctx.locals.names.contains(&lower) && !ctx.module_vars.contains(&lower) {
                        self.walk_call_callee(expr, stmt.span, ctx, diagnostics);
                    } else {
                        self.walk_expr(expr, ctx, diagnostics, ExprRole::CallStatement);
                    }
                } else {
                    self.walk_expr(expr, ctx, diagnostics, ExprRole::CallStatement);
                }
            }
            StmtKind::Dim { decls, .. } => {
                for spec in decls {
                    if let Some(type_ref) = &spec.type_name {
                        self.check_type_ref(type_ref, ctx, diagnostics);
                    }
                    if let Some(bounds) = &spec.bounds {
                        for bound in bounds {
                            if let Some(lower) = &bound.lower {
                                self.walk_expr(lower, ctx, diagnostics, ExprRole::Value);
                            }
                            self.walk_expr(&bound.upper, ctx, diagnostics, ExprRole::Value);
                        }
                    }
                }
            }
            StmtKind::Const(decl) => {
                for spec in &decl.decls {
                    if let Some(type_ref) = &spec.type_name {
                        self.check_type_ref(type_ref, ctx, diagnostics);
                    }
                    self.walk_expr(&spec.value, ctx, diagnostics, ExprRole::Value);
                }
            }
            StmtKind::ReDim { decls, .. } => {
                for decl in decls {
                    if ctx.explicit && !ctx.is_declared(&decl.name) {
                        diagnostics.push(SymbolDiagnostic::new(
                            "vba.semantic.undeclared_identifier",
                            SymbolSeverity::Error,
                            format!("variable '{}' is not declared (Option Explicit)", decl.name),
                            ctx.module,
                            ctx.procedure,
                            Some(decl.span),
                        ));
                    }
                    for bound in &decl.bounds {
                        if let Some(lower) = &bound.lower {
                            self.walk_expr(lower, ctx, diagnostics, ExprRole::Value);
                        }
                        self.walk_expr(&bound.upper, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            StmtKind::Erase { targets } => {
                for target in targets {
                    self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
                }
            }
            StmtKind::If(if_stmt) => self.walk_if(if_stmt, ctx, diagnostics),
            StmtKind::SelectCase(select) => self.walk_select(select, ctx, diagnostics),
            StmtKind::For(for_stmt) => self.walk_for(for_stmt, ctx, diagnostics),
            StmtKind::ForEach(for_each) => self.walk_for_each(for_each, ctx, diagnostics),
            StmtKind::DoLoop(loop_stmt) => {
                if let Some((_, condition)) = &loop_stmt.pre_condition {
                    self.walk_expr(condition, ctx, diagnostics, ExprRole::Value);
                }
                self.walk_body(&loop_stmt.body, ctx, diagnostics);
                if let Some((_, condition)) = &loop_stmt.post_condition {
                    self.walk_expr(condition, ctx, diagnostics, ExprRole::Value);
                }
            }
            StmtKind::While(while_stmt) => {
                self.walk_expr(&while_stmt.condition, ctx, diagnostics, ExprRole::Value);
                self.walk_body(&while_stmt.body, ctx, diagnostics);
            }
            StmtKind::With(with_stmt) => {
                self.walk_expr(&with_stmt.expr, ctx, diagnostics, ExprRole::Value);
                self.walk_body(&with_stmt.body, ctx, diagnostics);
            }
            StmtKind::Exit(_)
            | StmtKind::GoTo(_)
            | StmtKind::GoSub(_)
            | StmtKind::Return
            | StmtKind::Label(_)
            | StmtKind::OnError(_)
            | StmtKind::Resume(_)
            | StmtKind::End => {}
            StmtKind::Error(expr) => self.walk_expr(expr, ctx, diagnostics, ExprRole::Value),
            StmtKind::File(file_stmt) => self.walk_file_stmt(file_stmt, ctx, diagnostics),
            StmtKind::RaiseEvent { args, .. } => {
                for arg in args {
                    if let Some(value) = &arg.value {
                        self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            StmtKind::Unsupported { operation, .. } => {
                if matches!(
                    operation.as_str(),
                    "open"
                        | "close"
                        | "print"
                        | "write"
                        | "input"
                        | "line"
                        | "kill"
                        | "mkdir"
                        | "rmdir"
                        | "chdir"
                        | "filecopy"
                        | "name"
                        | "seek"
                        | "reset"
                        | "lock"
                        | "unlock"
                ) {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.capability.file_statement_gated",
                        SymbolSeverity::Warning,
                        format!(
                            "file statement '{operation}' requires the VFS capability bridge and is unavailable in this slice"
                        ),
                        ctx.module,
                        ctx.procedure,
                        Some(stmt.span),
                    ));
                } else if operation == "raiseevent" {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.semantic.unsupported_raise_event",
                        SymbolSeverity::Warning,
                        "RaiseEvent is not implemented in this slice",
                        ctx.module,
                        ctx.procedure,
                        Some(stmt.span),
                    ));
                }
            }
        }
    }

    fn walk_file_stmt(
        &self,
        file_stmt: &crate::ast::FileStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        use crate::ast::FileStmt;
        match file_stmt {
            FileStmt::Open {
                path,
                number,
                record_len,
                ..
            } => {
                self.walk_expr(path, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                if let Some(record_len) = record_len {
                    self.walk_expr(record_len, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Close { numbers } => {
                for number in numbers {
                    self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Print { number, items } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                for item in items {
                    if let Some(expr) = &item.expr {
                        self.walk_expr(expr, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            FileStmt::Write { number, items } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                for item in items {
                    self.walk_expr(item, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Input { number, targets } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                for target in targets {
                    self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
                }
            }
            FileStmt::LineInput { number, target } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
            }
            FileStmt::Get {
                number,
                record,
                target,
            } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                if let Some(record) = record {
                    self.walk_expr(record, ctx, diagnostics, ExprRole::Value);
                }
                self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
            }
            FileStmt::Put {
                number,
                record,
                value,
            } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                if let Some(record) = record {
                    self.walk_expr(record, ctx, diagnostics, ExprRole::Value);
                }
                self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Lock {
                number, start, end, ..
            } => {
                for expr in std::iter::once(number).chain(start).chain(end) {
                    self.walk_expr(expr, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Seek { number, position } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(position, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Kill { path }
            | FileStmt::MkDir { path }
            | FileStmt::RmDir { path }
            | FileStmt::ChDir { path } => {
                self.walk_expr(path, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::ChDrive { drive } => {
                self.walk_expr(drive, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::FileCopy {
                source,
                destination,
            } => {
                self.walk_expr(source, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(destination, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Name { old_path, new_path } => {
                self.walk_expr(old_path, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(new_path, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Reset => {}
            FileStmt::Unsupported { operation, .. } => {
                diagnostics.push(SymbolDiagnostic::new(
                    "vba.capability.file_statement_unsupported",
                    SymbolSeverity::Warning,
                    format!("file statement '{operation}' is not supported by the VFS"),
                    ctx.module,
                    ctx.procedure,
                    None,
                ));
            }
        }
    }

    fn walk_if(
        &self,
        if_stmt: &IfStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        self.walk_expr(&if_stmt.condition, ctx, diagnostics, ExprRole::Value);
        self.walk_body(&if_stmt.then_branch, ctx, diagnostics);
        for branch in &if_stmt.else_ifs {
            self.walk_expr(&branch.condition, ctx, diagnostics, ExprRole::Value);
            self.walk_body(&branch.body, ctx, diagnostics);
        }
        self.walk_body(&if_stmt.else_branch, ctx, diagnostics);
    }

    fn walk_select(
        &self,
        select: &SelectCaseStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        self.walk_expr(&select.expr, ctx, diagnostics, ExprRole::Value);
        for clause in &select.cases {
            self.walk_case_clause(clause, ctx, diagnostics);
        }
    }

    fn walk_case_clause(
        &self,
        clause: &CaseClause,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        for pattern in &clause.patterns {
            match pattern {
                CasePattern::Value(expr) => {
                    self.walk_expr(expr, ctx, diagnostics, ExprRole::Value);
                }
                CasePattern::Range { lower, upper } => {
                    self.walk_expr(lower, ctx, diagnostics, ExprRole::Value);
                    self.walk_expr(upper, ctx, diagnostics, ExprRole::Value);
                }
                CasePattern::Is { operand, .. } => {
                    self.walk_expr(operand, ctx, diagnostics, ExprRole::Value);
                }
            }
        }
        self.walk_body(&clause.body, ctx, diagnostics);
    }

    fn walk_for(
        &self,
        for_stmt: &ForStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        if ctx.explicit && !ctx.is_declared(&for_stmt.variable) {
            diagnostics.push(SymbolDiagnostic::new(
                "vba.semantic.undeclared_identifier",
                SymbolSeverity::Error,
                format!(
                    "loop variable '{}' is not declared (Option Explicit)",
                    for_stmt.variable
                ),
                ctx.module,
                ctx.procedure,
                Some(for_stmt.span),
            ));
        }
        self.walk_expr(&for_stmt.start, ctx, diagnostics, ExprRole::Value);
        self.walk_expr(&for_stmt.end, ctx, diagnostics, ExprRole::Value);
        if let Some(step) = &for_stmt.step {
            self.walk_expr(step, ctx, diagnostics, ExprRole::Value);
        }
        self.walk_body(&for_stmt.body, ctx, diagnostics);
    }

    fn walk_for_each(
        &self,
        for_each: &ForEachStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        if ctx.explicit && !ctx.is_declared(&for_each.variable) {
            diagnostics.push(SymbolDiagnostic::new(
                "vba.semantic.undeclared_identifier",
                SymbolSeverity::Error,
                format!(
                    "loop variable '{}' is not declared (Option Explicit)",
                    for_each.variable
                ),
                ctx.module,
                ctx.procedure,
                Some(for_each.span),
            ));
        }
        self.walk_expr(&for_each.collection, ctx, diagnostics, ExprRole::Value);
        self.walk_body(&for_each.body, ctx, diagnostics);
    }

    fn walk_expr(
        &self,
        expr: &Expr,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
        role: ExprRole,
    ) {
        match &expr.kind {
            ExprKind::Literal(_)
            | ExprKind::Me
            | ExprKind::Missing
            | ExprKind::Temp(_)
            | ExprKind::WithMember { .. } => {}
            ExprKind::Name { name, .. } => {
                self.check_name(name, expr.span, ctx, diagnostics, role);
            }
            ExprKind::Member { object, .. } => {
                self.walk_expr(object, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::Call { callee, args } => {
                self.walk_call_callee(callee, expr.span, ctx, diagnostics);
                for arg in args {
                    if let Some(value) = &arg.value {
                        self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            ExprKind::New { class_name } => {
                if !class_name.eq_ignore_ascii_case("collection")
                    && !ctx
                        .module_map
                        .values()
                        .any(|parsed| parsed.name.eq_ignore_ascii_case(class_name))
                {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.semantic.unknown_class",
                        SymbolSeverity::Error,
                        format!("class '{class_name}' is not defined in this project"),
                        ctx.module,
                        ctx.procedure,
                        Some(expr.span),
                    ));
                }
            }
            ExprKind::Paren(inner) | ExprKind::TypeOfIs { expr: inner, .. } => {
                self.walk_expr(inner, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::Unary { operand, .. } => {
                self.walk_expr(operand, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::Binary { left, right, .. } => {
                self.walk_expr(left, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(right, ctx, diagnostics, ExprRole::Value);
            }
        }
    }

    fn walk_call_callee(
        &self,
        callee: &Expr,
        call_span: Span,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        match &callee.kind {
            ExprKind::Name { name, .. } => {
                let lower = name.to_ascii_lowercase();
                if let Some((code, description)) = denied_builtin(&lower) {
                    diagnostics.push(SymbolDiagnostic::new(
                        code,
                        SymbolSeverity::Error,
                        format!("{description} ('{name}') is blocked by the VBA sandbox"),
                        ctx.module,
                        ctx.procedure,
                        Some(callee.span),
                    ));
                    return;
                }
                if ctx.declares.contains(&lower) {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.sandbox.declare_blocked",
                        SymbolSeverity::Error,
                        format!("call to external Declare '{name}' is blocked in the sandbox"),
                        ctx.module,
                        ctx.procedure,
                        Some(callee.span),
                    ));
                    return;
                }
                if ctx.explicit
                    && !ctx.locals.names.contains(&lower)
                    && !ctx.module_vars.contains(&lower)
                    && !ctx.module_consts.contains(&lower)
                    && !ctx.module_procs.contains(&lower)
                    && !crate::stdlib::is_builtin_function(&lower)
                    && !is_host_placeholder(&lower)
                {
                    let resolved = self.resolve_global_procedure(ctx.module, &lower);
                    if matches!(resolved, Resolution::NotFound | Resolution::Inaccessible(_)) {
                        diagnostics.push(SymbolDiagnostic::new(
                            "vba.semantic.undeclared_identifier",
                            SymbolSeverity::Error,
                            format!(
                                "procedure or variable '{name}' is not declared (Option Explicit)"
                            ),
                            ctx.module,
                            ctx.procedure,
                            Some(callee.span),
                        ));
                    }
                }
                // Ambiguity check for public procedures across modules.
                if !ctx.locals.names.contains(&lower)
                    && !ctx.module_vars.contains(&lower)
                    && !ctx.module_procs.contains(&lower)
                {
                    match self.resolve_global_procedure(ctx.module, &lower) {
                        Resolution::Ambiguous(indices) => {
                            let names: Vec<String> = indices
                                .iter()
                                .filter_map(|index| self.procedures.get(*index))
                                .map(|proc| format!("{}.{}", proc.module, proc.name))
                                .collect();
                            diagnostics.push(SymbolDiagnostic::new(
                                "vba.semantic.ambiguous_procedure",
                                SymbolSeverity::Error,
                                format!("call to '{name}' is ambiguous: {}", names.join(", ")),
                                ctx.module,
                                ctx.procedure,
                                Some(callee.span),
                            ));
                        }
                        Resolution::Inaccessible(indices) => {
                            let first = indices.first().copied().unwrap_or(0);
                            let detail = self.procedures.get(first).map_or_else(
                                || format!("sub or function '{name}' not defined"),
                                |proc| {
                                    format!(
                                        "sub '{}' in module '{}' is private",
                                        proc.name, proc.module
                                    )
                                },
                            );
                            diagnostics.push(SymbolDiagnostic::new(
                                "vba.semantic.inaccessible_procedure",
                                SymbolSeverity::Error,
                                detail,
                                ctx.module,
                                ctx.procedure,
                                Some(callee.span),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            ExprKind::Member { object, name, .. } => {
                if let ExprKind::Name {
                    name: object_name, ..
                } = &object.kind
                    && (object_name.eq_ignore_ascii_case("vba")
                        || object_name.eq_ignore_ascii_case("interaction")
                        || object_name.eq_ignore_ascii_case("excel")
                        || object_name.eq_ignore_ascii_case("application"))
                    && let Some((code, description)) = denied_builtin(&name.to_ascii_lowercase())
                {
                    diagnostics.push(SymbolDiagnostic::new(
                        code,
                        SymbolSeverity::Error,
                        format!(
                            "{description} ('{object_name}.{name}') is blocked by the VBA sandbox"
                        ),
                        ctx.module,
                        ctx.procedure,
                        Some(callee.span),
                    ));
                    return;
                }
                self.walk_expr(object, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::WithMember { .. } => {}
            _ => {
                let _ = call_span;
                self.walk_expr(callee, ctx, diagnostics, ExprRole::Value);
            }
        }
    }

    fn check_name(
        &self,
        name: &str,
        span: Span,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
        _role: ExprRole,
    ) {
        let lower = name.to_ascii_lowercase();
        if let Some((code, description)) = denied_builtin(&lower) {
            diagnostics.push(SymbolDiagnostic::new(
                code,
                SymbolSeverity::Error,
                format!("{description} ('{name}') is blocked by the VBA sandbox"),
                ctx.module,
                ctx.procedure,
                Some(span),
            ));
            return;
        }
        if !ctx.explicit {
            return;
        }
        if ctx.is_declared(name)
            || crate::stdlib::is_builtin_name(&lower)
            || is_host_placeholder(&lower)
            || is_intrinsic_name(&lower)
        {
            return;
        }
        // Type names (for `New`/TypeOf) and enum members.
        if ctx.local_udts.contains(&lower) {
            return;
        }
        if let Some((owner, visibility)) = ctx.all_types.get(&lower)
            && (owner.eq_ignore_ascii_case(ctx.module) || *visibility != Visibility::Private)
        {
            return;
        }
        if ctx.module_procs.contains(&lower) {
            return;
        }
        if self.resolve_global_procedure(ctx.module, &lower) != Resolution::NotFound
            && !matches!(
                self.resolve_global_procedure(ctx.module, &lower),
                Resolution::Inaccessible(_)
            )
        {
            return;
        }
        if ctx.explicit {
            diagnostics.push(SymbolDiagnostic::new(
                "vba.semantic.undeclared_identifier",
                SymbolSeverity::Error,
                format!("variable '{name}' is not declared (Option Explicit)"),
                ctx.module,
                ctx.procedure,
                Some(span),
            ));
        }
    }

    fn check_type_ref(
        &self,
        type_ref: &crate::ast::TypeRef,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        let lower = type_ref.name.to_ascii_lowercase();
        if crate::stdlib::is_builtin_type(&lower) || ctx.local_udts.contains(&lower) {
            return;
        }
        if let Some((owner, visibility)) = ctx.all_types.get(&lower)
            && (owner.eq_ignore_ascii_case(ctx.module) || *visibility != Visibility::Private)
        {
            return;
        }
        diagnostics.push(SymbolDiagnostic::new(
            "vba.semantic.unknown_type",
            SymbolSeverity::Error,
            format!("type '{}' is not defined", type_ref.name),
            ctx.module,
            ctx.procedure,
            Some(type_ref.span),
        ));
    }

    /// Resolves an unqualified procedure name from a module.
    #[must_use]
    pub fn resolve_procedure(&self, from_module: &str, name: &str) -> Resolution {
        self.resolve_global_procedure(from_module, &name.to_ascii_lowercase())
    }

    fn resolve_global_procedure(&self, from_module: &str, lower_name: &str) -> Resolution {
        let mut same_module = Vec::new();
        let mut others_accessible = Vec::new();
        let mut others_private = Vec::new();
        for (index, proc) in self.procedures.iter().enumerate() {
            if proc.name.to_ascii_lowercase() != lower_name {
                continue;
            }
            if proc.module.eq_ignore_ascii_case(from_module) {
                same_module.push(index);
            } else if proc.module_kind == ModuleKind::Class {
                // Class module members require an object qualifier; ignore
                // for unqualified lookup unless the caller is in that class.
                continue;
            } else if proc.visibility == Visibility::Private {
                others_private.push(index);
            } else {
                others_accessible.push(index);
            }
        }
        if !same_module.is_empty() {
            return Resolution::Unique(same_module[0]);
        }
        if others_accessible.len() == 1 {
            return Resolution::Unique(others_accessible[0]);
        }
        if others_accessible.len() > 1 {
            return Resolution::Ambiguous(others_accessible);
        }
        if !others_private.is_empty() {
            return Resolution::Inaccessible(others_private);
        }
        Resolution::NotFound
    }
}
