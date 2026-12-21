//! Deterministic dependency extraction from bound formula IR.
//!
//! Dependencies are extracted in source traversal order, then sorted and
//! deduplicated by their canonical typed identity. Absolute `$` flags are
//! ignored for geometry identity. The output never depends on hash-map
//! iteration order.
//!
//! - Local `LET`/`LAMBDA` references are excluded.
//! - Defined-name occurrences produce a [`Dependency::Name`] plus the static
//!   targets classified in the name's `refers_to` definition.
//! - Structured references produce resolved table-region dependencies or a
//!   diagnostic when unresolved.
//! - `INDIRECT`/`OFFSET` calls produce [`Dependency::Dynamic`] markers while
//!   still traversing their arguments for static dependencies.
//! - Volatile, capability-gated, and host/VBA/custom functions produce
//!   [`Dependency::Volatile`], [`Dependency::Capability`], and
//!   [`Dependency::Host`] markers.
//! - Unresolved reference/name/table/function targets produce diagnostics.

use teburu_core::address::{
    CellAddr, CellRef as CoreCellRef, ColumnRef as CoreColumnRef, RangeRef, RowRef as CoreRowRef,
};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::SheetId;
use teburu_core::workbook::DefinedNameScope;
use teburu_formula::Span;

use crate::functions::{
    FunctionOrigin, canonical_function_name, is_capability_function, is_dynamic_function,
    is_volatile_function,
};
use crate::ir::{
    BoundExpr, BoundExprKind, BoundFormula, BoundReference, BoundStructuredReference, CallTarget,
    DefinedNameDefinition, DefinedNameTarget, ExternalTarget, NameResolution, ReferenceResolution,
    SheetTarget, StructuredStatus,
};

/// Stable diagnostic code for an unresolved dependency target.
pub const DIAG_DEPENDENCY_UNRESOLVED: &str = "TB-CALC-DEPENDENCY-UNRESOLVED";

/// Kind tag of an extracted dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DependencyKind {
    /// Single-cell dependency.
    Cell,
    /// Rectangular cell range dependency.
    Range,
    /// Whole-column dependency.
    WholeColumns,
    /// Whole-row dependency.
    WholeRows,
    /// 3D sheet-span dependency.
    ThreeD,
    /// Resolved structured/table region dependency.
    Structured,
    /// Defined-name dependency.
    Name,
    /// External workbook dependency (never followed implicitly).
    External,
    /// Runtime-dynamic reference marker (`INDIRECT`/`OFFSET`).
    Dynamic,
    /// Volatile function marker.
    Volatile,
    /// Capability-gated function marker.
    Capability,
    /// Host/custom/VBA function marker.
    Host,
}

impl DependencyKind {
    /// Returns the stable lowercase identifier for this dependency kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cell => "cell",
            Self::Range => "range",
            Self::WholeColumns => "whole_columns",
            Self::WholeRows => "whole_rows",
            Self::ThreeD => "three_d",
            Self::Structured => "structured",
            Self::Name => "name",
            Self::External => "external",
            Self::Dynamic => "dynamic",
            Self::Volatile => "volatile",
            Self::Capability => "capability",
            Self::Host => "host",
        }
    }
}

impl std::fmt::Display for DependencyKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Extraction mode controlling dynamic/volatile/capability/host markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DependencyMode {
    /// Include static targets plus all dynamic/volatile/capability/host markers.
    #[default]
    All,
    /// Include only static reference/name/structured/external targets.
    StaticOnly,
}

