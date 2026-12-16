use super::{
    CasePattern, CompileCtx, ExitScope, Expr, ExprKind, Fixup, FixupKind, Op, OptionCompare, Span,
    Stmt, StmtKind, compile_diag,
};

pub(super) fn compile_block(ctx: &mut CompileCtx<'_>, body: &[Stmt], compare: OptionCompare) {
    let _ = compare;
    for stmt in body {
        compile_stmt(ctx, stmt);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
fn compile_stmt(ctx: &mut CompileCtx<'_>, stmt: &Stmt) {
    ctx.current_line = ctx
        .line_numbers
        .get(&stmt.span.start_line)
        .copied()
        .unwrap_or(0);
    match &stmt.kind {
        StmtKind::Assign {
            target, value, set, ..
        } => ctx.emit(Op::Assign {
            target: target.clone(),
            value: value.clone(),
            set: *set,
            span: stmt.span,
        }),
        StmtKind::Call(expr) => ctx.emit(Op::CallStmt {
            expr: expr.clone(),
            span: stmt.span,
        }),
        StmtKind::Dim { .. } | StmtKind::Const(_) => {}
        StmtKind::ReDim { preserve, decls } => ctx.emit(Op::ReDim {
            preserve: *preserve,
            decls: decls.clone(),
            base: ctx.module.options.base,
            span: stmt.span,
        }),
        StmtKind::Erase { targets } => ctx.emit(Op::Erase {
            targets: targets.clone(),
            span: stmt.span,
        }),
        StmtKind::If(if_stmt) => compile_if(ctx, if_stmt),
        StmtKind::SelectCase(select) => compile_select(ctx, select),
        StmtKind::For(for_stmt) => compile_for(ctx, for_stmt),
        StmtKind::ForEach(for_each) => compile_for_each(ctx, for_each),
        StmtKind::DoLoop(loop_stmt) => compile_do_loop(ctx, loop_stmt),
        StmtKind::While(while_stmt) => compile_while(ctx, while_stmt),
        StmtKind::With(with_stmt) => compile_with(ctx, with_stmt),
        StmtKind::Exit(kind) => match kind {
            crate::ast::ExitKind::For => {
                if let Some(scope_index) = find_exit_scope_index(&ctx.exit_scopes, true) {
                    let index = ctx.ops.len();
                    ctx.emit(Op::Jump { target: 0 });
                    if let Some(ExitScope::For(patches)) = ctx.exit_scopes.get_mut(scope_index) {
                        patches.push(index);
                    }
                } else {
                    ctx.diagnostics.push(compile_diag(
                        "vba.compile.invalid_exit",
                        "Exit For outside a For loop",
                        &ctx.module.name,
                        Some(ctx.procedure),
                        Some(stmt.span),
                    ));
                    ctx.emit(Op::Nop);
                }
            }
            crate::ast::ExitKind::Do => {
                if let Some(scope_index) = find_exit_scope_index(&ctx.exit_scopes, false) {
                    let index = ctx.ops.len();
                    ctx.emit(Op::Jump { target: 0 });
                    if let Some(ExitScope::Do(patches)) = ctx.exit_scopes.get_mut(scope_index) {
                        patches.push(index);
                    }
                } else {
                    ctx.diagnostics.push(compile_diag(
                        "vba.compile.invalid_exit",
                        "Exit Do outside a Do loop",
                        &ctx.module.name,
                        Some(ctx.procedure),
                        Some(stmt.span),
                    ));
                    ctx.emit(Op::Nop);
                }
            }
            crate::ast::ExitKind::Sub
            | crate::ast::ExitKind::Function
            | crate::ast::ExitKind::Property => {
                ctx.emit(Op::Jump { target: usize::MAX });
            }
        },
        StmtKind::GoTo(target) => {
            let index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            ctx.fixups.push(Fixup {
                op_index: index,
                kind: FixupKind::Jump,
                target: target.clone(),
                span: stmt.span,
                module: ctx.module.name.clone(),
                procedure: ctx.procedure.to_string(),
            });
        }
        StmtKind::GoSub(target) => {
            let index = ctx.ops.len();
            ctx.emit(Op::GoSub { target: 0 });
            ctx.fixups.push(Fixup {
                op_index: index,
                kind: FixupKind::GoSub,
                target: target.clone(),
                span: stmt.span,
                module: ctx.module.name.clone(),
                procedure: ctx.procedure.to_string(),
            });
        }
        StmtKind::Return => ctx.emit(Op::ReturnFromGoSub { span: stmt.span }),
        StmtKind::Label(target) => {
            let key = target.key();
            if ctx.labels.contains_key(&key) {
                ctx.diagnostics.push(compile_diag(
                    "vba.compile.duplicate_label",
                    format!("duplicate label '{key}'"),
                    &ctx.module.name,
                    Some(ctx.procedure),
                    Some(stmt.span),
                ));
            } else {
                ctx.labels.insert(key, ctx.ops.len());
            }
        }
        StmtKind::OnError(action) => ctx.emit(Op::OnError {
            action: action.clone(),
            span: stmt.span,
        }),
        StmtKind::Resume(kind) => ctx.emit(Op::Resume {
            kind: kind.clone(),
            span: stmt.span,
        }),
        StmtKind::End => ctx.emit(Op::EndProgram),
        StmtKind::Error(expr) => ctx.emit(Op::RaiseError {
            number: expr.clone(),
            span: stmt.span,
        }),
        StmtKind::File(statement) => ctx.emit(Op::File {
            statement: statement.clone(),
            span: stmt.span,
        }),
        StmtKind::RaiseEvent { name, args, span } => ctx.emit(Op::RaiseEvent {
            name: name.clone(),
            args: args.clone(),
            span: *span,
        }),
        StmtKind::Unsupported { operation, detail } => ctx.emit(Op::Unsupported {
            operation: operation.clone(),
            detail: detail.clone(),
            span: stmt.span,
        }),
    }
}

fn find_exit_scope_index(scopes: &[ExitScope], want_for: bool) -> Option<usize> {
    for (index, scope) in scopes.iter().enumerate().rev() {
        match (scope, want_for) {
            (ExitScope::For(_), true) | (ExitScope::Do(_), false) => return Some(index),
            _ => {}
        }
    }
    None
}

fn compile_if(ctx: &mut CompileCtx<'_>, if_stmt: &crate::ast::IfStmt) {
    let mut end_jumps = Vec::new();
    ctx.emit(Op::JumpIfFalse {
        cond: if_stmt.condition.clone(),
        target: 0,
        span: if_stmt.condition.span,
    });
    let false_jump = ctx.ops.len() - 1;
    compile_block(ctx, &if_stmt.then_branch, OptionCompare::Binary);
    if !if_stmt.else_ifs.is_empty() || !if_stmt.else_branch.is_empty() {
        let jump_index = ctx.ops.len();
        ctx.emit(Op::Jump { target: 0 });
        end_jumps.push(jump_index);
    }
    ctx.patch_target(false_jump);
    for branch in &if_stmt.else_ifs {
        ctx.emit(Op::JumpIfFalse {
            cond: branch.condition.clone(),
            target: 0,
            span: branch.condition.span,
        });
        let next_false = ctx.ops.len() - 1;
        compile_block(ctx, &branch.body, OptionCompare::Binary);
        if !if_stmt.else_branch.is_empty() || end_jumps.len() < if_stmt.else_ifs.len() {
            let jump_index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            end_jumps.push(jump_index);
        }
        ctx.patch_target(next_false);
    }
    compile_block(ctx, &if_stmt.else_branch, OptionCompare::Binary);
    for jump_index in end_jumps {
        ctx.patch_target(jump_index);
    }
}

fn compile_select(ctx: &mut CompileCtx<'_>, select: &crate::ast::SelectCaseStmt) {
    let slot = ctx.temp_count;
    ctx.temp_count += 1;
    ctx.emit(Op::SetTemp {
        slot,
        value: select.expr.clone(),
    });
    let temp_expr = |span: Span| Expr::new(ExprKind::Temp(slot), span);
    let mut end_jumps = Vec::new();
    for clause in &select.cases {
        if clause.is_else {
            compile_block(ctx, &clause.body, OptionCompare::Binary);
            let jump_index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            end_jumps.push(jump_index);
            continue;
        }
        let mut test_expr: Option<Expr> = None;
        for pattern in &clause.patterns {
            let pattern_expr = match pattern {
                CasePattern::Value(expr) => Expr::new(
                    ExprKind::Binary {
                        op: crate::ast::BinaryOp::Eq,
                        left: Box::new(temp_expr(expr.span)),
                        right: Box::new(expr.clone()),
                    },
                    expr.span,
                ),
                CasePattern::Range { lower, upper } => {
                    let lower_test = Expr::new(
                        ExprKind::Binary {
                            op: crate::ast::BinaryOp::Ge,
                            left: Box::new(temp_expr(lower.span)),
                            right: Box::new(lower.clone()),
                        },
                        lower.span,
                    );
                    let upper_test = Expr::new(
                        ExprKind::Binary {
                            op: crate::ast::BinaryOp::Le,
                            left: Box::new(temp_expr(upper.span)),
                            right: Box::new(upper.clone()),
                        },
                        upper.span,
                    );
                    Expr::new(
                        ExprKind::Binary {
                            op: crate::ast::BinaryOp::AndAlso,
                            left: Box::new(lower_test),
                            right: Box::new(upper_test),
                        },
                        clause.span,
                    )
                }
                CasePattern::Is { op, operand } => Expr::new(
                    ExprKind::Binary {
                        op: op.as_binary(),
                        left: Box::new(temp_expr(operand.span)),
                        right: Box::new(operand.clone()),
                    },
                    operand.span,
                ),
            };
            test_expr = Some(match test_expr {
                None => pattern_expr,
                Some(previous) => Expr::new(
                    ExprKind::Binary {
                        op: crate::ast::BinaryOp::OrElse,
                        left: Box::new(previous),
                        right: Box::new(pattern_expr),
                    },
                    clause.span,
                ),
            });
        }
        if let Some(test) = test_expr {
            ctx.emit(Op::JumpIfFalse {
                cond: test,
                target: 0,
                span: clause.span,
            });
            let next_clause = ctx.ops.len() - 1;
            compile_block(ctx, &clause.body, OptionCompare::Binary);
            let jump_index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            end_jumps.push(jump_index);
            ctx.patch_target(next_clause);
        }
    }
    for jump_index in end_jumps {
        ctx.patch_target(jump_index);
    }
}

fn compile_for(ctx: &mut CompileCtx<'_>, for_stmt: &crate::ast::ForStmt) {
    ctx.emit(Op::ForInit {
        variable: for_stmt.variable.clone(),
        start: for_stmt.start.clone(),
        end: for_stmt.end.clone(),
        step: for_stmt.step.clone(),
        span: for_stmt.span,
    });
    ctx.for_depth += 1;
    let test_pc = ctx.ops.len();
    ctx.emit(Op::ForTest {
        exit_target: 0,
        span: for_stmt.span,
    });
    let test_index = ctx.ops.len() - 1;
    ctx.exit_scopes.push(ExitScope::For(Vec::new()));
    compile_block(ctx, &for_stmt.body, OptionCompare::Binary);
    ctx.emit(Op::ForNext {
        test_target: test_pc,
        span: for_stmt.span,
    });
    ctx.for_depth -= 1;
    let exit_pc = ctx.ops.len();
    if let Some(scope) = ctx.exit_scopes.pop()
        && let ExitScope::For(patches) = scope
    {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    if let Some(op) = ctx.ops.get_mut(test_index)
        && let Op::ForTest { exit_target, .. } = op
    {
        *exit_target = exit_pc;
    }
}

fn compile_for_each(ctx: &mut CompileCtx<'_>, for_each: &crate::ast::ForEachStmt) {
    ctx.emit(Op::ForEachInit {
        variable: for_each.variable.clone(),
        collection: for_each.collection.clone(),
        span: for_each.span,
    });
    ctx.for_depth += 1;
    let test_pc = ctx.ops.len();
    ctx.emit(Op::ForEachTest {
        exit_target: 0,
        span: for_each.span,
    });
    let test_index = ctx.ops.len() - 1;
    ctx.exit_scopes.push(ExitScope::For(Vec::new()));
    compile_block(ctx, &for_each.body, OptionCompare::Binary);
    ctx.emit(Op::ForEachNext {
        test_target: test_pc,
        span: for_each.span,
    });
    ctx.for_depth -= 1;
    let exit_pc = ctx.ops.len();
    if let Some(scope) = ctx.exit_scopes.pop()
        && let ExitScope::For(patches) = scope
    {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    if let Some(op) = ctx.ops.get_mut(test_index)
        && let Op::ForEachTest { exit_target, .. } = op
    {
        *exit_target = exit_pc;
    }
}

fn compile_do_loop(ctx: &mut CompileCtx<'_>, loop_stmt: &crate::ast::DoLoopStmt) {
    ctx.exit_scopes.push(ExitScope::Do(Vec::new()));
    let loop_start = ctx.ops.len();
    let mut exit_jumps = Vec::new();
    if let Some((kind, condition)) = &loop_stmt.pre_condition {
        match kind {
            crate::ast::LoopConditionKind::While => {
                ctx.emit(Op::JumpIfFalse {
                    cond: condition.clone(),
                    target: 0,
                    span: condition.span,
                });
            }
            crate::ast::LoopConditionKind::Until => {
                ctx.emit(Op::JumpIfTrue {
                    cond: condition.clone(),
                    target: 0,
                    span: condition.span,
                });
            }
        }
        exit_jumps.push(ctx.ops.len() - 1);
    }
    let body_start = ctx.ops.len();
    compile_block(ctx, &loop_stmt.body, OptionCompare::Binary);
    match &loop_stmt.post_condition {
        Some((kind, condition)) => match kind {
            crate::ast::LoopConditionKind::While => {
                ctx.emit(Op::JumpIfTrue {
                    cond: condition.clone(),
                    target: body_start,
                    span: condition.span,
                });
            }
            crate::ast::LoopConditionKind::Until => {
                ctx.emit(Op::JumpIfFalse {
                    cond: condition.clone(),
                    target: body_start,
                    span: condition.span,
                });
            }
        },
        None => {
            ctx.emit(Op::Jump { target: loop_start });
        }
    }
    let exit_pc = ctx.ops.len();
    if let Some(ExitScope::Do(patches)) = ctx.exit_scopes.pop() {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    for exit_jump in exit_jumps {
        let target = ctx.ops.len();
        if let Some(op) = ctx.ops.get_mut(exit_jump)
            && let Op::JumpIfFalse { target: slot, .. } | Op::JumpIfTrue { target: slot, .. } = op
        {
            *slot = target;
        }
    }
}

fn compile_while(ctx: &mut CompileCtx<'_>, while_stmt: &crate::ast::WhileStmt) {
    let test_pc = ctx.ops.len();
    ctx.emit(Op::JumpIfFalse {
        cond: while_stmt.condition.clone(),
        target: 0,
        span: while_stmt.condition.span,
    });
    let exit_index = ctx.ops.len() - 1;
    ctx.exit_scopes.push(ExitScope::Do(Vec::new()));
    compile_block(ctx, &while_stmt.body, OptionCompare::Binary);
    ctx.emit(Op::Jump { target: test_pc });
    let exit_pc = ctx.ops.len();
    if let Some(scope) = ctx.exit_scopes.pop()
        && let ExitScope::Do(patches) = scope
    {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    if let Some(op) = ctx.ops.get_mut(exit_index)
        && let Op::JumpIfFalse { target, .. } = op
    {
        *target = exit_pc;
    }
}

fn compile_with(ctx: &mut CompileCtx<'_>, with_stmt: &crate::ast::WithStmt) {
    ctx.emit(Op::WithPush {
        expr: with_stmt.expr.clone(),
        span: with_stmt.expr.span,
    });
    ctx.with_depth += 1;
    compile_block(ctx, &with_stmt.body, OptionCompare::Binary);
    ctx.emit(Op::WithPop);
    ctx.with_depth -= 1;
}
