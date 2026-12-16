//! Integration tests for formula binding, dependency extraction, and
//! shared-formula/reference translation.

#[path = "binder/dependencies.rs"]
mod dependencies;
#[path = "binder/edge_cases.rs"]
mod edge_cases;
#[path = "binder/functions.rs"]
mod functions;
#[path = "binder/geometry.rs"]
mod geometry;
#[path = "binder/names.rs"]
mod names;
#[path = "binder/references.rs"]
mod references;
#[path = "binder/shared.rs"]
mod shared;
#[path = "binder/tables.rs"]
mod tables;
#[path = "binder/translation.rs"]
mod translation;

use std::collections::BTreeMap;
use std::sync::Arc;

use teburu_calc::binder::{
    BindFailure, BindStatus, DIAG_DATA_TABLE_OPAQUE, DIAG_EXTERNAL_UNDECLARED, DIAG_FORMULA_OPAQUE,
    DIAG_FORMULA_PARSE, DIAG_FUNCTION_UNKNOWN, DIAG_LAMBDA_ARITY, DIAG_LAMBDA_PARAM,
    DIAG_LET_ARITY, DIAG_LET_BINDING, DIAG_NAME_OPAQUE, DIAG_NAME_TARGET_UNRESOLVED,
    DIAG_NAME_UNKNOWN, DIAG_REF_OUT_OF_BOUNDS, DIAG_REF_UNRESOLVED, DIAG_SHARED_MASTER_MISSING,
    DIAG_SHARED_TRANSLATION, DIAG_SPILL_INVALID, DIAG_SPILL_LEGACY_CONTEXT,
    DIAG_STRUCTURED_UNRESOLVED, bind_document, bind_formula, bind_formula_ast,
    bind_shared_formula_member, bind_workbook,
};
use teburu_calc::deps::{
    DIAG_DEPENDENCY_UNRESOLVED, Dependency, DependencyMode, extract_dependencies,
    extract_dependencies_with_mode, extract_result_dependencies,
};
use teburu_calc::functions::{
    FunctionOrigin, FunctionResolver, canonical_function_name, is_capability_function,
    is_dynamic_function, is_known_builtin_function, is_volatile_function,
};
use teburu_calc::ir::{
    BoundExpr, BoundExprKind, BoundFormula, BoundReference, CallTarget, DefinedNameDefinition,
    DefinedNameTarget, FormulaContext, NameResolution, ReferenceForm, ReferenceResolution,
    SheetTarget, StructuredStatus,
};
use teburu_calc::translate::{
    DIAG_TRANSLATE_ERROR, TranslateStatus, TranslationErrorKind, expand_shared_formula,
    translate_ast, translate_bound_formula, translate_formula,
};
use teburu_calc::{BindOptions, translate_formula_with_limits};
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::diagnostic::Severity;
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{Package, PackagePart, PartName};
use teburu_core::sheet::{Cell, Formula as CoreFormula, FormulaKind, Sheet, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::{
    DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink, Table, TableColumn, Workbook,
};
use teburu_formula::{
    BinaryOp, CellRef as AstCellRef, ColumnRef as AstColumnRef, ErrorLiteral, Expr, ExprKind,
    Name as AstName, ReferenceQualifier, RowRef as AstRowRef, SheetRange, Span, UnaryOp,
    parse_formula, parse_structured_reference,
};

struct Fixture {
    workbook: Workbook,
    sheets: BTreeMap<String, SheetId>,
}

impl Fixture {
    fn new(sheet_names: &[&str]) -> Self {
        let workbook_id = WorkbookId::derive(&[b"teburu-calc-tests"]);
        let mut workbook = Workbook::new(workbook_id);
        let mut sheets = BTreeMap::new();
        for name in sheet_names {
            let sheet_id = SheetId::derive_for_workbook(workbook.id(), name);
            let sheet = Sheet::from_name(sheet_id.clone(), *name, SheetKind::Worksheet)
                .expect("valid sheet name");
            workbook.add_sheet(sheet).expect("sheet added");
            sheets.insert((*name).to_owned(), sheet_id);
        }
        Self { workbook, sheets }
    }

    fn sheet(&self, name: &str) -> SheetId {
        self.sheets
            .get(name)
            .cloned()
            .expect("fixture sheet exists")
    }

    fn add_name(&mut self, name: &str, scope: DefinedNameScope, refers_to: &str) {
        let defined = DefinedName::new(name, scope, refers_to).expect("defined name valid");
        self.workbook
            .add_defined_name(defined)
            .expect("defined name added");
    }

    fn add_name_full(
        &mut self,
        name: &str,
        scope: DefinedNameScope,
        refers_to: &str,
        hidden: bool,
        builtin: bool,
    ) {
        let mut defined = DefinedName::new(name, scope, refers_to).expect("defined name valid");
        if hidden {
            defined = defined.with_hidden(true);
        }
        if builtin {
            defined = defined.with_builtin(true);
        }
        self.workbook
            .add_defined_name(defined)
            .expect("defined name added");
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    fn add_table(
        &mut self,
        id: u32,
        name: &str,
        sheet: &str,
        range: &str,
        columns: Vec<TableColumn>,
        header: bool,
        totals: bool,
    ) {
        let sheet_id = self.sheet(sheet);
        let table = Table::new(
            id,
            name,
            sheet_id,
            RangeRef::parse_a1(range).expect("table range"),
            columns,
        )
        .expect("table valid")
        .with_header_row(header)
        .with_totals_row(totals);
        self.workbook.add_table(table).expect("table added");
    }

    fn add_external(&mut self, index: u32, target: &str, sheets: &[&str]) {
        let book = ExternalBookRef::new(target)
            .expect("external target")
            .with_sheet_names(sheets.iter().copied());
        let link = ExternalLink::new(index, book).expect("external link");
        self.workbook
            .add_external_link(link)
            .expect("external link added");
    }

    fn set_value(&mut self, sheet: &str, a1: &str, value: CellValue) {
        let sheet_id = self.sheet(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid address");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .set_value(addr, value);
    }

    fn set_formula(&mut self, sheet: &str, a1: &str, raw: &str, kind: FormulaKind) {
        let sheet_id = self.sheet(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid address");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .insert(addr, Cell::from_formula(CoreFormula::new(raw, kind)));
    }

    fn bind(&self, sheet: &str, raw: &str) -> teburu_calc::BindResult {
        let sheet_id = self.sheet(sheet);
        bind_formula(&self.workbook, &sheet_id, raw, &BindOptions::default())
    }

    fn bind_with(&self, sheet: &str, raw: &str, options: &BindOptions) -> teburu_calc::BindResult {
        let sheet_id = self.sheet(sheet);
        bind_formula(&self.workbook, &sheet_id, raw, options)
    }

    fn bind_at(&self, sheet: &str, raw: &str, a1: &str) -> teburu_calc::BindResult {
        let options = BindOptions::new().with_anchor(CellAddr::parse_a1(a1).expect("anchor"));
        self.bind_with(sheet, raw, &options)
    }
}

fn column(id: u32, name: &str) -> TableColumn {
    TableColumn::new(id, name).expect("valid column")
}

fn bound_formula(result: &teburu_calc::BindResult) -> BoundFormula {
    assert_eq!(
        result.status,
        BindStatus::Bound,
        "expected bound formula; diagnostics: {:?}",
        result.diagnostics
    );
    result.bound.clone().expect("bound formula present")
}

fn bound_ref(expr: &BoundExpr) -> &BoundReference {
    match &expr.kind {
        BoundExprKind::Reference(reference) => reference,
        other => panic!("expected reference, found {other:?}"),
    }
}

fn diagnostic_codes(result: &teburu_calc::BindResult) -> Vec<&str> {
    result
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

fn has_note(result: &teburu_calc::BindResult, code: &str, note: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code && diagnostic.notes.iter().any(|n| n == note))
}

struct TestResolver;

impl FunctionResolver for TestResolver {
    fn resolve_function(&self, canonical_name: &str, _raw_name: &str) -> Option<FunctionOrigin> {
        match canonical_name {
            "MYVBA" => Some(FunctionOrigin::Vba),
            "MYHOST" => Some(FunctionOrigin::Host),
            _ => None,
        }
    }
}

fn collect_refs<'a>(expr: &'a BoundExpr, out: &mut Vec<&'a BoundReference>) {
    match &expr.kind {
        BoundExprKind::Reference(reference) => out.push(reference),
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand)
        | BoundExprKind::Spill { operand, .. } => collect_refs(operand, out),
        BoundExprKind::Binary { left, right, .. } => {
            collect_refs(left, out);
            collect_refs(right, out);
        }
        BoundExprKind::Call { callee, args, .. } => {
            if let Some(callee) = callee {
                collect_refs(callee, out);
            }
            for arg in args {
                collect_refs(arg, out);
            }
        }
        BoundExprKind::Array(array) => {
            for row in &array.rows {
                for item in row {
                    collect_refs(item, out);
                }
            }
        }
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_refs(&binding.value, out);
            }
            collect_refs(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_refs(body, out),
        _ => {}
    }
}

fn collect_structured<'a>(
    expr: &'a BoundExpr,
    out: &mut Vec<&'a teburu_calc::ir::BoundStructuredReference>,
) {
    match &expr.kind {
        BoundExprKind::StructuredReference(structured) => out.push(structured),
        BoundExprKind::Binary { left, right, .. } => {
            collect_structured(left, out);
            collect_structured(right, out);
        }
        BoundExprKind::Call { callee, args, .. } => {
            if let Some(callee) = callee {
                collect_structured(callee, out);
            }
            for arg in args {
                collect_structured(arg, out);
            }
        }
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand) => collect_structured(operand, out),
        _ => {}
    }
}

