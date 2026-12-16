use super::{
    Binder, BoundExpr, BoundExprKind, CallTarget, CellAddr, DIAG_FUNCTION_UNKNOWN,
    DIAG_LAMBDA_ARITY, DIAG_LAMBDA_PARAM, DIAG_LET_ARITY, DIAG_LET_BINDING, DefinedNameDefinition,
    DefinedNameScope, DefinedNameTarget, Expr, ExprKind, FunctionOrigin, FunctionSymbol,
    LambdaParam, LocalBinding, LocalInfo, LocalRef, NameLookup, NameResolution, RangeRef,
    ReferenceResolution, Severity, SheetTarget, Span, StructuredStatus, canonical_function_name,
    normalize_local_name, resolve_function_symbol,
};

impl Binder<'_> {
    pub(super) fn bind_call(&mut self, callee: &Expr, args: &[Expr], span: Span) -> BoundExpr {
        if let ExprKind::Name(name) = &callee.kind
            && name.qualifier.is_none()
        {
            let raw_name = name.text.clone();
            if let Some(local) = self.lookup_local(&raw_name) {
                let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
                return BoundExpr::new(
                    BoundExprKind::Call {
                        callee: None,
                        target: CallTarget::Local(LocalRef {
                            id: local.id,
                            name: raw_name,
                        }),
                        args,
                    },
                    span,
                );
            }
            let canonical = canonical_function_name(&raw_name);
            if canonical == "LET" {
                if args.len() >= 3 && args.len() % 2 == 1 {
                    return self.bind_let(args, span);
                }
                self.push_diag(
                    DIAG_LET_ARITY,
                    Severity::Error,
                    "LET requires name/value pairs followed by a calculation",
                    span,
                );
            } else if canonical == "LAMBDA" {
                if args.is_empty() {
                    self.push_diag(
                        DIAG_LAMBDA_ARITY,
                        Severity::Error,
                        "LAMBDA requires a calculation body",
                        span,
                    );
                } else {
                    return self.bind_lambda(args, span);
                }
            }
            let origin = resolve_function_symbol(
                &raw_name,
                &self.options.extra_functions,
                self.options.function_resolver.as_ref(),
            );
            if origin == FunctionOrigin::Unresolved {
                if self.name_is_defined(&raw_name) {
                    let bound_callee = self.bind_name_expr(name, callee.span);
                    let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
                    return BoundExpr::new(
                        BoundExprKind::Call {
                            callee: Some(Box::new(bound_callee)),
                            target: CallTarget::Expression,
                            args,
                        },
                        span,
                    );
                }
                self.push_diag_with_note(
                    DIAG_FUNCTION_UNKNOWN,
                    Severity::Error,
                    format!("unknown function '{raw_name}'"),
                    callee.span,
                    "unknown functions remain unresolved and evaluate to #NAME?",
                );
            }
            let symbol = FunctionSymbol {
                canonical_name: canonical,
                raw_name,
                origin,
            };
            let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
            return BoundExpr::new(
                BoundExprKind::Call {
                    callee: None,
                    target: CallTarget::Function(symbol),
                    args,
                },
                span,
            );
        }
        let bound_callee = self.bind_expr(callee);
        let args = args.iter().map(|arg| self.bind_expr(arg)).collect();
        BoundExpr::new(
            BoundExprKind::Call {
                callee: Some(Box::new(bound_callee)),
                target: CallTarget::Expression,
                args,
            },
            span,
        )
    }

    fn name_is_defined(&self, name_text: &str) -> bool {
        let sheet_scope = DefinedNameScope::Sheet(self.current.id.clone());
        if matches!(
            self.index.defined_name(&sheet_scope, name_text),
            NameLookup::Found(_) | NameLookup::Ambiguous
        ) {
            return true;
        }
        matches!(
            self.index
                .defined_name(&DefinedNameScope::Workbook, name_text),
            NameLookup::Found(_) | NameLookup::Ambiguous
        )
    }

    fn bind_let(&mut self, args: &[Expr], span: Span) -> BoundExpr {
        let start_locals = self.locals.len();
        let binding_count = (args.len() - 1) / 2;
        let mut bindings = Vec::with_capacity(binding_count);
        for binding_index in 0..binding_count {
            let name_expr = &args[binding_index * 2];
            let value_expr = &args[binding_index * 2 + 1];
            let value = self.bind_expr(value_expr);
            let (name_text, normalized) = match &name_expr.kind {
                ExprKind::Name(name) if name.qualifier.is_none() => {
                    (name.text.clone(), normalize_local_name(&name.text))
                }
                _ => {
                    self.push_diag(
                        DIAG_LET_BINDING,
                        Severity::Error,
                        "LET binding name must be an unqualified identifier",
                        name_expr.span,
                    );
                    (
                        format!("__invalid_let_binding_{binding_index}"),
                        format!("__invalid_let_binding_{binding_index}"),
                    )
                }
            };
            let id = self.alloc_local();
            bindings.push(LocalBinding {
                id,
                name: name_text.clone(),
                normalized_name: normalized.clone(),
                value: Box::new(value),
                span: name_expr.span.merge(value_expr.span),
            });
            self.locals.push(LocalInfo {
                id,
                name: name_text,
                normalized,
            });
        }
        let Some(body_expr) = args.last() else {
            self.locals.truncate(start_locals);
            return BoundExpr::new(BoundExprKind::Missing, span);
        };
        let body = self.bind_expr(body_expr);
        self.locals.truncate(start_locals);
        BoundExpr::new(
            BoundExprKind::Let {
                bindings,
                body: Box::new(body),
            },
            span,
        )
    }

    fn bind_lambda(&mut self, args: &[Expr], span: Span) -> BoundExpr {
        let start_locals = self.locals.len();
        let Some((body_expr, param_exprs)) = args.split_last() else {
            return BoundExpr::new(BoundExprKind::Missing, span);
        };
        let mut params = Vec::with_capacity(param_exprs.len());
        for param_expr in param_exprs {
            match &param_expr.kind {
                ExprKind::Name(name) if name.qualifier.is_none() => {
                    let name_text = name.text.clone();
                    let normalized = normalize_local_name(&name_text);
                    let id = self.alloc_local();
                    params.push(LambdaParam {
                        id,
                        name: name_text.clone(),
                        normalized_name: normalized.clone(),
                        span: param_expr.span,
                    });
                    self.locals.push(LocalInfo {
                        id,
                        name: name_text,
                        normalized,
                    });
                }
                _ => {
                    self.push_diag(
                        DIAG_LAMBDA_PARAM,
                        Severity::Error,
                        "LAMBDA parameter must be an unqualified identifier",
                        param_expr.span,
                    );
                }
            }
        }
        let body = self.bind_expr(body_expr);
        self.locals.truncate(start_locals);
        BoundExpr::new(
            BoundExprKind::Lambda {
                params,
                body: Box::new(body),
            },
            span,
        )
    }
}

