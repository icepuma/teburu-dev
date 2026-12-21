use super::{
    BTreeSet, BinaryOp, CellAddr, DefinedName, Expr, ExprKind, ExtractedRef, Extraction, MAX_COLS,
    MAX_ROWS, ModelIndex, ParsedFormula, RangeBounds, RangeSpec, RefTarget, RefWalker,
    ReferenceKind, ReferenceMarker, ResolutionStatus, SheetMeta, SheetRange, SimpleOperand,
    StructuredReference, binding_name, build_ref_range_spec, combine_qualifiers, dynamic_spec,
    external_range_spec, function_base, ids, is_volatile_function, normalize_local_name,
    reference_kind_for_qualifier, sheet_range_text, simple_operand, structured_spec,
    unresolved_name_spec,
};

impl<'a> RefWalker<'a> {
    pub(super) fn extract(
        index: &'a ModelIndex,
        current_sheet: &'a SheetMeta,
        anchor: Option<CellAddr>,
        formula: &ParsedFormula,
    ) -> Extraction {
        let mut walker = Self {
            index,
            current_sheet,
            anchor,
            locals: Vec::new(),
            spill: false,
            extraction: Extraction {
                refs: Vec::new(),
                dynamic_functions: BTreeSet::new(),
                volatile_functions: BTreeSet::new(),
            },
        };
        walker.walk_expr(formula.expr());
        walker.extraction
    }

    fn push_range(
        &mut self,
        spec: RangeSpec,
        reference_kind: ReferenceKind,
        marker: ReferenceMarker,
    ) {
        let resolution = spec.resolution;
        self.extraction.refs.push(ExtractedRef {
            target: RefTarget::Range(Box::new(spec)),
            reference_kind,
            marker,
            resolution,
            spill: self.spill,
        });
    }

    fn push_defined_name(&mut self, defined: &DefinedName) {
        let id =
            ids::defined_name_node_id(&self.index.workbook_id, defined.scope(), defined.name());
        self.extraction.refs.push(ExtractedRef {
            target: RefTarget::DefinedNameNode(id),
            reference_kind: ReferenceKind::DefinedName,
            marker: ReferenceMarker::Static,
            resolution: ResolutionStatus::Resolved,
            spill: self.spill,
        });
    }

    fn is_local(&self, text: &str) -> bool {
        let lowered = text.to_lowercase();
        if lowered.starts_with("_xlpm.") {
            return true;
        }
        let normalized = normalize_local_name(text);
        self.locals.iter().any(|local| local == &normalized)
    }