fn collect_function_names(expr: &BoundExpr, out: &mut Vec<String>) {
    match &expr.kind {
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            if let CallTarget::Function(symbol) = target {
                out.push(symbol.canonical_name.clone());
            }
            if let Some(callee) = callee {
                collect_function_names(callee, out);
            }
            for arg in args {
                collect_function_names(arg, out);
            }
        }
        BoundExprKind::Binary { left, right, .. } => {
            collect_function_names(left, out);
            collect_function_names(right, out);
        }
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand)
        | BoundExprKind::Spill { operand, .. } => collect_function_names(operand, out),
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_function_names(&binding.value, out);
            }
            collect_function_names(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_function_names(body, out),
        _ => {}
    }
}

fn collect_functions<'a>(expr: &'a BoundExpr, out: &mut Vec<&'a teburu_calc::ir::FunctionSymbol>) {
    match &expr.kind {
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            if let CallTarget::Function(symbol) = target {
                out.push(symbol);
            }
            if let Some(callee) = callee {
                collect_functions(callee, out);
            }
            for arg in args {
                collect_functions(arg, out);
            }
        }
        BoundExprKind::Binary { left, right, .. } => {
            collect_functions(left, out);
            collect_functions(right, out);
        }
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand)
        | BoundExprKind::Spill { operand, .. } => collect_functions(operand, out),
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_functions(&binding.value, out);
            }
            collect_functions(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_functions(body, out),
        _ => {}
    }
}

