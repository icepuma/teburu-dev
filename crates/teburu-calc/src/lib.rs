//! Formula binding, resolved IR, dependency extraction, reference
//! translation, evaluation semantics, and the metadata-driven function ABI for
//! Teburu's calculation pipeline.
//!
//! This crate implements the front-end binding slice (M4-09..M4-18 under
//! ADR-0004/ADR-0016) and the calculation-engine slices (M5 under
//! ADR-0004/ADR-0013/ADR-0015), including dynamic arrays/spills, dynamic
//! references, the dependency graph/scheduler, incremental recalculation,
//! iterative circular calculation, bounded traces, and the expanded pilot
//! function set:
//!
//! - runtime values/references/bounded arrays/lambda closures ([`value`]);
//! - Excel-like coercions with injected locale, numeric text parsing, and
//!   15-significant-digit General text formatting ([`coerce`]);
//! - a shared Excel number-format code parser/evaluator for sections,
//!   conditions, decimals/grouping/scaling, percentages, scientific notation,
//!   simple fractions, date/time/elapsed tokens, currency literals, and `@`
//!   ([`mod@format`]);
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
//!   recursive cell evaluation, memoization, cycle detection/iterative
//!   overrides, spill materialization, dynamic-reference resolution, and
//!   resource limits ([`eval`]);
//! - dynamic-array spill metadata/ownership ([`spill`]) and bounded evaluation
//!   traces ([`trace`]);
//! - deterministic calculation dependency graph, reverse range index, SCC
//!   detection, and topological scheduling ([`graph`]);
//! - incremental workbook session/builder API with edits, overlays,
//!   revision/epoch tracking, full vs incremental recalculation, and
//!   deterministic stabilization ([`engine`]);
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
//! - [`coerce`] — [`Locale`]/[`LocaleId`]/[`DateOrder`], coercion matrix,
//!   numeric text parsing, and General number formatting.
//! - [`mod@format`] — shared Excel number-format parser/evaluator used by text
//!   functions and formatting functions.
//! - [`operators`] — unary/binary Excel operators and array lifting.
//! - [`mod@env`] — [`CalcEnvironment`], [`MockEnvironment`] (including
//!   deterministic hidden/filtered row hooks), and [`Fuel`].
//! - [`registry`] — [`FunctionRegistry`], [`FunctionMetadata`], and the
//!   [`Function`] / [`FunctionContext`] ABI.
//! - [`helpers`] — public function-authoring helpers (argument coercion,
//!   array lifting, reference iteration, lambda invocation context).
//! - [`criteria`] — reusable [`Criteria`] matching and wildcard helpers.
//! - [`special`] — deterministic special-function kernels (gamma/log-gamma,
//!   incomplete gamma/beta, `erf`/`erfc`, normal CDF/quantile).
//! - [`builtins`] — built-in function family registration (logical,
//!   information, math, statistical, text, date, lookup/reference, dynamic
//!   arrays, lambdas).
//! - [`eval`] — [`Evaluator`] for bound IR/formulas/cells.
//! - [`spill`] — [`SpillInfo`], [`SpillStatus`], spill layout/ownership.
//! - [`trace`] — bounded precedent/dynamic/spill/cycle trace records and
//!   [`DynamicEdge`] values.
//! - [`graph`] — [`CalcGraph`], range indexes, [`CalcSchedule`], and SCCs.
//! - [`engine`] — [`WorkbookSession`] / [`IncrementalWorkbookEngine`],
//!   [`EngineOptions`], [`CellEdit`], [`RecalcResult`], and
//!   [`IterativeReport`].
//! - [`workbook_eval`] — [`WorkbookEvaluator`] and [`WorkbookEvaluation`].
//! - [`error`] — typed [`EvalError`], [`FunctionError`], and stable diagnostic
//!   codes.
//!
//! # Implemented vs. deferred in this slice
//!
//! Implemented: runtime values/coercions/operators, environment/fuel/limits,
//! function registry/ABI and authoring helpers, expanded built-in functions
//! across logical/information, math/trig/combinatorics, statistical
//! aggregates/conditionals/distributions/tests/regression, text/format,
//! date/time, lookup/reference, dynamic arrays (including modern reshaping
//! `TOCOL`/`TOROW`/`WRAPROWS`/`WRAPCOLS`/`TAKE`/`DROP`/`CHOOSEROWS`/
//! `CHOOSECOLS`/`EXPAND`/`VSTACK`/`HSTACK`/`TRANSPOSE`), and lambda helpers
//! (including `TEXT`, `DOLLAR`, `FIXED`, `NUMBERVALUE`, `TEXTSPLIT`,
//! `TEXTBEFORE`, `TEXTAFTER`, `VALUETOTEXT`, `ARRAYTOTEXT`, `CELL`, `INFO`,
//! `SUBTOTAL`, `AGGREGATE`, `DATEDIF`, `DAYS`, `YEARFRAC`, `NETWORKDAYS*`,
//! and `WORKDAY*`), `LET`/`LAMBDA` closures with higher-order helpers,
//! bound-IR/raw/AST evaluation, recursive workbook evaluation with
//! names/ranges/tables, dynamic-array spill materialization and `A1#` spill
//! ranges, dynamic reference dependency updates, deterministic graph/scheduler
//! and incremental session recalculation, iterative circular calculation,
//! bounded evaluation traces, and runtime overlays.
//!
//! Completion-wave functions included: reciprocal/hyperbolic trig, matrix
//! algebra (`MDETERM`/`MINVERSE`/`MMULT`/`MUNIT`), `SUMSQ`, `PERCENTOF`,
//! hidden/filtered-row `SUBTOTAL`/`AGGREGATE` (via injected environment hooks),
//! modern dynamic-array `GROUPBY`/`PIVOTBY`/`TRIMRANGE`, deterministic
//! `FORECAST.ETS*`, Thai `BAHTTEXT`, `PHONETIC`, `FORMATNUMBER`, and
//! capability-gated `DETECTLANGUAGE`/`TRANSLATE` (`ai`/`transform`)
//! functions. The injected [`Locale`] matrix covers `en-US`, `de-DE`, `fr-FR`,
//! `es-ES`, and `ja-JP` separators, currency, localized date names/order,
//! criteria, and case conversion (ADR-0019/ADR-0025). All 526 catalog entries
//! are accounted for (zero `not_started`); see `docs/functions/dashboard.md`
//! and ADR-0025.
//!
//! Deferred/document gaps and unverified Excel-parity assumptions:
//! `CELL`/`INFO` style/environment fields are approximated from injected
//! capabilities/defaults; OOXML row visibility/filter metadata is not imported
//! into `Workbook` so `SUBTOTAL`/`AGGREGATE` visibility must be injected;
//! preview/approximate `GROUPBY`/`PIVOTBY`/`TRIMRANGE`/`FORECAST.ETS*`/
//! `FORMATNUMBER`/`PHONETIC` corners are `conformance_pending`; R1C1 reference
//! text in `INDIRECT` (`a1=FALSE` returns `#REF!`; parser R1C1 support is out of
//! scope); full locale/culture/currency/date grammar and East-Asian codepages;
//! exact Unicode/collation parity (for example `UNIQUE` text equality and
//! sorting are case-insensitive/deterministic approximations); `XMATCH` binary
//! search modes are evaluated as deterministic linear scans; iterative
//! calculation uses deterministic Gauss-Seidel sweeps in node order (no real
//! Excel oracle); and overlapping spill precedence is decided by deterministic
//! calculation order. Excel error values remain values while engine diagnostics
//! are reported separately. Behavior is derived from public documentation and
//! synthetic fixtures with no real Excel oracle; ambiguous corners are tracked
//! as unverified Excel parity (see [`coerce`], [`mod@format`], [`operators`],
//! [`spill`], [`engine`], and [`builtins`] docs, and `docs/functions/PARITY-NOTES.md`).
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
//!
//! # Example: incremental workbook session with a spill
//!
//! ```
//! use teburu_calc::value::Value;
//! use teburu_calc::{
//!     EngineOptions, FunctionRegistry, Limits, MockEnvironment, workbook_session_builder,
//! };
//! use teburu_core::address::CellAddr;
//! use teburu_core::ids::{SheetId, WorkbookId};
//! use teburu_core::sheet::Sheet;
//! use teburu_core::value::CellValue;
//! use teburu_core::workbook::Workbook;
//!
//! let workbook_id = WorkbookId::derive(&[b"session-doc-example"]);
//! let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
//! let mut workbook = Workbook::new(workbook_id);
//! workbook
//!     .add_sheet(Sheet::from_name(sheet_id.clone(), "Sheet1", teburu_core::sheet::SheetKind::Worksheet).expect("sheet"))
//!     .expect("sheet added");
//! let addr = |a1: &str| CellAddr::parse_a1(a1).expect("address");
//! workbook
//!     .sheet_mut(&sheet_id)
//!     .expect("sheet")
//!     .data_mut()
//!     .set_value(addr("B1"), CellValue::Number(3.0));
//! workbook
//!     .sheet_mut(&sheet_id)
//!     .expect("sheet")
//!     .data_mut()
//!     .insert(
//!         addr("A1"),
//!         teburu_core::sheet::Cell::from_formula(teburu_core::sheet::Formula::normal("=SEQUENCE(B1)")),
//!     );
//! let registry = FunctionRegistry::with_builtins();
//! let limits = Limits::default();
//! let mut environment = MockEnvironment::default();
//! let mut session = workbook_session_builder(workbook)
//!     .with_registry(&registry)
//!     .with_environment(&mut environment)
//!     .with_limits(&limits)
//!     .with_options(EngineOptions::default())
//!     .build();
//! let first = session.recalculate().expect("recalc");
//! assert_eq!(first.value(&sheet_id, addr("A3")), Some(&Value::Number(3.0)));
//! session
//!     .set_cell_value(&sheet_id, addr("B1"), CellValue::Number(1.0))
//!     .expect("edit");
//! let second = session.recalculate().expect("recalc");
//! assert_eq!(second.value(&sheet_id, addr("A3")), None);
//! ```

