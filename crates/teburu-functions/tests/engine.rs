#![cfg(feature = "family-all")]

//! Integration tests for the calculation engine and pilot function set.

#[path = "engine/environment.rs"]
mod environment;
#[path = "engine/incremental.rs"]
mod incremental;
#[path = "engine/index_references.rs"]
mod index_references;
#[path = "engine/indexing.rs"]
mod indexing;
#[path = "engine/ranges.rs"]
mod ranges;
#[path = "engine/registry.rs"]
mod registry;
#[path = "engine/regressions.rs"]
mod regressions;
#[path = "engine/values.rs"]
mod values;
#[path = "engine/workbooks.rs"]
mod workbooks;

mod common;

use std::collections::BTreeMap;

use common::Fixture;
use teburu_calc::binder::DIAG_FUNCTION_UNKNOWN;
use teburu_calc::coerce::{
    Locale, coerce_to_bool, coerce_to_number, coerce_to_text, format_number_general,
    parse_number_text,
};
use teburu_calc::error::{DIAG_ARRAY_LIMIT, DIAG_CYCLE, DIAG_FUEL_EXHAUSTED, DIAG_FUNCTION_ARITY};
use teburu_calc::functions::FunctionOrigin;
use teburu_calc::ir::{BoundArray, BoundExpr, BoundExprKind, BoundFormula, FormulaContext};
use teburu_calc::registry::{
    CallArg, FunctionCategory, FunctionContext, FunctionFactory, FunctionMetadata,
    FunctionRegistry, RegistryError, Volatility,
};
use teburu_calc::value::{
    Area, Array, ArrayError, LambdaClosure, Reference, Value, excel_error_from_literal,
};
use teburu_calc::{
    ArgMode, CalcEnvironment, Evaluator, Limits, MockEnvironment, WorkbookEvaluator,
    evaluate_formula, evaluate_formula_ast, evaluate_workbook,
};
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{CalcSettings, DefinedNameScope, Workbook};
use teburu_formula::ast::ErrorLiteral;
use teburu_formula::{Expr, ExprKind, Span, UnaryOp, parse_formula};
use teburu_functions::register_builtin_functions;

fn array_data(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}
