//! Formula binding, resolved IR, dependency extraction, reference
//! translation, evaluation semantics, and the metadata-driven function ABI for
//! Teburu's calculation pipeline.
//!
//! This crate implements both the front-end binding slice (M4-09..M4-18 under
//! ADR-0004/ADR-0016) and the first calculation-engine slice (M5-01..M5-04,
//! M5-07, M5-11, M5-15, M5-18..M5-21, M5-24, M5-26 pilot subset, M5-29 under
//! ADR-0004/ADR-0013/ADR-0015):
//!
//! - runtime values/references/bounded arrays/lambda closures ([`value`]);
//! - Excel-like coercions with injected locale, numeric text parsing, and
//!   15-significant-digit General text formatting ([`coerce`]);
//! - operators with error propagation, Excel type ordering, case-insensitive
//!   text comparison, and elementwise array lifting/broadcasting
//!   ([`operators`]);
//! - deterministic environment clock/RNG/capability hooks and fuel metering
//!   ([`mod@env`]);
//! - metadata-driven function ABI and registry with built-ins plus host custom
//!   function registration/factories ([`registry`]);
//! - pilot built-in functions across logical/info, math, text, date,
//!   lookup/reference, and lambda helper families ([`builtins`]);
//! - bound-IR evaluator with lazy arguments, lexical `LET`/`LAMBDA` closures,
//!   recursive cell evaluation, memoization, cycle detection, and resource
//!   limits ([`eval`]);
//! - deterministic workbook evaluation with runtime overlays ([`workbook_eval`]).
//!
//! # Modules
//!
//! - [`ir`] — owned, deterministic resolved/bound IR types with source spans.
//! - [`binder`] — [`bind_formula`], [`bind_formula_ast`], [`bind_workbook`],
//!   [`bind_shared_formula_member`], [`BindOptions`], and diagnostics.
//! - [`deps`] — deterministic dependency extraction ([`extract_dependencies`]).
//! - [`translate`] — relative/absolute reference translation and shared-formula
//!   expansion ([`translate_formula`], [`translate_ast`],
//!   [`expand_shared_formula`], [`translate_bound_formula`]).
//! - [`functions`] — function-name classification, volatility/capability
//!   lists, and the object-safe [`FunctionResolver`] hook.
//! - [`value`] — runtime [`Value`], bounded [`value::Array`], [`Reference`],
//!   and [`LambdaClosure`] model.
//! - [`coerce`] — [`Locale`], coercion matrix, numeric text parsing, and
//!   number formatting.
//! - [`operators`] — unary/binary Excel operators and array lifting.
//! - [`mod@env`] — [`CalcEnvironment`], [`MockEnvironment`], and [`Fuel`].
//! - [`registry`] — [`FunctionRegistry`], [`FunctionMetadata`], and the
//!   [`Function`] / [`FunctionContext`] ABI.
//! - [`helpers`] — public function-authoring helpers (argument coercion,
//!   array lifting, reference iteration, lambda invocation context).
//! - [`criteria`] — reusable [`Criteria`] matching and wildcard helpers.
//! - [`builtins`] — pilot built-in function set registration.
//! - [`eval`] — [`Evaluator`] for bound IR/formulas/cells.
//! - [`workbook_eval`] — [`WorkbookEvaluator`] and [`WorkbookEvaluation`].
//! - [`error`] — typed [`EvalError`], [`FunctionError`], and stable diagnostic
//!   codes.
//!
//! # Implemented vs. deferred in this slice
//!
//! Implemented: runtime values/coercions/operators, environment/fuel/limits,
//! function registry/ABI and authoring helpers, pilot built-in function set,
//! `LET`/`LAMBDA` closures with higher-order helpers, bound-IR/raw/AST
//! evaluation, recursive workbook evaluation with names/ranges/tables/cycles,
//! and runtime overlays.
//!
//! Deferred/document gaps: full M6 function catalog; number-format engine for
//! `TEXT`/`DOLLAR`/`FIXED` (only General number-to-text is implemented);
//! dynamic references (`INDIRECT`/`OFFSET`); spill materialization and `#`
//! spill-range evaluation; iterative circular calculation; locale date/currency
//! text parsing intricacies; exact Unicode/collation parity; and incremental
//! dirty-subgraph recalculation. Behavior is derived from documentation and
//! synthetic fixtures with no real Excel oracle; ambiguous corners are tracked
//! as unverified Excel parity (see [`coerce`] and [`operators`] docs).
//!
//! # Binding policy summary
//!
//! | Situation | Result | Failure classification |
//! |---|---|---|
//! | Parse error, empty text, R1C1 | [`BindStatus::Opaque`], raw preserved, no IR | `#TB-CALC-FORMULA-PARSE` / `TB-CALC-FORMULA-OPAQUE`, blocked recalculation |
//! | Data-table formula | opaque | `TB-CALC-DATA-TABLE-OPAQUE`, blocked recalculation |
//! | Shared member with missing/untranslatable master | opaque | `TB-CALC-SHARED-MASTER-MISSING` / `TB-CALC-SHARED-TRANSLATION` |
//! | Unknown name/function | bound with unresolved node | evaluates to `#NAME?` later; diagnostic emitted |
//! | Missing sheet / reversed 3D / bad structured ref / spill operand | bound with unresolved/invalid node | evaluates to `#REF!`/`#VALUE!` later; diagnostic emitted |
//! | Undeclared external workbook | bound to typed [`ir::ExternalTarget`] | `TB-CALC-EXTERNAL-UNDECLARED` warning; never followed |
//! | Hand-built AST out of grid | `#REF!` error node with diagnostic | never clamped |
//!
//! `LET`/`LAMBDA` locals use numeric [`ir::LocalId`]s and take precedence over
//! defined names; `_xlpm.` prefixes are matched case-insensitively by their
//! stripped base. Sheet-scoped names shadow workbook-scoped names; accessed
//! through a sheet qualifier, the named sheet's scope is searched before the
//! workbook scope.
//!
//! # Example: bind and extract dependencies
//!
//! ```
//! use teburu_calc::{BindOptions, bind_formula, extract_dependencies};
//! use teburu_core::{
//!     CellAddr, Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookId,
//! };
//!
//! let workbook_id = WorkbookId::derive(&[b"calc-doc-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let sheet = Sheet::new(
//!     sheet_id.clone(),
//!     SheetName::new("Sheet1").expect("valid sheet name"),
//!     SheetKind::Worksheet,
//! );
//! let mut workbook = Workbook::new(workbook_id);
//! workbook.add_sheet(sheet).expect("sheet added");
//!
//! let anchor = CellAddr::parse_a1("C1").expect("valid cell");
//! let options = BindOptions::new().with_anchor(anchor);
//! let result = bind_formula(&workbook, &sheet_id, "=A1+$B$2", &options);
//! assert!(result.bound.is_some());
//! let bound = result.bound.as_ref().expect("bound formula");
//! let deps = extract_dependencies(bound);
//! assert_eq!(deps.dependencies.len(), 2);
//! ```
//!
//! # Example: translate a formula
//!
//! ```
//! use teburu_calc::translate_formula;
//!
//! let result = translate_formula("=A1+$B$2", 1, 1);
//! let translated = result.translated.expect("translated");
//! assert_eq!(translated.canonical, "B2+$B$2");
//! assert_eq!(translated.with_equals, "=B2+$B$2");
//! ```