/// One deterministic dependency target extracted from a bound formula.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Dependency {
    /// A single cell on a resolved sheet.
    Cell {
        /// Owning sheet id.
        sheet_id: SheetId,
        /// Canonical sheet name.
        sheet_name: String,
        /// Cell address.
        address: CellAddr,
    },
    /// A multi-cell rectangular range on a resolved sheet.
    Range {
        /// Owning sheet id.
        sheet_id: SheetId,
        /// Canonical sheet name.
        sheet_name: String,
        /// Normalized range bounds without `$` flags.
        bounds: RangeRef,
    },
    /// A whole-column range on a resolved sheet.
    WholeColumns {
        /// Owning sheet id.
        sheet_id: SheetId,
        /// Canonical sheet name.
        sheet_name: String,
        /// First one-based column.
        first_col: u32,
        /// Last one-based column.
        last_col: u32,
    },
    /// A whole-row range on a resolved sheet.
    WholeRows {
        /// Owning sheet id.
        sheet_id: SheetId,
        /// Canonical sheet name.
        sheet_name: String,
        /// First one-based row.
        first_row: u32,
        /// Last one-based row.
        last_row: u32,
    },
    /// A resolved 3D sheet-span range.
    ThreeD {
        /// First sheet id in tab-order span.
        start_sheet_id: SheetId,
        /// Canonical first sheet name.
        start_sheet_name: String,
        /// Last sheet id in tab-order span.
        end_sheet_id: SheetId,
        /// Canonical last sheet name.
        end_sheet_name: String,
        /// All sheet ids in the inclusive tab-order span.
        sheet_ids: Vec<SheetId>,
        /// Normalized range bounds without `$` flags.
        bounds: RangeRef,
    },
    /// A resolved structured/table region.
    Structured {
        /// Model table id.
        table_id: u32,
        /// Canonical table name.
        table_name: String,
        /// Owning sheet id.
        sheet_id: SheetId,
        /// Canonical owning sheet name.
        sheet_name: String,
        /// Normalized region bounds without `$` flags.
        bounds: RangeRef,
    },
    /// A resolved defined name and its workbook/sheet scope.
    Name {
        /// Canonical defined name text.
        name: String,
        /// Workbook or sheet scope.
        scope: DefinedNameScope,
        /// Canonical scoped sheet name for sheet-scoped names.
        scope_sheet_name: Option<String>,
    },
    /// An external workbook target (never followed during binding).
    External {
        /// Typed external workbook target.
        target: ExternalTarget,
        /// Sheet qualifier text.
        sheets: String,
        /// Normalized bounds when the external reference has geometry.
        bounds: Option<RangeRef>,
        /// External defined-name text when the reference is a name.
        name: Option<String>,
    },
    /// Runtime-dynamic reference marker (`INDIRECT`/`OFFSET`).
    Dynamic {
        /// Canonical function name.
        function: String,
        /// Call text when available from the bound source span.
        call: String,
    },
    /// Volatile function marker.
    Volatile {
        /// Canonical function name.
        function: String,
    },
    /// Capability-gated function marker.
    Capability {
        /// Canonical function name.
        function: String,
    },
    /// Host/custom/VBA UDF function marker.
    Host {
        /// Canonical function name.
        function: String,
        /// Registered function origin.
        origin: FunctionOrigin,
    },
}

impl Dependency {
    /// Returns the dependency kind tag.
    #[must_use]
    pub const fn kind(&self) -> DependencyKind {
        match self {
            Self::Cell { .. } => DependencyKind::Cell,
            Self::Range { .. } => DependencyKind::Range,
            Self::WholeColumns { .. } => DependencyKind::WholeColumns,
            Self::WholeRows { .. } => DependencyKind::WholeRows,
            Self::ThreeD { .. } => DependencyKind::ThreeD,
            Self::Structured { .. } => DependencyKind::Structured,
            Self::Name { .. } => DependencyKind::Name,
            Self::External { .. } => DependencyKind::External,
            Self::Dynamic { .. } => DependencyKind::Dynamic,
            Self::Volatile { .. } => DependencyKind::Volatile,
            Self::Capability { .. } => DependencyKind::Capability,
            Self::Host { .. } => DependencyKind::Host,
        }
    }

    /// Returns whether this is a static reference/name/structured/external
    /// dependency (as opposed to a dynamic/volatile/capability/host marker).
    #[must_use]
    pub const fn is_static(&self) -> bool {
        matches!(
            self,
            Self::Cell { .. }
                | Self::Range { .. }
                | Self::WholeColumns { .. }
                | Self::WholeRows { .. }
                | Self::ThreeD { .. }
                | Self::Structured { .. }
                | Self::Name { .. }
                | Self::External { .. }
        )
    }
}

/// Result of dependency extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencySet {
    /// Sorted, deduplicated dependencies.
    pub dependencies: Vec<Dependency>,
    /// Sorted, deduplicated diagnostics for unresolved targets.
    pub diagnostics: Vec<Diagnostic>,
}

impl DependencySet {
    /// Returns whether no dependencies were extracted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dependencies.is_empty()
    }

    /// Returns the number of extracted dependencies.
    #[must_use]
    pub fn len(&self) -> usize {
        self.dependencies.len()
    }

    /// Returns whether any dependency is a dynamic/volatile/capability/host
    /// marker.
    #[must_use]
    pub fn has_dynamic_markers(&self) -> bool {
        self.dependencies
            .iter()
            .any(|dependency| !dependency.is_static())
    }

    /// Returns the sorted unique dynamic/volatile/capability/host function names
    /// referenced by this formula.
    #[must_use]
    pub fn function_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .dependencies
            .iter()
            .filter_map(|dependency| match dependency {
                Dependency::Dynamic { function, .. }
                | Dependency::Volatile { function }
                | Dependency::Capability { function }
                | Dependency::Host { function, .. } => Some(function.clone()),
                _ => None,
            })
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