#![forbid(unsafe_code)]

pub mod binder;
pub mod builtins;
pub mod coerce;
pub mod criteria;
pub mod deps;
pub mod engine;
pub mod env;
pub mod error;
pub mod eval;
pub mod format;
pub mod functions;
pub mod graph;
pub mod graph_overlay;
pub mod helpers;
pub mod ir;
pub mod operators;
pub mod regex;
pub mod registry;
pub mod special;
pub mod spill;
pub mod trace;
pub mod translate;
pub mod value;
pub mod workbook_eval;

pub use binder::{
    BindFailure, BindOptions, BindResult, BindStatus, BoundCellFormula, BoundWorkbook,
    bind_document, bind_formula, bind_formula_ast, bind_shared_formula_member, bind_workbook,
};
pub use builtins::register_all as register_builtin_functions;
pub use coerce::{
    DateOrder, Locale, LocaleId, MAX_SIGNIFICANT_DIGITS, coerce_to_bool, coerce_to_number,
    coerce_to_text, format_number_general, parse_number_text, parse_number_text_with_separators,
};
pub use criteria::Criteria;
pub use deps::{
    Dependency, DependencyKind, DependencyMode, DependencySet, extract_dependencies,
    extract_dependencies_with_mode, extract_result_dependencies,
};
pub use engine::{
    CellEdit, DEFAULT_MAX_DYNAMIC_EDGES, DEFAULT_MAX_DYNAMIC_PASSES, DEFAULT_MAX_SPILL_CELLS,
    DEFAULT_MAX_STABILIZATION_PASSES, DEFAULT_MAX_TRACE_ENTRIES, EngineError, EngineOptions,
    IncrementalWorkbookEngine, IterativeReport, RecalcResult, RecalcStats, WorkbookSession,
    WorkbookSessionBuilder, evaluate_workbook_with_options, workbook_session_builder,
};
pub use env::{CalcEnvironment, Fuel, MockEnvironment};
pub use error::{
    DIAG_ARRAY_LIMIT, DIAG_CAPABILITY_UNAVAILABLE, DIAG_CYCLE, DIAG_DYNAMIC_PASS_LIMIT,
    DIAG_FUEL_EXHAUSTED, DIAG_FUNCTION_ARITY, DIAG_ITERATIVE_MAX_ITERATIONS,
    DIAG_ITERATIVE_OSCILLATION, DIAG_RECURSION_LIMIT, DIAG_RESOURCE_LIMIT, DIAG_SPILL_LIMIT,
    DIAG_SPILL_NOT_SPILLED, DIAG_SPILL_OBSTRUCTED, DIAG_STABILIZATION_LIMIT, DIAG_UNSUPPORTED,
    EvalError, FunctionError, FunctionResult,
};
pub use eval::{
    CellKey, Evaluation, Evaluator, evaluate_formula, evaluate_formula_ast, evaluate_formula_at,
};
pub use format::{
    FormatError, format_number_code, format_text_code, format_value_code, is_date_format,
};
pub use functions::{
    BASELINE_FUNCTIONS, CAPABILITY_FUNCTIONS, FunctionOrigin, FunctionResolver, VOLATILE_FUNCTIONS,
    canonical_function_name, formula_mentions_function, is_capability_function,
    is_dynamic_function, is_known_builtin_function, is_volatile_function,
};
pub use graph::{
    CalcGraph, CalcNode, CalcNodeId, CalcSchedule, CycleScc, ScheduleGroup, build_calc_graph,
};
pub use graph_overlay::{
    computation_overlay_from_evaluation, computation_overlay_from_session, scalar_from_calc_value,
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
pub use spill::{SpillInfo, SpillStatus};
pub use teburu_core::limits::Limits;
pub use trace::{
    CellTrace, CycleTrace, DynamicEdge, DynamicReferenceTrace, EvaluationTrace, PrecedentTrace,
};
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
