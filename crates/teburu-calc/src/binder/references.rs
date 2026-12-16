use super::{
    AstCellRef, AstColumnRef, AstRowRef, Binder, BoundExpr, BoundExprKind, BoundReference,
    CellAddr, CoreCellRef, CoreColumnRef, CoreRowRef, DIAG_REF_OUT_OF_BOUNDS, ErrorLiteral, Expr,
    RangeRef, ReferenceQualifier, Severity, Span, resolve_bound_reference, simple_range_from_ast,
};

impl Binder<'_> {
    fn bind_reference_bounds(
        &mut self,
        qualifier: Option<&ReferenceQualifier>,
        bounds: RangeRef,
        span: Span,
    ) -> BoundReference {
        let reference = resolve_bound_reference(self.index, &self.current, qualifier, bounds);
        self.report_unresolved_reference(&reference, span);
        reference
    }

    pub(super) fn bind_cell_ref(&mut self, cell: &AstCellRef, span: Span) -> BoundExpr {
        let addr = match CellAddr::new(cell.row, cell.col) {
            Ok(addr) => addr,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("cell reference is outside worksheet bounds: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let bounds = RangeRef::single(CoreCellRef::with_absolute(addr, cell.col_abs, cell.row_abs));
        let reference = self.bind_reference_bounds(cell.qualifier.as_ref(), bounds, span);
        BoundExpr::new(BoundExprKind::Reference(reference), span)
    }

    pub(super) fn bind_column_ref(&mut self, column: &AstColumnRef, span: Span) -> BoundExpr {
        let col = match CoreColumnRef::with_absolute(column.col, column.abs) {
            Ok(col) => col,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("column reference is outside worksheet bounds: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let bounds = match RangeRef::whole_columns(col, col) {
            Ok(bounds) => bounds,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("invalid column range: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let reference = self.bind_reference_bounds(column.qualifier.as_ref(), bounds, span);
        BoundExpr::new(BoundExprKind::Reference(reference), span)
    }

    pub(super) fn bind_row_ref(&mut self, row: &AstRowRef, span: Span) -> BoundExpr {
        let row_ref = match CoreRowRef::with_absolute(row.row, row.abs) {
            Ok(row_ref) => row_ref,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("row reference is outside worksheet bounds: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let bounds = match RangeRef::whole_rows(row_ref, row_ref) {
            Ok(bounds) => bounds,
            Err(error) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("invalid row range: {error}"),
                    span,
                );
                return BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span);
            }
        };
        let reference = self.bind_reference_bounds(row.qualifier.as_ref(), bounds, span);
        BoundExpr::new(BoundExprKind::Reference(reference), span)
    }

    pub(super) fn try_bind_simple_range(
        &mut self,
        left: &Expr,
        right: &Expr,
        span: Span,
    ) -> Option<BoundExpr> {
        let result = simple_range_from_ast(self.index, &self.current, left, right)?;
        let bound = match result {
            Ok(reference) => {
                self.report_unresolved_reference(&reference, span);
                BoundExpr::new(BoundExprKind::Reference(reference), span)
            }
            Err(message) => {
                self.push_diag(
                    DIAG_REF_OUT_OF_BOUNDS,
                    Severity::Error,
                    format!("range reference is invalid: {message}"),
                    span,
                );
                BoundExpr::new(BoundExprKind::Error(ErrorLiteral::Ref), span)
            }
        };
        Some(bound)
    }
}
