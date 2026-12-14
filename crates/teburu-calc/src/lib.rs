//! Formula binding, resolved IR, dependency extraction, and reference
//! translation for Teburu's calculation pipeline.
//!
//! This crate implements the front-end binding slice of `teburu-calc`
//! (tasks M4-09 through M4-18 under ADR-0004/ADR-0016). It contains **no**
//! evaluation semantics or function implementations; those arrive in later
//! milestones on top of the resolved IR.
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
pub mod deps;
pub mod functions;
pub mod ir;
pub mod translate;

pub use binder::{
    BindFailure, BindOptions, BindResult, BindStatus, BoundCellFormula, BoundWorkbook,
    bind_document, bind_formula, bind_formula_ast, bind_shared_formula_member, bind_workbook,
};
pub use deps::{
    Dependency, DependencyKind, DependencyMode, DependencySet, extract_dependencies,
    extract_dependencies_with_mode, extract_result_dependencies,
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
pub use translate::{
    BoundTranslateResult, TranslateResult, TranslateStatus, TranslatedFormula, TranslationError,
    TranslationErrorKind, expand_shared_formula, translate_ast, translate_bound_expr,
    translate_bound_formula, translate_formula, translate_formula_with_limits,
};