pub(crate) fn spill_anchor(expr: &BoundExpr) -> Result<CellAddr, String> {
    match &expr.kind {
        BoundExprKind::Reference(reference) => match &reference.resolution {
            ReferenceResolution::Local(SheetTarget::Single { .. }) => match reference.bounds {
                RangeRef::Cells { start, end } if start.addr() == end.addr() => Ok(start.addr()),
                RangeRef::Cells { .. }
                | RangeRef::WholeColumns { .. }
                | RangeRef::WholeRows { .. } => {
                    Err("spill operator requires a single-cell anchor reference".to_owned())
                }
            },
            ReferenceResolution::Local(SheetTarget::ThreeD { .. }) => {
                Err("spill operator cannot target a 3D reference".to_owned())
            }
            ReferenceResolution::External { .. } => {
                Err("spill operator cannot target an external reference".to_owned())
            }
            ReferenceResolution::Unresolved(unresolved) => Err(format!(
                "spill anchor reference is unresolved: {}",
                unresolved.reason
            )),
        },
        BoundExprKind::StructuredReference(structured) => match structured.status {
            StructuredStatus::Resolved => match structured.bounds {
                Some(RangeRef::Cells { start, end }) if start.addr() == end.addr() => {
                    Ok(start.addr())
                }
                _ => Err("spill operator requires a single-cell anchor reference".to_owned()),
            },
            StructuredStatus::Unresolved { ref reason } => Err(format!(
                "spill anchor structured reference is unresolved: {reason}"
            )),
        },
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => {
                let targets = match definition {
                    DefinedNameDefinition::Reference { targets, .. }
                    | DefinedNameDefinition::Value { targets, .. } => targets,
                    DefinedNameDefinition::Opaque { code, message } => {
                        return Err(format!("spill anchor name is opaque ({code}: {message})"));
                    }
                };
                if targets.len() == 1
                    && let Some(DefinedNameTarget::Reference(reference)) = targets.first()
                {
                    return spill_anchor(&BoundExpr::new(
                        BoundExprKind::Reference(reference.clone()),
                        expr.span,
                    ));
                }
                Err("spill operator requires a single-cell anchor reference".to_owned())
            }
            NameResolution::External { .. } => {
                Err("spill operator cannot target an external name".to_owned())
            }
            NameResolution::Unresolved { reason, .. } => {
                Err(format!("spill anchor name is unresolved: {reason}"))
            }
        },
        _ => Err("spill operator requires a reference operand".to_owned()),
    }
}