#![forbid(unsafe_code)]

pub mod binder;
pub mod builtins;
pub mod coerce;
pub mod criteria;
pub mod deps;
pub mod env;
pub mod error;
pub mod eval;
pub mod functions;
pub mod helpers;
pub mod ir;
pub mod operators;
pub mod registry;
pub mod translate;
pub mod value;
pub mod workbook_eval;

pub use binder::{
    BindFailure, BindOptions, BindResult, BindStatus, BoundCellFormula, BoundWorkbook,
    bind_document, bind_formula, bind_formula_ast, bind_shared_formula_member, bind_workbook,
};
pub use builtins::register_all as register_builtin_functions;
pub use coerce::{
    Locale, MAX_SIGNIFICANT_DIGITS, coerce_to_bool, coerce_to_number, coerce_to_text,
    format_number_general, parse_number_text,
};
pub use criteria::Criteria;
pub use deps::{
    Dependency, DependencyKind, DependencyMode, DependencySet, extract_dependencies,
    extract_dependencies_with_mode, extract_result_dependencies,
};
pub use env::{CalcEnvironment, Fuel, MockEnvironment};
pub use error::{
    DIAG_ARRAY_LIMIT, DIAG_CYCLE, DIAG_FUEL_EXHAUSTED, DIAG_FUNCTION_ARITY, DIAG_RECURSION_LIMIT,
    DIAG_UNSUPPORTED, EvalError, FunctionError, FunctionResult,
};
pub use eval::{
    CellKey, Evaluation, Evaluator, evaluate_formula, evaluate_formula_ast, evaluate_formula_at,
};
pub use functions::{
    BASELINE_FUNCTIONS, CAPABILITY_FUNCTIONS, FunctionOrigin, FunctionResolver, VOLATILE_FUNCTIONS,
    canonical_function_name, is_capability_function, is_dynamic_function,
    is_known_builtin_function, is_volatile_function,
};
pub use ir::{
    BoundArray, BoundExpr, BoundExprKind, BoundFormula, BoundName, BoundReference,
    BoundStructuredReference, BoundTableColumn, CallTarget, DefinedNameDefinition,
    DefinedNameTarget, ExternalTarget, FormulaContext, FunctionSymbol, LambdaParam, LocalBinding,
    LocalId, LocalRef, NameResolution, ReferenceForm, ReferenceResolution, SheetTarget,
    StructuredStatus, UnresolvedReference,
};
pub use operators::{apply_binary, apply_percent, apply_unary, compare_text, compare_values};
pub use registry::{
    ArgMode, ArrayBehavior, CallArg, Function, FunctionCategory, FunctionContext,
    FunctionDefinition, FunctionFactory, FunctionMetadata, FunctionRegistry, RegisteredFunction,
    RegistryError, Volatility,
};
pub use teburu_core::limits::Limits;
pub use translate::{
    BoundTranslateResult, TranslateResult, TranslateStatus, TranslatedFormula, TranslationError,
    TranslationErrorKind, expand_shared_formula, translate_ast, translate_bound_expr,
    translate_bound_formula, translate_formula, translate_formula_with_limits,
};
pub use value::{
    Area, Array as RuntimeArray, ArrayError, LambdaClosure, Reference, Value,
    excel_error_from_literal,
};
pub use workbook_eval::{WorkbookEvaluation, WorkbookEvaluator, evaluate_workbook};