fn normalize_range(range: RangeRef) -> RangeRef {
    match range {
        RangeRef::Cells { start, end } => RangeRef::Cells {
            start: CoreCellRef::new(start.addr()),
            end: CoreCellRef::new(end.addr()),
        },
        RangeRef::WholeColumns { start, end } => RangeRef::WholeColumns {
            start: CoreColumnRef::with_absolute(start.col(), false).unwrap_or(start),
            end: CoreColumnRef::with_absolute(end.col(), false).unwrap_or(end),
        },
        RangeRef::WholeRows { start, end } => RangeRef::WholeRows {
            start: CoreRowRef::with_absolute(start.row(), false).unwrap_or(start),
            end: CoreRowRef::with_absolute(end.row(), false).unwrap_or(end),
        },
    }
}

struct Extractor<'a> {
    has_computed_name: bool,
    bound: &'a BoundFormula,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Extractor<'a> {
    fn new(bound: &'a BoundFormula) -> Self {
        Self {
            bound,
            has_computed_name: false,
            diagnostics: Vec::new(),
        }
    }

    fn push_diag(
        &mut self,
        code: &str,
        severity: Severity,
        message: impl Into<String>,
        span: Span,
    ) {
        let start = u32::try_from(span.start).unwrap_or(u32::MAX);
        let end = u32::try_from(span.end).unwrap_or(u32::MAX);
        let primary = DiagnosticLocation::formula_span(
            Some(self.bound.sheet_name.clone()),
            self.bound.anchor,
            start,
            end,
        );
        self.diagnostics.push(Diagnostic::new(
            code,
            severity,
            DiagnosticCategory::Calculation,
            message,
            primary,
        ));
    }

    fn collect_expr(&mut self, expr: &BoundExpr, out: &mut Vec<Dependency>) {
        match &expr.kind {
            BoundExprKind::Number(_)
            | BoundExprKind::Text(_)
            | BoundExprKind::Boolean(_)
            | BoundExprKind::Error(_)
            | BoundExprKind::Missing
            | BoundExprKind::LocalRef(_) => {}
            BoundExprKind::Reference(reference) => {
                self.collect_reference(reference, expr.span, out);
            }
            BoundExprKind::Name(name) => match &name.resolution {
                NameResolution::Defined {
                    name: defined_name,
                    scope,
                    scope_sheet_name,
                    definition,
                    refers_to,
                    ..
                } => {
                    // Reference names resolve only to the indexed targets below.
                    // A value expression can hide other dependencies.
                    self.has_computed_name |=
                        !matches!(definition, DefinedNameDefinition::Reference { .. });
                    out.push(Dependency::Name {
                        name: defined_name.clone(),
                        scope: scope.clone(),
                        scope_sheet_name: scope_sheet_name.clone(),
                    });
                    match definition {
                        DefinedNameDefinition::Reference {
                            targets,
                            dynamic_functions,
                        }
                        | DefinedNameDefinition::Value {
                            targets,
                            dynamic_functions,
                        } => {
                            for target in targets {
                                match target {
                                    DefinedNameTarget::Reference(reference) => {
                                        self.collect_reference(reference, expr.span, out);
                                    }
                                    DefinedNameTarget::Structured(structured) => {
                                        self.collect_structured(structured, expr.span, out);
                                    }
                                    DefinedNameTarget::External {
                                        target,
                                        sheets,
                                        name,
                                    } => out.push(Dependency::External {
                                        target: target.clone(),
                                        sheets: sheets.clone(),
                                        bounds: None,
                                        name: Some(name.clone()),
                                    }),
                                }
                            }
                            for function in dynamic_functions {
                                if function == ":" || is_dynamic_function(function) {
                                    out.push(Dependency::Dynamic {
                                        function: function.clone(),
                                        call: refers_to.clone(),
                                    });
                                }
                                if is_volatile_function(function) {
                                    out.push(Dependency::Volatile {
                                        function: function.clone(),
                                    });
                                }
                            }
                        }
                        DefinedNameDefinition::Opaque { code, message } => {
                            self.push_diag(
                                DIAG_DEPENDENCY_UNRESOLVED,
                                Severity::Error,
                                format!(
                                    "defined name '{defined_name}' has an opaque definition ({code}: {message})"
                                ),
                                expr.span,
                            );
                        }
                    }
                }
                NameResolution::External {
                    target,
                    sheets,
                    name: external_name,
                } => out.push(Dependency::External {
                    target: target.clone(),
                    sheets: sheets.clone(),
                    bounds: None,
                    name: Some(external_name.clone()),
                }),
                NameResolution::Unresolved {
                    name: unresolved_name,
                    reason,
                    ..
                } => self.push_diag(
                    DIAG_DEPENDENCY_UNRESOLVED,
                    Severity::Error,
                    format!("name dependency '{unresolved_name}' could not be resolved: {reason}"),
                    expr.span,
                ),
            },
            BoundExprKind::StructuredReference(structured) => {
                self.collect_structured(structured, expr.span, out);
            }
            BoundExprKind::Unary { operand, .. } | BoundExprKind::ImplicitIntersection(operand) => {
                self.collect_expr(operand, out);
            }
            BoundExprKind::Spill { operand, .. } => self.collect_expr(operand, out),
            // Long operator chains nest on the left: follow that side in a loop.
            BoundExprKind::Binary { .. } | BoundExprKind::Percent(_) => {
                let mut rights = Vec::new();
                let mut current = expr;
                loop {
                    match &current.kind {
                        BoundExprKind::Binary { op, left, right } => {
                            // Simple ranges bind directly. Computed endpoints do not
                            // describe the interior cells that an edit can change.
                            if *op == teburu_formula::BinaryOp::Range {
                                out.push(Dependency::Dynamic {
                                    function: ":".into(),
                                    call: ":".into(),
                                });
                            }
                            rights.push(right);
                            current = left;
                        }
                        BoundExprKind::Percent(operand) => current = operand,
                        _ => break,
                    }
                }
                self.collect_expr(current, out);
                for right in rights.into_iter().rev() {
                    self.collect_expr(right, out);
                }
            }
            BoundExprKind::Call {
                callee,
                target,
                args,
            } => {
                if let CallTarget::Function(symbol) = target {
                    let canonical = canonical_function_name(&symbol.canonical_name);
                    if is_dynamic_function(&canonical) {
                        let call = expr
                            .span
                            .slice(&self.bound.raw)
                            .map(|text| text.trim().to_owned())
                            .filter(|text| !text.is_empty())
                            .unwrap_or_else(|| symbol.raw_name.clone());
                        out.push(Dependency::Dynamic {
                            function: canonical.clone(),
                            call,
                        });
                    }
                    if is_volatile_function(&canonical) {
                        out.push(Dependency::Volatile {
                            function: canonical.clone(),
                        });
                    }
                    if is_capability_function(&canonical) {
                        out.push(Dependency::Capability {
                            function: canonical.clone(),
                        });
                    }
                    match symbol.origin {
                        FunctionOrigin::Host | FunctionOrigin::Vba | FunctionOrigin::Custom => {
                            out.push(Dependency::Host {
                                function: canonical.clone(),
                                origin: symbol.origin,
                            });
                        }
                        FunctionOrigin::Unresolved => {
                            self.push_diag(
                                DIAG_DEPENDENCY_UNRESOLVED,
                                Severity::Error,
                                format!(
                                    "function dependency '{}' could not be resolved",
                                    symbol.raw_name
                                ),
                                expr.span,
                            );
                        }
                        FunctionOrigin::Builtin => {}
                    }
                }
                if let Some(callee) = callee {
                    self.collect_expr(callee, out);
                }
                for arg in args {
                    self.collect_expr(arg, out);
                }
            }
            BoundExprKind::Array(array) => {
                for row in &array.rows {
                    for item in row {
                        self.collect_expr(item, out);
                    }
                }
            }
            BoundExprKind::Let { bindings, body } => {
                for binding in bindings {
                    self.collect_expr(&binding.value, out);
                }
                self.collect_expr(body, out);
            }
            BoundExprKind::Lambda { body, .. } => self.collect_expr(body, out),
        }
    }

    fn collect_reference(
        &mut self,
        reference: &BoundReference,
        span: Span,
        out: &mut Vec<Dependency>,
    ) {
        match &reference.resolution {
            ReferenceResolution::Local(target) => match target {
                SheetTarget::Single {
                    sheet_id,
                    sheet_name,
                } => match reference.bounds {
                    RangeRef::Cells { start, end } => {
                        let normalized = normalize_range(reference.bounds);
                        if start.addr() == end.addr() {
                            out.push(Dependency::Cell {
                                sheet_id: sheet_id.clone(),
                                sheet_name: sheet_name.clone(),
                                address: start.addr(),
                            });
                        } else {
                            out.push(Dependency::Range {
                                sheet_id: sheet_id.clone(),
                                sheet_name: sheet_name.clone(),
                                bounds: normalized,
                            });
                        }
                    }
                    RangeRef::WholeColumns { start, end } => out.push(Dependency::WholeColumns {
                        sheet_id: sheet_id.clone(),
                        sheet_name: sheet_name.clone(),
                        first_col: start.col(),
                        last_col: end.col(),
                    }),
                    RangeRef::WholeRows { start, end } => out.push(Dependency::WholeRows {
                        sheet_id: sheet_id.clone(),
                        sheet_name: sheet_name.clone(),
                        first_row: start.row(),
                        last_row: end.row(),
                    }),
                },
                SheetTarget::ThreeD {
                    start_sheet_id,
                    start_sheet_name,
                    end_sheet_id,
                    end_sheet_name,
                    sheet_ids,
                    ..
                } => out.push(Dependency::ThreeD {
                    start_sheet_id: start_sheet_id.clone(),
                    start_sheet_name: start_sheet_name.clone(),
                    end_sheet_id: end_sheet_id.clone(),
                    end_sheet_name: end_sheet_name.clone(),
                    sheet_ids: sheet_ids.clone(),
                    bounds: normalize_range(reference.bounds),
                }),
            },
            ReferenceResolution::External { target, sheets } => {
                out.push(Dependency::External {
                    target: target.clone(),
                    sheets: sheets.clone(),
                    bounds: Some(normalize_range(reference.bounds)),
                    name: None,
                });
            }
            ReferenceResolution::Unresolved(unresolved) => self.push_diag(
                DIAG_DEPENDENCY_UNRESOLVED,
                Severity::Error,
                format!(
                    "reference dependency could not be resolved: {}",
                    unresolved.reason
                ),
                span,
            ),
        }
    }

    fn collect_structured(
        &mut self,
        structured: &BoundStructuredReference,
        span: Span,
        out: &mut Vec<Dependency>,
    ) {
        match &structured.status {
            StructuredStatus::Resolved => match (
                structured.table_id,
                structured.table_name.as_ref(),
                structured.sheet_id.as_ref(),
                structured.sheet_name.as_ref(),
                structured.bounds,
            ) {
                (
                    Some(table_id),
                    Some(table_name),
                    Some(sheet_id),
                    Some(sheet_name),
                    Some(bounds),
                ) => out.push(Dependency::Structured {
                    table_id,
                    table_name: table_name.clone(),
                    sheet_id: sheet_id.clone(),
                    sheet_name: sheet_name.clone(),
                    bounds: normalize_range(bounds),
                }),
                _ => self.push_diag(
                    DIAG_DEPENDENCY_UNRESOLVED,
                    Severity::Error,
                    "resolved structured reference is missing table metadata",
                    span,
                ),
            },
            StructuredStatus::Unresolved { reason } => self.push_diag(
                DIAG_DEPENDENCY_UNRESOLVED,
                Severity::Error,
                format!("structured dependency could not be resolved: {reason}"),
                span,
            ),
        }
    }
}

