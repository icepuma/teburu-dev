use super::{
    AstName, BTreeSet, BinaryOp, Binder, BoundExpr, BoundExprKind, BoundName,
    DIAG_EXTERNAL_UNDECLARED, DIAG_NAME_AMBIGUOUS, DIAG_NAME_OPAQUE, DIAG_NAME_TARGET_UNRESOLVED,
    DIAG_NAME_UNKNOWN, DIAG_REF_UNRESOLVED, DefinedName, DefinedNameDefinition, DefinedNameScope,
    DefinedNameTarget, DefinitionShape, Expr, ExprKind, LocalRef, NameLookup, NameResolution,
    Severity, SheetId, SheetMeta, SheetRange, Span, canonical_function_name,
    definition_unresolved_reason, is_hidden_local_syntax, parse_formula_with_limits,
    resolve_external_target, resolve_structured_reference, sheet_range_text, simple_range_from_ast,
    simple_reference_from_ast,
};

impl Binder<'_> {
    pub(super) fn bind_name_expr(&mut self, name: &AstName, span: Span) -> BoundExpr {
        if name.qualifier.is_none() {
            if let Some(local) = self.lookup_local(&name.text) {
                return BoundExpr::new(
                    BoundExprKind::LocalRef(LocalRef {
                        id: local.id,
                        name: name.text.clone(),
                    }),
                    span,
                );
            }
            if is_hidden_local_syntax(&name.text) {
                let reason = "hidden local name is not bound in this scope".to_owned();
                self.push_diag_with_note(
                    DIAG_NAME_UNKNOWN,
                    Severity::Error,
                    format!("name '{}' is not bound in this scope", name.text),
                    span,
                    reason.clone(),
                );
                return BoundExpr::new(
                    BoundExprKind::Name(BoundName {
                        raw: name.text.clone(),
                        resolution: NameResolution::Unresolved {
                            name: name.text.clone(),
                            sheet: Some(self.current.name.clone()),
                            reason,
                        },
                    }),
                    span,
                );
            }
        }
        let resolution = self.resolve_name_resolution(name, span);
        BoundExpr::new(
            BoundExprKind::Name(BoundName {
                raw: name.text.clone(),
                resolution,
            }),
            span,
        )
    }

    fn resolve_name_resolution(&mut self, name: &AstName, span: Span) -> NameResolution {
        if let Some(qualifier) = name.qualifier.as_ref() {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let target = resolve_external_target(self.index.workbook, workbook_name);
                if !target.declared {
                    self.push_diag(
                        DIAG_EXTERNAL_UNDECLARED,
                        Severity::Warning,
                        format!(
                            "external workbook {} does not match a declared workbook link",
                            target.display_label()
                        ),
                        span,
                    );
                }
                return NameResolution::External {
                    target,
                    sheets: sheet_range_text(&qualifier.sheets),
                    name: name.text.clone(),
                };
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    let Some(meta) = self.index.sheet_meta_by_name(sheet_name).cloned() else {
                        let reason = format!("sheet '{sheet_name}' does not exist");
                        self.push_diag_with_note(
                            DIAG_REF_UNRESOLVED,
                            Severity::Error,
                            format!("name reference could not be resolved: {reason}"),
                            span,
                            reason.clone(),
                        );
                        return NameResolution::Unresolved {
                            name: name.text.clone(),
                            sheet: Some(sheet_name.to_lowercase()),
                            reason,
                        };
                    };
                    if let Some(resolution) =
                        self.resolve_name_in_sheet_scope(&meta, &name.text, span, Some(&meta.name))
                    {
                        return resolution;
                    } else {
                        let reason = format!(
                            "name '{}' is not defined on sheet '{}' or workbook scope",
                            name.text, meta.name
                        );
                        self.push_diag_with_note(
                            DIAG_NAME_UNKNOWN,
                            Severity::Error,
                            format!("unknown name '{}'", name.text),
                            span,
                            reason.clone(),
                        );
                        return NameResolution::Unresolved {
                            name: name.text.clone(),
                            sheet: Some(meta.name.clone()),
                            reason,
                        };
                    }
                }
                SheetRange::Range { first, last } => {
                    let reason = format!(
                        "3D-qualified defined name '{first}:{last}!{}' is not supported",
                        name.text
                    );
                    self.push_diag_with_note(
                        DIAG_REF_UNRESOLVED,
                        Severity::Error,
                        format!("name reference could not be resolved: {reason}"),
                        span,
                        reason.clone(),
                    );
                    return NameResolution::Unresolved {
                        name: name.text.clone(),
                        sheet: None,
                        reason,
                    };
                }
            }
        }
        let current = self.current.clone();
        let current_name = self.current.name.clone();
        if let Some(resolution) =
            self.resolve_name_in_sheet_scope(&current, &name.text, span, Some(&current_name))
        {
            resolution
        } else {
            let reason = format!(
                "name '{}' is not defined on sheet '{}' or workbook scope",
                name.text, self.current.name
            );
            self.push_diag_with_note(
                DIAG_NAME_UNKNOWN,
                Severity::Error,
                format!("unknown name '{}'", name.text),
                span,
                reason.clone(),
            );
            NameResolution::Unresolved {
                name: name.text.clone(),
                sheet: Some(self.current.name.clone()),
                reason,
            }
        }
    }

    fn resolve_name_in_sheet_scope(
        &mut self,
        context: &SheetMeta,
        name_text: &str,
        span: Span,
        sheet_label: Option<&str>,
    ) -> Option<NameResolution> {
        let sheet_scope = DefinedNameScope::Sheet(context.id.clone());
        let defined = match self.index.defined_name(&sheet_scope, name_text) {
            NameLookup::Found(defined) => defined,
            NameLookup::Ambiguous => {
                let reason = format!(
                    "defined name '{name_text}' is duplicated on sheet '{}'",
                    context.name
                );
                self.push_diag_with_note(
                    DIAG_NAME_AMBIGUOUS,
                    Severity::Error,
                    format!("ambiguous defined name '{name_text}'"),
                    span,
                    reason.clone(),
                );
                return Some(NameResolution::Unresolved {
                    name: name_text.to_owned(),
                    sheet: sheet_label.map(str::to_owned),
                    reason,
                });
            }
            NameLookup::Missing => {
                match self
                    .index
                    .defined_name(&DefinedNameScope::Workbook, name_text)
                {
                    NameLookup::Found(defined) => defined,
                    NameLookup::Ambiguous => {
                        let reason =
                            format!("workbook-scoped defined name '{name_text}' is duplicated");
                        self.push_diag_with_note(
                            DIAG_NAME_AMBIGUOUS,
                            Severity::Error,
                            format!("ambiguous defined name '{name_text}'"),
                            span,
                            reason.clone(),
                        );
                        return Some(NameResolution::Unresolved {
                            name: name_text.to_owned(),
                            sheet: sheet_label.map(str::to_owned),
                            reason,
                        });
                    }
                    NameLookup::Missing => return None,
                }
            }
        };
        let definition = self.classify_defined_name(defined);
        if let DefinedNameDefinition::Opaque { code, message } = &definition {
            self.push_diag_with_note(
                DIAG_NAME_OPAQUE,
                Severity::Error,
                format!("defined name '{}' has an opaque definition", defined.name()),
                span,
                format!("{code}: {message}"),
            );
        } else if let Some(reason) = definition_unresolved_reason(&definition) {
            self.push_diag_with_note(
                DIAG_NAME_TARGET_UNRESOLVED,
                Severity::Error,
                format!(
                    "defined name '{}' contains an unresolved target",
                    defined.name()
                ),
                span,
                reason,
            );
        }
        let scope_sheet_name = match defined.scope() {
            DefinedNameScope::Workbook => None,
            DefinedNameScope::Sheet(sheet_id) => self
                .index
                .sheet_meta_by_id(sheet_id)
                .map(|meta| meta.name.clone()),
        };
        Some(NameResolution::Defined {
            name: defined.name().to_owned(),
            scope: defined.scope().clone(),
            scope_sheet_name,
            hidden: defined.is_hidden(),
            builtin: defined.is_builtin(),
            refers_to: defined.refers_to().to_owned(),
            definition,
        })
    }

    fn classify_defined_name(&self, defined: &DefinedName) -> DefinedNameDefinition {
        let mut visited = BTreeSet::new();
        self.classify_defined_name_inner(defined, &mut visited, 0)
            .into_definition()
    }

    fn classify_defined_name_inner(
        &self,
        defined: &DefinedName,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        if depth > 32 {
            return DefinitionShape::opaque("name.depth", "defined name chain is too deep");
        }
        let scope_key = match defined.scope() {
            DefinedNameScope::Workbook => None,
            DefinedNameScope::Sheet(sheet) => Some(sheet.clone()),
        };
        let key = (scope_key, defined.name().to_lowercase());
        if !visited.insert(key.clone()) {
            return DefinitionShape::opaque(
                "name.cycle",
                format!("defined name '{}' refers to itself", defined.name()),
            );
        }
        let context = match defined.scope() {
            DefinedNameScope::Sheet(sheet) => self.index.sheet_meta_by_id(sheet),
            DefinedNameScope::Workbook => self.index.first_sheet(),
        }
        .cloned();
        let result = match context {
            Some(context) => {
                match parse_formula_with_limits(defined.refers_to(), &self.options.limits) {
                    Ok(formula) => self.classify_expr(formula.expr(), &context, visited, depth + 1),
                    Err(error) => DefinitionShape::opaque(error.code(), error.message.clone()),
                }
            }
            None => DefinitionShape::opaque(
                "name.context_sheet_missing",
                "no sheet is available as defined-name context",
            ),
        };
        visited.remove(&key);
        result
    }

    fn classify_expr(
        &self,
        expr: &Expr,
        context: &SheetMeta,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        match &expr.kind {
            ExprKind::CellRef(_) | ExprKind::ColumnRef(_) | ExprKind::RowRef(_) => {
                match simple_reference_from_ast(self.index, context, expr) {
                    Ok(reference) => {
                        let mut shape = DefinitionShape::value();
                        shape.is_reference = true;
                        shape.targets.push(DefinedNameTarget::Reference(reference));
                        shape
                    }
                    Err(message) => DefinitionShape::opaque("name.invalid_reference", message),
                }
            }
            ExprKind::StructuredRef(reference) => {
                let mut shape = DefinitionShape::value();
                shape.is_reference = true;
                shape
                    .targets
                    .push(DefinedNameTarget::Structured(resolve_structured_reference(
                        self.index, context, None, reference,
                    )));
                shape
            }
            ExprKind::Name(name) => self.classify_name_reference(name, context, visited, depth),
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Range
                    && let Some(result) = simple_range_from_ast(self.index, context, left, right)
                {
                    return match result {
                        Ok(reference) => {
                            let mut shape = DefinitionShape::value();
                            shape.is_reference = true;
                            shape.targets.push(DefinedNameTarget::Reference(reference));
                            shape
                        }
                        Err(message) => DefinitionShape::opaque("name.invalid_reference", message),
                    };
                }
                let left_shape = self.classify_expr(left, context, visited, depth);
                let right_shape = self.classify_expr(right, context, visited, depth);
                let mut shape = DefinitionShape::merge_operands(vec![left_shape, right_shape]);
                shape.is_reference =
                    matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union);
                shape
            }
            ExprKind::Unary { operand, .. } | ExprKind::Percent(operand) => {
                let mut shape = self.classify_expr(operand, context, visited, depth);
                shape.is_reference = false;
                shape
            }
            ExprKind::Spill(operand) | ExprKind::ImplicitIntersection(operand) => {
                self.classify_expr(operand, context, visited, depth)
            }
            ExprKind::Call { callee, args } => {
                let mut dynamic = None;
                if let ExprKind::Name(name) = &callee.kind
                    && name.qualifier.is_none()
                {
                    let canonical = canonical_function_name(&name.text);
                    if canonical == "INDIRECT" || canonical == "OFFSET" {
                        dynamic = Some(canonical);
                    }
                }
                let mut operand_shapes = Vec::new();
                for arg in args {
                    operand_shapes.push(self.classify_expr(arg, context, visited, depth));
                }
                let mut shape = DefinitionShape::merge_operands(operand_shapes);
                if let Some(function) = dynamic {
                    shape.is_reference = true;
                    shape.dynamic_functions.insert(function);
                } else {
                    shape.is_reference = false;
                }
                shape
            }
            ExprKind::Array(array) => {
                let mut shapes = Vec::new();
                for row in &array.rows {
                    for item in row {
                        shapes.push(self.classify_expr(item, context, visited, depth));
                    }
                }
                let mut shape = DefinitionShape::merge_operands(shapes);
                shape.is_reference = false;
                shape
            }
            ExprKind::Number(_)
            | ExprKind::Text(_)
            | ExprKind::Boolean(_)
            | ExprKind::Error(_)
            | ExprKind::Missing => DefinitionShape::value(),
        }
    }

    fn classify_name_reference(
        &self,
        name: &AstName,
        context: &SheetMeta,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        if let Some(qualifier) = name.qualifier.as_ref() {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let target = resolve_external_target(self.index.workbook, workbook_name);
                let mut shape = DefinitionShape::value();
                shape.is_reference = true;
                shape.targets.push(DefinedNameTarget::External {
                    target,
                    sheets: sheet_range_text(&qualifier.sheets),
                    name: name.text.clone(),
                });
                return shape;
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    let Some(meta) = self.index.sheet_meta_by_name(sheet_name) else {
                        return DefinitionShape::opaque(
                            "reference.unresolved",
                            format!("sheet '{sheet_name}' does not exist"),
                        );
                    };
                    let sheet_scope = DefinedNameScope::Sheet(meta.id.clone());
                    match self.index.defined_name(&sheet_scope, &name.text) {
                        NameLookup::Found(defined) => {
                            return self.classify_defined_name_inner(defined, visited, depth);
                        }
                        NameLookup::Ambiguous => {
                            return DefinitionShape::opaque(
                                "name.ambiguous",
                                format!(
                                    "defined name '{}' is duplicated on sheet '{}'",
                                    name.text, meta.name
                                ),
                            );
                        }
                        NameLookup::Missing => {
                            return match self
                                .index
                                .defined_name(&DefinedNameScope::Workbook, &name.text)
                            {
                                NameLookup::Found(defined) => {
                                    self.classify_defined_name_inner(defined, visited, depth)
                                }
                                NameLookup::Ambiguous => DefinitionShape::opaque(
                                    "name.ambiguous",
                                    format!(
                                        "workbook-scoped defined name '{}' is duplicated",
                                        name.text
                                    ),
                                ),
                                NameLookup::Missing => DefinitionShape::opaque(
                                    "name.unknown",
                                    format!(
                                        "name '{}' is not defined on sheet '{}' or workbook scope",
                                        name.text, meta.name
                                    ),
                                ),
                            };
                        }
                    }
                }
                SheetRange::Range { first, last } => {
                    return DefinitionShape::opaque(
                        "name.unsupported_3d",
                        format!(
                            "3D-qualified defined name '{first}:{last}!{}' is not supported",
                            name.text
                        ),
                    );
                }
            }
        }
        let sheet_scope = DefinedNameScope::Sheet(context.id.clone());
        match self.index.defined_name(&sheet_scope, &name.text) {
            NameLookup::Found(defined) => {
                return self.classify_defined_name_inner(defined, visited, depth);
            }
            NameLookup::Ambiguous => {
                return DefinitionShape::opaque(
                    "name.ambiguous",
                    format!(
                        "defined name '{}' is duplicated on sheet '{}'",
                        name.text, context.name
                    ),
                );
            }
            NameLookup::Missing => {}
        }
        match self
            .index
            .defined_name(&DefinedNameScope::Workbook, &name.text)
        {
            NameLookup::Found(defined) => self.classify_defined_name_inner(defined, visited, depth),
            NameLookup::Ambiguous => DefinitionShape::opaque(
                "name.ambiguous",
                format!("workbook-scoped defined name '{}' is duplicated", name.text),
            ),
            NameLookup::Missing => DefinitionShape::opaque(
                "name.unknown",
                format!("name '{}' is not defined", name.text),
            ),
        }
    }
}
