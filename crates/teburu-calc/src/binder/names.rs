use std::collections::HashSet;

use super::{
    AstName, BTreeSet, BinaryOp, Binder, BoundExpr, BoundExprKind, BoundName,
    DIAG_EXTERNAL_UNDECLARED, DIAG_NAME_AMBIGUOUS, DIAG_NAME_OPAQUE, DIAG_NAME_TARGET_UNRESOLVED,
    DIAG_NAME_UNKNOWN, DIAG_REF_UNRESOLVED, DefinedName, DefinedNameDefinition, DefinedNameScope,
    DefinedNameTarget, Expr, ExprKind, LocalRef, NameLookup, NameResolution, NameScopeKey,
    Severity, SheetId, SheetMeta, SheetRange, Span, canonical_function_name,
    definition_unresolved_reason, is_hidden_local_syntax, is_volatile_function,
    parse_formula_with_limits, resolve_external_target, resolve_structured_reference,
    sheet_range_text, simple_range_from_ast, simple_reference_from_ast,
};

/// Most references that one defined name may use, including those of the names
/// it uses. Names that double each other would otherwise grow exponentially.
const MAX_NAME_TARGETS: usize = 16_384;

#[derive(Clone)]
pub(super) struct DefinitionShape {
    /// Whether the targets alone give the value: ranges and unions of ranges.
    is_reference: bool,
    /// Number of names on the longest path below this expression.
    height: usize,
    targets: Vec<DefinedNameTarget>,
    dynamic_functions: BTreeSet<String>,
    opaque: Option<(String, String)>,
}

impl DefinitionShape {
    fn value() -> Self {
        Self {
            is_reference: false,
            height: 0,
            targets: Vec::new(),
            dynamic_functions: BTreeSet::new(),
            opaque: None,
        }
    }

    fn opaque(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            is_reference: false,
            height: 0,
            targets: Vec::new(),
            dynamic_functions: BTreeSet::new(),
            opaque: Some((code.into(), message.into())),
        }
    }

    /// Combines the operands of a computed value, or of a union when
    /// `is_reference` is set. Only a union gives repeated targets a meaning.
    fn merge_operands(operands: Vec<Self>, is_reference: bool) -> Self {
        let mut result = Self::value();
        result.is_reference = is_reference;
        let mut seen = HashSet::new();
        for operand in operands {
            result.height = result.height.max(operand.height);
            result.dynamic_functions.extend(operand.dynamic_functions);
            for target in operand.targets {
                let repeated = !is_reference
                    && match &target {
                        DefinedNameTarget::Reference(reference) => !seen.insert(reference.clone()),
                        _ => result.targets.contains(&target),
                    };
                if repeated {
                    continue;
                }
                if result.targets.len() == MAX_NAME_TARGETS {
                    return Self::opaque(
                        "name.target_limit",
                        format!("defined name uses more than {MAX_NAME_TARGETS} references"),
                    );
                }
                result.targets.push(target);
            }
        }
        result
    }

    fn into_definition(self) -> DefinedNameDefinition {
        if let Some((code, message)) = self.opaque {
            return DefinedNameDefinition::Opaque { code, message };
        }
        let dynamic_functions = self.dynamic_functions.into_iter().collect::<Vec<_>>();
        if self.is_reference {
            DefinedNameDefinition::Reference {
                targets: self.targets,
                dynamic_functions,
            }
        } else {
            DefinedNameDefinition::Value {
                targets: self.targets,
                dynamic_functions,
            }
        }
    }
}