    fn walk_expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Number(_)
            | ExprKind::Text(_)
            | ExprKind::Boolean(_)
            | ExprKind::Error(_)
            | ExprKind::Missing => {}
            ExprKind::CellRef(cell) => {
                if let Ok(addr) = CellAddr::new(cell.row, cell.col) {
                    let bounds = RangeBounds::Cells {
                        top_left: addr,
                        bottom_right: addr,
                    };
                    let spec = build_ref_range_spec(
                        self.index,
                        self.current_sheet,
                        cell.qualifier.as_ref(),
                        bounds,
                    );
                    let kind =
                        reference_kind_for_qualifier(cell.qualifier.as_ref(), ReferenceKind::Cell);
                    self.push_range(spec, kind, ReferenceMarker::Static);
                }
            }
            ExprKind::ColumnRef(column) => {
                if column.col >= 1 && column.col <= MAX_COLS {
                    let bounds = RangeBounds::whole_columns(column.col, column.col);
                    let spec = build_ref_range_spec(
                        self.index,
                        self.current_sheet,
                        column.qualifier.as_ref(),
                        bounds,
                    );
                    let kind = reference_kind_for_qualifier(
                        column.qualifier.as_ref(),
                        ReferenceKind::WholeColumns,
                    );
                    self.push_range(spec, kind, ReferenceMarker::Static);
                }
            }
            ExprKind::RowRef(row) => {
                if row.row >= 1 && row.row <= MAX_ROWS {
                    let bounds = RangeBounds::whole_rows(row.row, row.row);
                    let spec = build_ref_range_spec(
                        self.index,
                        self.current_sheet,
                        row.qualifier.as_ref(),
                        bounds,
                    );
                    let kind = reference_kind_for_qualifier(
                        row.qualifier.as_ref(),
                        ReferenceKind::WholeRows,
                    );
                    self.push_range(spec, kind, ReferenceMarker::Static);
                }
            }
            ExprKind::Name(name) => self.walk_name(name),
            ExprKind::StructuredRef(reference) => self.walk_structured(reference),
            ExprKind::Unary { operand, .. } | ExprKind::ImplicitIntersection(operand) => {
                self.walk_expr(operand);
            }
            ExprKind::Spill(operand) => {
                let previous = self.spill;
                self.spill = true;
                self.walk_expr(operand);
                self.spill = previous;
            }
            ExprKind::Binary { .. } | ExprKind::Percent(_) => self.walk_chain(expr),
            ExprKind::Call { callee, args } => {
                self.walk_call(expr, callee, args);
            }
            ExprKind::Array(array) => {
                for row in &array.rows {
                    for element in row {
                        self.walk_expr(element);
                    }
                }
            }
        }
    }

    // Long operator chains nest on the left: follow that side in a loop.
    fn walk_chain(&mut self, expr: &Expr) {
        let mut rights = Vec::new();
        let mut current = expr;
        loop {
            match &current.kind {
                ExprKind::Binary { op, left, right } => {
                    if *op == BinaryOp::Range && self.try_walk_combined_range(left, right) {
                        break;
                    }
                    rights.push(right);
                    current = left;
                }
                ExprKind::Percent(operand) => current = operand,
                _ => {
                    self.walk_expr(current);
                    break;
                }
            }
        }
        for right in rights.into_iter().rev() {
            self.walk_expr(right);
        }
    }

    fn walk_name(&mut self, name: &teburu_formula::Name) {
        if self.is_local(&name.text) {
            return;
        }
        if let Some(qualifier) = name.qualifier.as_ref() {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let spec = external_range_spec(
                    workbook_name,
                    &sheet_range_text(&qualifier.sheets),
                    None,
                    Some(name.text.as_str()),
                );
                self.push_range(spec, ReferenceKind::External, ReferenceMarker::Static);
                return;
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    let sheet_meta = self.index.sheet_meta_by_folded(sheet_name);
                    if let Some(sheet_meta) = sheet_meta
                        && let Some(defined) =
                            self.index.defined_name(Some(&sheet_meta.id), &name.text)
                    {
                        self.push_defined_name(defined);
                        return;
                    }
                    let spec = unresolved_name_spec(
                        self.index,
                        name.qualifier.as_ref(),
                        self.current_sheet,
                        &name.text,
                    );
                    self.push_range(spec, ReferenceKind::DefinedName, ReferenceMarker::Static);
                }
                SheetRange::Range { .. } => {
                    let spec = unresolved_name_spec(
                        self.index,
                        name.qualifier.as_ref(),
                        self.current_sheet,
                        &name.text,
                    );
                    self.push_range(spec, ReferenceKind::DefinedName, ReferenceMarker::Static);
                }
            }
            return;
        }
        if let Some(defined) = self
            .index
            .defined_name(Some(&self.current_sheet.id), &name.text)
        {
            self.push_defined_name(defined);
            return;
        }
        let spec = unresolved_name_spec(self.index, None, self.current_sheet, &name.text);
        self.push_range(spec, ReferenceKind::DefinedName, ReferenceMarker::Static);
    }

    fn walk_structured(&mut self, reference: &StructuredReference) {
        let spec = structured_spec(self.index, self.current_sheet, self.anchor, reference);
        self.push_range(spec, ReferenceKind::Structured, ReferenceMarker::Static);
    }

    fn try_walk_combined_range(&mut self, left: &Expr, right: &Expr) -> bool {
        let Some(left_operand) = simple_operand(left) else {
            return false;
        };
        let Some(right_operand) = simple_operand(right) else {
            return false;
        };
        let (qualifier, bounds, default_kind) = match (left_operand, right_operand) {
            (
                SimpleOperand::Cell {
                    qualifier: left_qualifier,
                    addr: left_addr,
                },
                SimpleOperand::Cell {
                    qualifier: right_qualifier,
                    addr: right_addr,
                },
            ) => {
                let Some(combined) = combine_qualifiers(left_qualifier, right_qualifier) else {
                    return false;
                };
                (
                    combined,
                    RangeBounds::cells(left_addr, right_addr),
                    ReferenceKind::Range,
                )
            }
            (
                SimpleOperand::Column {
                    qualifier: left_qualifier,
                    col: left_col,
                },
                SimpleOperand::Column {
                    qualifier: right_qualifier,
                    col: right_col,
                },
            ) => {
                let Some(combined) = combine_qualifiers(left_qualifier, right_qualifier) else {
                    return false;
                };
                (
                    combined,
                    RangeBounds::whole_columns(left_col, right_col),
                    ReferenceKind::WholeColumns,
                )
            }
            (
                SimpleOperand::Row {
                    qualifier: left_qualifier,
                    row: left_row,
                },
                SimpleOperand::Row {
                    qualifier: right_qualifier,
                    row: right_row,
                },
            ) => {
                let Some(combined) = combine_qualifiers(left_qualifier, right_qualifier) else {
                    return false;
                };
                (
                    combined,
                    RangeBounds::whole_rows(left_row, right_row),
                    ReferenceKind::WholeRows,
                )
            }
            _ => return false,
        };
        let spec = build_ref_range_spec(self.index, self.current_sheet, qualifier, bounds);
        let kind = reference_kind_for_qualifier(qualifier, default_kind);
        self.push_range(spec, kind, ReferenceMarker::Static);
        true
    }

    fn walk_call(&mut self, call_expr: &Expr, callee: &Expr, args: &[Expr]) {
        let base = match &callee.kind {
            ExprKind::Name(name) if name.qualifier.is_none() => function_base(&name.text),
            _ => String::new(),
        };
        if matches!(base.as_str(), "INDIRECT" | "OFFSET") {
            self.extraction.dynamic_functions.insert(base.clone());
            let spec = dynamic_spec(&base, &call_expr.to_string());
            self.push_range(spec, ReferenceKind::Dynamic, ReferenceMarker::Dynamic);
        }
        if is_volatile_function(&base) {
            self.extraction.volatile_functions.insert(base.clone());
        }
        if base == "LET" && args.len() >= 3 && args.len() % 2 == 1 {
            let binding_count = (args.len() - 1) / 2;
            let start_locals = self.locals.len();
            for binding in 0..binding_count {
                let name_expr = &args[binding * 2];
                let value_expr = &args[binding * 2 + 1];
                self.walk_expr(value_expr);
                if let Some(local) = binding_name(name_expr) {
                    self.locals.push(local);
                }
            }
            if let Some(last) = args.last() {
                self.walk_expr(last);
            }
            self.locals.truncate(start_locals);
            return;
        }
        if base == "LAMBDA" && !args.is_empty() {
            let start_locals = self.locals.len();
            if let Some((body, params)) = args.split_last() {
                for param in params {
                    if let Some(local) = binding_name(param) {
                        self.locals.push(local);
                    }
                }
                self.walk_expr(body);
            }
            self.locals.truncate(start_locals);
            return;
        }
        if !matches!(callee.kind, ExprKind::Name(_)) {
            self.walk_expr(callee);
        }
        for arg in args {
            self.walk_expr(arg);
        }
    }
}