/// Extracts all dependencies (static targets plus dynamic/volatile/capability/
/// host markers) from a bound formula.
#[must_use]
pub fn extract_dependencies(bound: &BoundFormula) -> DependencySet {
    extract_dependencies_with_mode(bound, DependencyMode::All)
}

/// Extracts dependencies from a bound formula in the requested mode.
#[must_use]
pub fn extract_dependencies_with_mode(bound: &BoundFormula, mode: DependencyMode) -> DependencySet {
    extract_for_graph(bound, mode).0
}

pub(crate) fn extract_for_graph(
    bound: &BoundFormula,
    mode: DependencyMode,
) -> (DependencySet, bool) {
    let mut extractor = Extractor::new(bound);
    let mut dependencies = Vec::new();
    extractor.collect_expr(&bound.root, &mut dependencies);
    if mode == DependencyMode::StaticOnly {
        dependencies.retain(Dependency::is_static);
    }
    dependencies.sort();
    dependencies.dedup();
    let mut diagnostics = extractor.diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    (
        DependencySet {
            dependencies,
            diagnostics,
        },
        extractor.has_computed_name,
    )
}

/// Extracts dependencies from a [`crate::BindResult`] when it is bound.
#[must_use]
pub fn extract_result_dependencies(
    result: &crate::BindResult,
    mode: DependencyMode,
) -> DependencySet {
    if let Some(bound) = result.bound.as_ref() {
        extract_dependencies_with_mode(bound, mode)
    } else {
        let mut diagnostics = result.diagnostics.clone();
        diagnostics.sort();
        diagnostics.dedup();
        DependencySet {
            dependencies: Vec::new(),
            diagnostics,
        }
    }
}