/// Longest chain of names that use each other.
const MAX_NAME_DEPTH: usize = 32;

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
            if let Some(lambda) = self.try_bind_eta_lambda(&name.text, None, span) {
                return lambda;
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
        // The classification never refers to the formula that uses the name.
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
        if depth > MAX_NAME_DEPTH {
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
        let cache_key = (
            NameScopeKey::from_scope(defined.scope()),
            defined.name().to_lowercase(),
        );
        let known = self
            .index
            .name_shapes
            .borrow()
            .get(&cache_key)
            // Inside another name the result can depend on that name: it may
            // close a cycle or pass the depth limit.
            .filter(|shape| depth == 0 || shape.opaque.is_none())
            .cloned();
        if let Some(shape) = known {
            visited.remove(&key);
            return if depth + shape.height > MAX_NAME_DEPTH + 1 {
                DefinitionShape::opaque("name.depth", "defined name chain is too deep")
            } else {
                shape
            };
        }
        let context = match defined.scope() {
            DefinedNameScope::Sheet(sheet) => self.index.sheet_meta_by_id(sheet),
            DefinedNameScope::Workbook => self.index.first_sheet(),
        }
        .cloned();
        let mut result = match context {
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
        result.height += 1;
        if depth == 0 || result.opaque.is_none() {
            self.index
                .name_shapes
                .borrow_mut()
                .insert(cache_key, result.clone());
        }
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
            ExprKind::Binary { .. } | ExprKind::Percent(_) => {
                self.classify_chain(expr, context, visited, depth)
            }
            ExprKind::Unary { operand, .. } | ExprKind::Spill(operand) => {
                let mut shape = self.classify_expr(operand, context, visited, depth);
                shape.is_reference = false;
                shape
            }
            ExprKind::ImplicitIntersection(operand) => {
                self.classify_expr(operand, context, visited, depth)
            }
            ExprKind::Call { callee, args } => {
                let mut recalculated = None;
                if let ExprKind::Name(name) = &callee.kind
                    && name.qualifier.is_none()
                {
                    let canonical = canonical_function_name(&name.text);
                    // This includes the dynamic references OFFSET and INDIRECT.
                    if is_volatile_function(&canonical) {
                        recalculated = Some(canonical);
                    }
                }
                let mut shape = self.classify_operands(args, false, context, visited, depth);
                shape.dynamic_functions.extend(recalculated);
                shape
            }
            ExprKind::Array(array) => {
                let items = array.rows.iter().flatten();
                self.classify_operands(items, false, context, visited, depth)
            }
            ExprKind::Number(_)
            | ExprKind::Text(_)
            | ExprKind::Boolean(_)
            | ExprKind::Error(_)
            | ExprKind::Missing => DefinitionShape::value(),
        }
    }

    // Long operator chains nest on the left: follow that side in a loop.
    fn classify_chain(
        &self,
        expr: &Expr,
        context: &SheetMeta,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        let mut operands = Vec::new();
        let mut is_union = true;
        let mut computes_range = false;
        let mut current = expr;
        loop {
            match &current.kind {
                ExprKind::Binary { op, left, right } => {
                    if *op == BinaryOp::Range {
                        match simple_range_from_ast(self.index, context, left, right) {
                            Some(Ok(reference)) => {
                                let mut range = DefinitionShape::value();
                                range.is_reference = true;
                                range.targets.push(DefinedNameTarget::Reference(reference));
                                if operands.is_empty() && is_union {
                                    return range;
                                }
                                break;
                            }
                            Some(Err(message)) => {
                                return DefinitionShape::opaque("name.invalid_reference", message);
                            }
                            None => computes_range = true,
                        }
                    }
                    is_union &= *op == BinaryOp::Union;
                    operands.push(&**right);
                    current = left;
                }
                ExprKind::Percent(operand) => {
                    is_union = false;
                    current = operand;
                }
                _ => break,
            }
        }
        operands.push(current);
        let operands = operands.into_iter().rev();
        let mut shape = self.classify_operands(operands, is_union, context, visited, depth);
        if computes_range {
            shape.dynamic_functions.insert(":".to_owned());
        }
        shape
    }

    fn classify_operands<'e>(
        &self,
        operands: impl IntoIterator<Item = &'e Expr>,
        is_union: bool,
        context: &SheetMeta,
        visited: &mut BTreeSet<(Option<SheetId>, String)>,
        depth: usize,
    ) -> DefinitionShape {
        let mut shapes = Vec::new();
        for operand in operands {
            let shape = self.classify_expr(operand, context, visited, depth);
            if shape.opaque.is_some() {
                return shape;
            }
            shapes.push(shape);
        }
        let is_reference = is_union && shapes.iter().all(|shape| shape.is_reference);
        DefinitionShape::merge_operands(shapes, is_reference)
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