fn synthetic_ast(state: &mut u64, depth: usize) -> Expr {
    fn next(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *state >> 16
    }
    let span = Span::new(0, 1);
    let base = match next(state) % 11 {
        0 => ExprKind::Number(1.5),
        1 => ExprKind::Text("x".to_owned()),
        2 => ExprKind::Boolean(true),
        3 => ExprKind::Error(ErrorLiteral::Div0),
        4 => ExprKind::CellRef(AstCellRef {
            qualifier: if next(state).is_multiple_of(3) {
                Some(ReferenceQualifier {
                    workbook: None,
                    sheets: SheetRange::Single("Sheet1".to_owned()),
                })
            } else {
                None
            },
            col: u32::try_from(next(state) % 16_388).unwrap_or(1),
            row: u32::try_from(next(state) % 1_048_580).unwrap_or(1),
            col_abs: next(state).is_multiple_of(2),
            row_abs: next(state).is_multiple_of(2),
        }),
        5 => ExprKind::ColumnRef(AstColumnRef {
            qualifier: None,
            col: u32::try_from(next(state) % 16_387).unwrap_or(1),
            abs: next(state).is_multiple_of(2),
        }),
        6 => ExprKind::RowRef(AstRowRef {
            qualifier: None,
            row: u32::try_from(next(state) % 1_048_579).unwrap_or(1),
            abs: next(state).is_multiple_of(2),
        }),
        7 => ExprKind::Name(AstName {
            qualifier: None,
            text: format!("Name{}", next(state) % 5),
        }),
        8 => ExprKind::Missing,
        9 => ExprKind::StructuredRef(
            parse_structured_reference("[@Col]").expect("valid structured ref"),
        ),
        _ => ExprKind::Number(0.0),
    };
    if depth == 0 {
        return Expr::new(base, span);
    }
    match next(state) % 8 {
        0 => Expr::new(
            ExprKind::Unary {
                op: if next(state).is_multiple_of(2) {
                    UnaryOp::Plus
                } else {
                    UnaryOp::Minus
                },
                operand: Box::new(synthetic_ast(state, depth - 1)),
            },
            span,
        ),
        1 => Expr::new(
            ExprKind::Binary {
                op: if next(state).is_multiple_of(2) {
                    BinaryOp::Range
                } else {
                    BinaryOp::Add
                },
                left: Box::new(synthetic_ast(state, depth - 1)),
                right: Box::new(synthetic_ast(state, depth - 1)),
            },
            span,
        ),
        2 => Expr::new(
            ExprKind::Call {
                callee: Box::new(Expr::new(
                    ExprKind::Name(AstName {
                        qualifier: None,
                        text: if next(state).is_multiple_of(2) {
                            "SUM".to_owned()
                        } else {
                            format!("UNKNOWN{}", next(state) % 3)
                        },
                    }),
                    span,
                )),
                args: vec![synthetic_ast(state, depth - 1)],
            },
            span,
        ),
        3 => Expr::new(
            ExprKind::Array(teburu_formula::ArrayConstant {
                rows: vec![vec![synthetic_ast(state, depth - 1)]],
            }),
            span,
        ),
        4 => Expr::new(
            ExprKind::Spill(Box::new(synthetic_ast(state, depth - 1))),
            span,
        ),
        5 => Expr::new(
            ExprKind::ImplicitIntersection(Box::new(synthetic_ast(state, depth - 1))),
            span,
        ),
        _ => Expr::new(base, span),
    }
}
