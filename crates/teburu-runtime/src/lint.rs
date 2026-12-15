//! Configurable reference-consistency lints ("wrong cell refs").
//!
//! These lints run during static validation. Each rule is independently
//! enable/disable-able, has a configurable severity, and emits a stable code
//! with a confidence note:
//!
//! | Rule | Code | Default | Confidence | What it flags |
//! |---|---|---|---|---|
//! | [`LintRule::EmptyCellReference`] | `TB-LINT-001` | warning | medium | A formula directly references a single empty cell that is not an input binding target or table cell. |
//! | [`LintRule::OutsideUsedRange`] | `TB-LINT-002` | warning | low | A cell/range reference lies entirely outside the sheet's used range and is not an input/table target. |
//! | [`LintRule::InconsistentFormulaPattern`] | `TB-LINT-003` | warning | high | In a contiguous run of at least three adjacent formula cells, a cell's relative-reference fingerprint differs from a clear majority (at least two matching neighbors). |
//! | [`LintRule::SelfReference`] | `TB-LINT-004` | warning | high/medium | A formula references its own cell (`high`) or a range containing its own cell (`medium`). |
//! | [`LintRule::HardCodedConstant`] | `TB-LINT-005` | warning | low | At least two numeric constants sit in the adjacent column/row of a run of at least two formula cells and none of those formulas reference those constants (and they are not input-binding targets). |
//!
//! False-positive controls are deliberate: range references are not expanded
//! into "empty cell" findings, empty/outside-used-range checks skip cells that
//! are runtime input binding targets or inside table ranges, two-cell runs are
//! never used to infer a pattern mismatch, and hard-coded-constant findings
//! require at least two aligned numeric constants that the adjacent formulas do
//! not reference. Static cycle validation (from the graph) remains the
//! authoritative error for circular references; the self-reference lint is an
//! additional warning with the same evidence.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use teburu_calc::{
    BoundExpr, BoundExprKind, BoundFormula, BoundWorkbook, CallTarget, Dependency, DependencySet,
    NameResolution, ReferenceResolution, SheetTarget, extract_dependencies,
};
use teburu_core::address::{CellAddr, CellRef, RangeRef};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::SheetId;
use teburu_core::sheet::{CellContent, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::Workbook;

use crate::binding::{BindingManifest, ResolvedTarget};
use crate::errors::codes;

/// Confidence associated with a lint rule's findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LintConfidence {
    /// Heuristic; likely intentional in some models.
    Low,
    /// Usually a mistake but has legitimate uses.
    Medium,
    /// Strong evidence of an unintended reference/pattern.
    High,
}

impl LintConfidence {
    /// Returns the stable lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

impl fmt::Display for LintConfidence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Reference-consistency lint rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LintRule {
    /// Formula references an empty cell.
    EmptyCellReference,
    /// Reference lies outside the sheet's used range.
    OutsideUsedRange,
    /// Adjacent formula pattern is inconsistent.
    InconsistentFormulaPattern,
    /// Formula references itself.
    SelfReference,
    /// Suspicious hard-coded constants beside a formula range.
    HardCodedConstant,
}

impl LintRule {
    /// All rules in stable order.
    pub const ALL: [Self; 5] = [
        Self::EmptyCellReference,
        Self::OutsideUsedRange,
        Self::InconsistentFormulaPattern,
        Self::SelfReference,
        Self::HardCodedConstant,
    ];

    /// Returns the stable diagnostic code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::EmptyCellReference => codes::LINT_EMPTY_CELL_REFERENCE,
            Self::OutsideUsedRange => codes::LINT_OUTSIDE_USED_RANGE,
            Self::InconsistentFormulaPattern => codes::LINT_INCONSISTENT_PATTERN,
            Self::SelfReference => codes::LINT_SELF_REFERENCE,
            Self::HardCodedConstant => codes::LINT_HARD_CODED_CONSTANT,
        }
    }

    /// Returns the stable lowercase rule name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::EmptyCellReference => "empty_cell_reference",
            Self::OutsideUsedRange => "outside_used_range",
            Self::InconsistentFormulaPattern => "inconsistent_formula_pattern",
            Self::SelfReference => "self_reference",
            Self::HardCodedConstant => "hard_coded_constant",
        }
    }

    /// Returns the rule's default/baseline confidence.
    #[must_use]
    pub const fn confidence(self) -> LintConfidence {
        match self {
            Self::EmptyCellReference => LintConfidence::Medium,
            Self::OutsideUsedRange => LintConfidence::Low,
            Self::InconsistentFormulaPattern => LintConfidence::High,
            Self::SelfReference => LintConfidence::High,
            Self::HardCodedConstant => LintConfidence::Low,
        }
    }
}

/// Enablement and severity setting for one lint rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LintRuleSetting {
    /// Whether the rule is enabled.
    pub enabled: bool,
    /// Severity of emitted diagnostics.
    pub severity: Severity,
}

impl LintRuleSetting {
    /// Creates a disabled setting.
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            severity: Severity::Warning,
        }
    }

    /// Creates a disabled setting with the given severity preset.
    #[must_use]
    pub const fn with_severity(severity: Severity) -> Self {
        Self {
            enabled: true,
            severity,
        }
    }
}

impl Default for LintRuleSetting {
    fn default() -> Self {
        Self::with_severity(Severity::Warning)
    }
}

/// Configuration for reference-consistency lints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintConfig {
    /// Setting for [`LintRule::EmptyCellReference`].
    pub empty_cell_reference: LintRuleSetting,
    /// Setting for [`LintRule::OutsideUsedRange`].
    pub outside_used_range: LintRuleSetting,
    /// Setting for [`LintRule::InconsistentFormulaPattern`].
    pub inconsistent_formula_pattern: LintRuleSetting,
    /// Setting for [`LintRule::SelfReference`].
    pub self_reference: LintRuleSetting,
    /// Setting for [`LintRule::HardCodedConstant`].
    pub hard_coded_constant: LintRuleSetting,
}

impl Default for LintConfig {
    fn default() -> Self {
        Self::recommended()
    }
}

impl LintConfig {
    /// Recommended defaults: all rules enabled at `Warning` severity.
    #[must_use]
    pub fn recommended() -> Self {
        Self {
            empty_cell_reference: LintRuleSetting::default(),
            outside_used_range: LintRuleSetting::default(),
            inconsistent_formula_pattern: LintRuleSetting::default(),
            self_reference: LintRuleSetting::default(),
            hard_coded_constant: LintRuleSetting::default(),
        }
    }

    /// Disables every rule.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            empty_cell_reference: LintRuleSetting::disabled(),
            outside_used_range: LintRuleSetting::disabled(),
            inconsistent_formula_pattern: LintRuleSetting::disabled(),
            self_reference: LintRuleSetting::disabled(),
            hard_coded_constant: LintRuleSetting::disabled(),
        }
    }

    /// Returns the setting for `rule`.
    #[must_use]
    pub const fn setting(&self, rule: LintRule) -> LintRuleSetting {
        match rule {
            LintRule::EmptyCellReference => self.empty_cell_reference,
            LintRule::OutsideUsedRange => self.outside_used_range,
            LintRule::InconsistentFormulaPattern => self.inconsistent_formula_pattern,
            LintRule::SelfReference => self.self_reference,
            LintRule::HardCodedConstant => self.hard_coded_constant,
        }
    }

    /// Returns the mutable setting for `rule`.
    pub fn setting_mut(&mut self, rule: LintRule) -> &mut LintRuleSetting {
        match rule {
            LintRule::EmptyCellReference => &mut self.empty_cell_reference,
            LintRule::OutsideUsedRange => &mut self.outside_used_range,
            LintRule::InconsistentFormulaPattern => &mut self.inconsistent_formula_pattern,
            LintRule::SelfReference => &mut self.self_reference,
            LintRule::HardCodedConstant => &mut self.hard_coded_constant,
        }
    }

    /// Returns whether `rule` is enabled.
    #[must_use]
    pub const fn is_enabled(&self, rule: LintRule) -> bool {
        self.setting(rule).enabled
    }

    /// Enables or disables `rule` (builder style).
    #[must_use]
    pub fn with_rule_enabled(mut self, rule: LintRule, enabled: bool) -> Self {
        self.setting_mut(rule).enabled = enabled;
        self
    }

    /// Disables `rule` (builder style).
    #[must_use]
    pub fn without_rule(mut self, rule: LintRule) -> Self {
        self.setting_mut(rule).enabled = false;
        self
    }

    /// Enables `rule` (builder style).
    #[must_use]
    pub fn with_rule(mut self, rule: LintRule) -> Self {
        self.setting_mut(rule).enabled = true;
        self
    }

    /// Sets the severity of `rule` (builder style) and enables it.
    #[must_use]
    pub fn with_severity(mut self, rule: LintRule, severity: Severity) -> Self {
        let setting = self.setting_mut(rule);
        setting.enabled = true;
        setting.severity = severity;
        self
    }
}

struct FormulaInfo<'a> {
    sheet_id: SheetId,
    sheet_name: String,
    addr: CellAddr,
    bound: Option<&'a BoundFormula>,
    deps: Vec<Dependency>,
}

fn input_ranges(resolved_inputs: &BTreeMap<String, ResolvedTarget>) -> Vec<&ResolvedTarget> {
    resolved_inputs.values().collect()
}

fn cell_in_ranges(ranges: &[&ResolvedTarget], sheet_id: &SheetId, addr: CellAddr) -> bool {
    ranges
        .iter()
        .any(|range| &range.sheet_id == sheet_id && range.contains(addr))
}

fn table_ranges(workbook: &Workbook) -> Vec<(SheetId, RangeRef)> {
    workbook
        .tables()
        .iter()
        .map(|table| (table.sheet().clone(), table.reference()))
        .collect()
}

fn cell_in_table(tables: &[(SheetId, RangeRef)], sheet_id: &SheetId, addr: CellAddr) -> bool {
    tables
        .iter()
        .any(|(table_sheet, range)| table_sheet == sheet_id && range.contains(addr))
}

fn range_overlaps(a: RangeRef, b: RangeRef) -> bool {
    if a.is_whole_columns() || a.is_whole_rows() || b.is_whole_columns() || b.is_whole_rows() {
        return true;
    }
    let a_top = a.top_left();
    let a_bottom = a.bottom_right();
    let b_top = b.top_left();
    let b_bottom = b.bottom_right();
    a_top.row() <= b_bottom.row()
        && b_top.row() <= a_bottom.row()
        && a_top.col() <= b_bottom.col()
        && b_top.col() <= a_bottom.col()
}

fn range_overlaps_any_input(
    inputs: &[&ResolvedTarget],
    sheet_id: &SheetId,
    range: RangeRef,
) -> bool {
    inputs
        .iter()
        .any(|input| &input.sheet_id == sheet_id && range_overlaps(input.range, range))
}

fn range_overlaps_any_table(
    tables: &[(SheetId, RangeRef)],
    sheet_id: &SheetId,
    range: RangeRef,
) -> bool {
    tables
        .iter()
        .any(|(sheet, table_range)| sheet == sheet_id && range_overlaps(*table_range, range))
}

fn cell_is_empty(workbook: &Workbook, sheet_id: &SheetId, addr: CellAddr) -> bool {
    let Some(sheet) = workbook.sheet(sheet_id) else {
        return true;
    };
    match sheet.cell(addr) {
        None => true,
        Some(cell) => match cell.content() {
            CellContent::Formula(_) => false,
            CellContent::Value(value) => value.is_empty(),
        },
    }
}

fn diagnostic_with_confidence(
    rule: LintRule,
    severity: Severity,
    message: impl Into<String>,
    primary: DiagnosticLocation,
    related: Vec<DiagnosticLocation>,
) -> Diagnostic {
    Diagnostic::new(
        rule.code(),
        severity,
        DiagnosticCategory::Validation,
        message,
        primary,
    )
    .with_related_locations(related)
    .with_note(format!("rule: {}", rule.name()))
    .with_note(format!("confidence: {}", rule.confidence()))
}

/// Computes a relative-reference fingerprint of a bound formula.
///
/// Two formulas with the same fingerprint have identical structure and
/// relative reference offsets from their anchor cell (absolute flags included),
/// ignoring absolute workbook positions and literal values that appear in
/// equivalent positions. Opaque formulas have no fingerprint.
#[must_use]
pub fn formula_fingerprint(bound: &BoundFormula) -> String {
    fingerprint_expr(&bound.root, bound.anchor)
}

fn fingerprint_range(range: RangeRef, anchor: Option<CellAddr>) -> String {
    let offset = |addr: CellAddr| -> (i64, i64) {
        match anchor {
            Some(anchor) => (
                i64::from(addr.row()) - i64::from(anchor.row()),
                i64::from(addr.col()) - i64::from(anchor.col()),
            ),
            None => (i64::from(addr.row()), i64::from(addr.col())),
        }
    };
    match range {
        RangeRef::Cells { start, end } => {
            let (s_row, s_col) = offset(start.addr());
            let (e_row, e_col) = offset(end.addr());
            format!(
                "cells({s_row},{s_col},{},{},{e_row},{e_col},{},{})",
                start.col_absolute(),
                start.row_absolute(),
                end.col_absolute(),
                end.row_absolute(),
            )
        }
        RangeRef::WholeColumns { start, end } => {
            let col_offset = |col: u32| match anchor {
                Some(anchor) => i64::from(col) - i64::from(anchor.col()),
                None => i64::from(col),
            };
            format!(
                "cols({},{},{},{})",
                col_offset(start.col()),
                start.absolute(),
                col_offset(end.col()),
                end.absolute()
            )
        }
        RangeRef::WholeRows { start, end } => {
            let row_offset = |row: u32| match anchor {
                Some(anchor) => i64::from(row) - i64::from(anchor.row()),
                None => i64::from(row),
            };
            format!(
                "rows({},{},{},{})",
                row_offset(start.row()),
                start.absolute(),
                row_offset(end.row()),
                end.absolute()
            )
        }
    }
}

fn fingerprint_reference(
    reference: &teburu_calc::BoundReference,
    anchor: Option<CellAddr>,
) -> String {
    let bounds = fingerprint_range(reference.bounds, anchor);
    match &reference.resolution {
        ReferenceResolution::Local(SheetTarget::Single { sheet_id, .. }) => {
            format!("ref[{}:{bounds}]", sheet_id.as_str())
        }
        ReferenceResolution::Local(SheetTarget::ThreeD {
            start_sheet_id,
            end_sheet_id,
            ..
        }) => format!(
            "ref3d[{}:{}:{bounds}]",
            start_sheet_id.as_str(),
            end_sheet_id.as_str()
        ),
        ReferenceResolution::External { target, sheets } => {
            format!("ext[{}:{}:{bounds}]", target.target, sheets)
        }
        ReferenceResolution::Unresolved(unresolved) => {
            format!("unresolved[{}:{bounds}]", unresolved.reason.to_lowercase())
        }
    }
}

fn fingerprint_expr(expr: &BoundExpr, anchor: Option<CellAddr>) -> String {
    match &expr.kind {
        BoundExprKind::Number(value) => format!("n({:016x})", value.to_bits()),
        BoundExprKind::Text(text) => format!("t({text:?})"),
        BoundExprKind::Boolean(value) => format!("b({value})"),
        BoundExprKind::Error(literal) => format!("e({literal:?})"),
        BoundExprKind::Reference(reference) => fingerprint_reference(reference, anchor),
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                name: canonical,
                scope,
                ..
            } => format!("name({canonical}:{scope:?})").to_lowercase(),
            NameResolution::External { name, .. } => format!("xname({name})").to_lowercase(),
            NameResolution::Unresolved { .. } => format!("uname({})", name.raw).to_lowercase(),
        },
        BoundExprKind::StructuredReference(reference) => {
            format!("struct({})", reference.reference)
        }
        BoundExprKind::LocalRef(local) => format!("local({})", local.name.to_lowercase()),
        BoundExprKind::Unary { op, operand } => {
            format!("unary({op:?},{})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::Binary { op, left, right } => format!(
            "bin({op:?},{},{})",
            fingerprint_expr(left, anchor),
            fingerprint_expr(right, anchor)
        ),
        BoundExprKind::Percent(operand) => {
            format!("pct({})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            let target_text = match target {
                CallTarget::Function(symbol) => symbol.canonical_name.clone(),
                CallTarget::Local(local) => local.name.to_lowercase(),
                CallTarget::Expression => "expr".to_owned(),
            };
            let callee_text = callee
                .as_ref()
                .map(|expr| fingerprint_expr(expr, anchor))
                .unwrap_or_default();
            let args_text = args
                .iter()
                .map(|arg| fingerprint_expr(arg, anchor))
                .collect::<Vec<_>>()
                .join(",");
            format!("call({target_text},{callee_text},{args_text})")
        }
        BoundExprKind::Array(array) => {
            let rows = array
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|element| fingerprint_expr(element, anchor))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .collect::<Vec<_>>()
                .join(";");
            format!("array({rows})")
        }
        BoundExprKind::Missing => "missing".to_owned(),
        BoundExprKind::Spill { operand, valid, .. } => {
            format!("spill({valid},{})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::ImplicitIntersection(operand) => {
            format!("at({})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::Let { bindings, body } => {
            let bindings_text = bindings
                .iter()
                .map(|binding| {
                    format!(
                        "{}={}",
                        binding.normalized_name,
                        fingerprint_expr(&binding.value, anchor)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("let({bindings_text},{})", fingerprint_expr(body, anchor))
        }
        BoundExprKind::Lambda { params, body } => {
            let params_text = params
                .iter()
                .map(|param| param.normalized_name.clone())
                .collect::<Vec<_>>()
                .join(",");
            format!("lambda({params_text},{})", fingerprint_expr(body, anchor))
        }
    }
}

fn dependency_touches_cell(dependency: &Dependency, sheet_id: &SheetId, addr: CellAddr) -> bool {
    match dependency {
        Dependency::Cell {
            sheet_id: dep_sheet,
            address,
            ..
        } => dep_sheet == sheet_id && *address == addr,
        Dependency::Range {
            sheet_id: dep_sheet,
            bounds,
            ..
        } => dep_sheet == sheet_id && bounds.contains(addr),
        Dependency::Structured {
            sheet_id: dep_sheet,
            bounds,
            ..
        } => dep_sheet == sheet_id && bounds.contains(addr),
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => sheet_ids.iter().any(|id| id == sheet_id) && bounds.contains(addr),
        _ => false,
    }
}

fn run_empty_cell_lint(
    workbook: &Workbook,
    formulas: &[FormulaInfo<'_>],
    inputs: &[&ResolvedTarget],
    tables: &[(SheetId, RangeRef)],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    for formula in formulas {
        if formula.bound.is_none() {
            continue;
        }
        for dependency in &formula.deps {
            let Dependency::Cell {
                sheet_id,
                sheet_name,
                address,
            } = dependency
            else {
                continue;
            };
            if sheet_id == &formula.sheet_id && *address == formula.addr {
                continue;
            }
            if cell_in_ranges(inputs, sheet_id, *address)
                || cell_in_table(tables, sheet_id, *address)
            {
                continue;
            }
            if !cell_is_empty(workbook, sheet_id, *address) {
                continue;
            }
            out.push(diagnostic_with_confidence(
                LintRule::EmptyCellReference,
                setting.severity,
                format!(
                    "formula at {}!{} references empty cell {}!{}",
                    formula.sheet_name, formula.addr, sheet_name, address
                ),
                DiagnosticLocation::sheet_cell(formula.sheet_name.clone(), formula.addr),
                vec![DiagnosticLocation::sheet_cell(sheet_name.clone(), *address)],
            ));
        }
    }
}

fn run_outside_used_range_lint(
    workbook: &Workbook,
    formulas: &[FormulaInfo<'_>],
    inputs: &[&ResolvedTarget],
    tables: &[(SheetId, RangeRef)],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    for formula in formulas {
        if formula.bound.is_none() {
            continue;
        }
        for dependency in &formula.deps {
            match dependency {
                Dependency::Cell {
                    sheet_id,
                    sheet_name,
                    address,
                } => {
                    let Some(sheet) = workbook.sheet(sheet_id) else {
                        continue;
                    };
                    let Some(used) = sheet.data().used_range() else {
                        continue;
                    };
                    if used.contains(*address)
                        || cell_in_ranges(inputs, sheet_id, *address)
                        || cell_in_table(tables, sheet_id, *address)
                    {
                        continue;
                    }
                    out.push(diagnostic_with_confidence(
                        LintRule::OutsideUsedRange,
                        setting.severity,
                        format!(
                            "formula at {}!{} references {}!{} outside the sheet used range {}",
                            formula.sheet_name, formula.addr, sheet_name, address, used
                        ),
                        DiagnosticLocation::sheet_cell(formula.sheet_name.clone(), formula.addr),
                        vec![DiagnosticLocation::sheet_cell(sheet_name.clone(), *address)],
                    ));
                }
                Dependency::Range {
                    sheet_id,
                    sheet_name,
                    bounds,
                } => {
                    if bounds.is_whole_columns() || bounds.is_whole_rows() {
                        continue;
                    }
                    let Some(sheet) = workbook.sheet(sheet_id) else {
                        continue;
                    };
                    let Some(used) = sheet.data().used_range() else {
                        continue;
                    };
                    if range_overlaps(*bounds, used)
                        || range_overlaps_any_input(inputs, sheet_id, *bounds)
                        || range_overlaps_any_table(tables, sheet_id, *bounds)
                    {
                        continue;
                    }
                    out.push(diagnostic_with_confidence(
                        LintRule::OutsideUsedRange,
                        setting.severity,
                        format!(
                            "formula at {}!{} references range {}!{} outside the sheet used range {}",
                            formula.sheet_name, formula.addr, sheet_name, bounds, used
                        ),
                        DiagnosticLocation::sheet_cell(
                            formula.sheet_name.clone(),
                            formula.addr,
                        ),
                        vec![DiagnosticLocation::sheet_range(
                            sheet_name.clone(),
                            *bounds,
                        )],
                    ));
                }
                _ => {}
            }
        }
    }
}

fn run_self_reference_lint(
    formulas: &[FormulaInfo<'_>],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    for formula in formulas {
        if formula.bound.is_none() {
            continue;
        }
        let mut direct = false;
        let mut containing = false;
        for dependency in &formula.deps {
            match dependency {
                Dependency::Cell {
                    sheet_id, address, ..
                } if sheet_id == &formula.sheet_id && *address == formula.addr => {
                    direct = true;
                    break;
                }
                Dependency::Range {
                    sheet_id, bounds, ..
                }
                | Dependency::Structured {
                    sheet_id, bounds, ..
                } if sheet_id == &formula.sheet_id && bounds.contains(formula.addr) => {
                    containing = true;
                }
                Dependency::ThreeD {
                    sheet_ids, bounds, ..
                } if sheet_ids.contains(&formula.sheet_id) && bounds.contains(formula.addr) => {
                    containing = true;
                }
                _ => {}
            }
        }
        if !direct && !containing {
            continue;
        }
        let (kind, confidence) = if direct {
            ("cell", "high")
        } else {
            ("range", "medium")
        };
        out.push(
            Diagnostic::new(
                LintRule::SelfReference.code(),
                setting.severity,
                DiagnosticCategory::Validation,
                format!(
                    "formula at {}!{} references its own {} (circular reference)",
                    formula.sheet_name, formula.addr, kind
                ),
                DiagnosticLocation::sheet_cell(formula.sheet_name.clone(), formula.addr),
            )
            .with_note(format!("rule: {}", LintRule::SelfReference.name()))
            .with_note(format!("confidence: {confidence}")),
        );
    }
}

fn formula_cell_key(sheet_id: &SheetId, addr: CellAddr) -> (SheetId, CellAddr) {
    (sheet_id.clone(), addr)
}

fn run_inconsistent_pattern_lint(
    formulas: &[FormulaInfo<'_>],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    // Map (sheet_id, addr) -> (sheet_name, fingerprint, location) for bound
    // formula cells.
    let mut by_sheet: BTreeMap<SheetId, Vec<(String, CellAddr, String)>> = BTreeMap::new();
    for formula in formulas {
        let Some(bound) = formula.bound else {
            continue;
        };
        let fingerprint = formula_fingerprint(bound);
        by_sheet.entry(formula.sheet_id.clone()).or_default().push((
            formula.sheet_name.clone(),
            formula.addr,
            fingerprint,
        ));
    }
    let mut emitted: BTreeSet<(SheetId, CellAddr)> = BTreeSet::new();

    for (sheet_id, mut cells) in by_sheet {
        // Horizontal runs per row.
        let mut by_row: BTreeMap<u32, Vec<(u32, String, String)>> = BTreeMap::new();
        for (sheet_name, addr, fingerprint) in &cells {
            by_row.entry(addr.row()).or_default().push((
                addr.col(),
                sheet_name.clone(),
                fingerprint.clone(),
            ));
        }
        for (row, mut row_cells) in by_row {
            row_cells.sort_by_key(|(col, _, _)| *col);
            let mut start = 0usize;
            while start < row_cells.len() {
                let mut end = start + 1;
                while end < row_cells.len()
                    && row_cells[end].0 == row_cells[end - 1].0.saturating_add(1)
                {
                    end += 1;
                }
                let run = &row_cells[start..end];
                if run.len() >= 3 {
                    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
                    for (_, _, fingerprint) in run {
                        *counts.entry(fingerprint.as_str()).or_default() += 1;
                    }
                    let majority = counts
                        .iter()
                        .max_by_key(|(fingerprint, count)| (**count, *fingerprint))
                        .filter(|(_, count)| **count >= 2)
                        .map(|(fingerprint, count)| ((*fingerprint).to_owned(), *count));
                    if let Some((majority_fingerprint, majority_count)) = majority {
                        for (col, sheet_name, fingerprint) in run {
                            if fingerprint != &majority_fingerprint {
                                let addr = match CellAddr::new(row, *col) {
                                    Ok(addr) => addr,
                                    Err(_) => continue,
                                };
                                let key = formula_cell_key(&sheet_id, addr);
                                if !emitted.insert(key) {
                                    continue;
                                }
                                let related: Vec<DiagnosticLocation> = run
                                    .iter()
                                    .filter(|(_, _, other)| other == &majority_fingerprint)
                                    .take(2)
                                    .filter_map(|(col, name, _)| {
                                        CellAddr::new(row, *col).ok().map(|addr| {
                                            DiagnosticLocation::sheet_cell(name.clone(), addr)
                                        })
                                    })
                                    .collect();
                                let _ = majority_count;
                                out.push(diagnostic_with_confidence(
                                    LintRule::InconsistentFormulaPattern,
                                    setting.severity,
                                    format!(
                                        "formula at {sheet_name}!{addr} has a different pattern from {majority_count} adjacent formula(s) in row {row}"
                                    ),
                                    DiagnosticLocation::sheet_cell(sheet_name.clone(), addr),
                                    related,
                                ));
                            }
                        }
                    }
                }
                start = end;
            }
        }

        // Vertical runs per column.
        cells.sort_by_key(|(_, addr, _)| *addr);
        let mut by_col: BTreeMap<u32, Vec<(u32, String, String)>> = BTreeMap::new();
        for (sheet_name, addr, fingerprint) in &cells {
            by_col.entry(addr.col()).or_default().push((
                addr.row(),
                sheet_name.clone(),
                fingerprint.clone(),
            ));
        }
        for (col, mut col_cells) in by_col {
            col_cells.sort_by_key(|(row, _, _)| *row);
            let mut start = 0usize;
            while start < col_cells.len() {
                let mut end = start + 1;
                while end < col_cells.len()
                    && col_cells[end].0 == col_cells[end - 1].0.saturating_add(1)
                {
                    end += 1;
                }
                let run = &col_cells[start..end];
                if run.len() >= 3 {
                    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
                    for (_, _, fingerprint) in run {
                        *counts.entry(fingerprint.as_str()).or_default() += 1;
                    }
                    let majority = counts
                        .iter()
                        .max_by_key(|(fingerprint, count)| (**count, *fingerprint))
                        .filter(|(_, count)| **count >= 2)
                        .map(|(fingerprint, count)| ((*fingerprint).to_owned(), *count));
                    if let Some((majority_fingerprint, majority_count)) = majority {
                        for (row, sheet_name, fingerprint) in run {
                            if fingerprint != &majority_fingerprint {
                                let addr = match CellAddr::new(*row, col) {
                                    Ok(addr) => addr,
                                    Err(_) => continue,
                                };
                                let key = formula_cell_key(&sheet_id, addr);
                                if !emitted.insert(key) {
                                    continue;
                                }
                                let related: Vec<DiagnosticLocation> = run
                                    .iter()
                                    .filter(|(_, _, other)| other == &majority_fingerprint)
                                    .take(2)
                                    .filter_map(|(row, name, _)| {
                                        CellAddr::new(*row, col).ok().map(|addr| {
                                            DiagnosticLocation::sheet_cell(name.clone(), addr)
                                        })
                                    })
                                    .collect();
                                out.push(diagnostic_with_confidence(
                                    LintRule::InconsistentFormulaPattern,
                                    setting.severity,
                                    format!(
                                        "formula at {sheet_name}!{addr} has a different pattern from {majority_count} adjacent formula(s) in column {col}"
                                    ),
                                    DiagnosticLocation::sheet_cell(sheet_name.clone(), addr),
                                    related,
                                ));
                            }
                        }
                    }
                }
                start = end;
            }
        }
    }
}

fn numeric_constant(sheet: &teburu_core::Sheet, addr: CellAddr) -> bool {
    matches!(
        sheet.cell(addr).map(|cell| cell.content()),
        Some(CellContent::Value(CellValue::Number(_)))
    )
}

fn formula_run_references_any(
    formulas: &[&FormulaInfo<'_>],
    sheet_id: &SheetId,
    constants: &[CellAddr],
) -> bool {
    for info in formulas {
        for dependency in &info.deps {
            for addr in constants {
                if dependency_touches_cell(dependency, sheet_id, *addr) {
                    return true;
                }
            }
        }
    }
    false
}

fn run_hard_coded_constant_lint(
    workbook: &Workbook,
    formulas: &[FormulaInfo<'_>],
    inputs: &[&ResolvedTarget],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    let formula_map: BTreeMap<(SheetId, CellAddr), &FormulaInfo<'_>> = formulas
        .iter()
        .filter(|info| info.bound.is_some())
        .map(|info| ((info.sheet_id.clone(), info.addr), info))
        .collect();
    let mut emitted: BTreeSet<(SheetId, u32, u32, u32, u32)> = BTreeSet::new();

    for sheet in workbook.sheets() {
        let sheet_id = sheet.id();
        // Vertical formula runs: group formula cells by column.
        let mut formulas_by_col: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for (addr, cell) in sheet.data().iter() {
            if cell.formula().is_some()
                && let Some(_) = formula_map.get(&(sheet_id.clone(), addr))
            {
                formulas_by_col
                    .entry(addr.col())
                    .or_default()
                    .insert(addr.row());
            }
        }
        for (col, rows) in &formulas_by_col {
            let sorted: Vec<u32> = rows.iter().copied().collect();
            let mut start = 0usize;
            while start < sorted.len() {
                let mut end = start + 1;
                while end < sorted.len() && sorted[end] == sorted[end - 1].saturating_add(1) {
                    end += 1;
                }
                let run_rows = &sorted[start..end];
                if run_rows.len() >= 2 {
                    let run_formulas: Vec<&FormulaInfo<'_>> = run_rows
                        .iter()
                        .filter_map(|row| {
                            CellAddr::new(*row, *col).ok().and_then(|addr| {
                                formula_map.get(&(sheet_id.clone(), addr)).copied()
                            })
                        })
                        .collect();
                    if run_formulas.len() == run_rows.len() {
                        for neighbor_col in [col.checked_sub(1), col.checked_add(1)]
                            .into_iter()
                            .flatten()
                        {
                            if neighbor_col == 0 {
                                continue;
                            }
                            let mut constant_addrs = Vec::new();
                            for row in run_rows {
                                let Ok(addr) = CellAddr::new(*row, neighbor_col) else {
                                    continue;
                                };
                                if cell_in_ranges(inputs, sheet_id, addr) {
                                    continue;
                                }
                                if numeric_constant(sheet, addr) {
                                    constant_addrs.push(addr);
                                }
                            }
                            if constant_addrs.len() < 2 {
                                continue;
                            }
                            if formula_run_references_any(&run_formulas, sheet_id, &constant_addrs)
                            {
                                continue;
                            }
                            let first_row = run_rows.first().copied().unwrap_or(1);
                            let last_row = run_rows.last().copied().unwrap_or(first_row);
                            let first_col = (*col).min(neighbor_col);
                            let last_col = (*col).max(neighbor_col);
                            let key = (sheet_id.clone(), first_row, first_col, last_row, last_col);
                            if !emitted.insert(key) {
                                continue;
                            }
                            let Ok(top_left) = CellAddr::new(first_row, *col) else {
                                continue;
                            };
                            let Ok(bottom_right) = CellAddr::new(last_row, *col) else {
                                continue;
                            };
                            let formula_range = RangeRef::from_addrs(top_left, bottom_right).ok();
                            let primary = match formula_range {
                                Some(range) => {
                                    DiagnosticLocation::sheet_range(sheet.name().as_str(), range)
                                }
                                None => {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), top_left)
                                }
                            };
                            let related: Vec<DiagnosticLocation> = constant_addrs
                                .iter()
                                .take(4)
                                .map(|addr| {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), *addr)
                                })
                                .collect();
                            out.push(diagnostic_with_confidence(
                                LintRule::HardCodedConstant,
                                setting.severity,
                                format!(
                                    "{} numeric constant(s) sit next to formula range {}!{}:{} in column {}",
                                    constant_addrs.len(),
                                    sheet.name().as_str(),
                                    top_left,
                                    bottom_right,
                                    col
                                ),
                                primary,
                                related,
                            ));
                        }
                    }
                }
                start = end;
            }
        }

        // Horizontal formula runs: group formula cells by row.
        let mut formulas_by_row: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for (addr, cell) in sheet.data().iter() {
            if cell.formula().is_some() && formula_map.contains_key(&(sheet_id.clone(), addr)) {
                formulas_by_row
                    .entry(addr.row())
                    .or_default()
                    .insert(addr.col());
            }
        }
        for (row, cols) in &formulas_by_row {
            let sorted: Vec<u32> = cols.iter().copied().collect();
            let mut start = 0usize;
            while start < sorted.len() {
                let mut end = start + 1;
                while end < sorted.len() && sorted[end] == sorted[end - 1].saturating_add(1) {
                    end += 1;
                }
                let run_cols = &sorted[start..end];
                if run_cols.len() >= 2 {
                    let run_formulas: Vec<&FormulaInfo<'_>> = run_cols
                        .iter()
                        .filter_map(|col| {
                            CellAddr::new(*row, *col).ok().and_then(|addr| {
                                formula_map.get(&(sheet_id.clone(), addr)).copied()
                            })
                        })
                        .collect();
                    if run_formulas.len() == run_cols.len() {
                        for neighbor_row in [row.checked_sub(1), row.checked_add(1)]
                            .into_iter()
                            .flatten()
                        {
                            if neighbor_row == 0 {
                                continue;
                            }
                            let mut constant_addrs = Vec::new();
                            for col in run_cols {
                                let Ok(addr) = CellAddr::new(neighbor_row, *col) else {
                                    continue;
                                };
                                if cell_in_ranges(inputs, sheet_id, addr) {
                                    continue;
                                }
                                if numeric_constant(sheet, addr) {
                                    constant_addrs.push(addr);
                                }
                            }
                            if constant_addrs.len() < 2 {
                                continue;
                            }
                            if formula_run_references_any(&run_formulas, sheet_id, &constant_addrs)
                            {
                                continue;
                            }
                            let first_col = run_cols.first().copied().unwrap_or(1);
                            let last_col = run_cols.last().copied().unwrap_or(first_col);
                            let first_row = (*row).min(neighbor_row);
                            let last_row = (*row).max(neighbor_row);
                            let key = (sheet_id.clone(), first_row, first_col, last_row, last_col);
                            if !emitted.insert(key) {
                                continue;
                            }
                            let Ok(top_left) = CellAddr::new(*row, first_col) else {
                                continue;
                            };
                            let Ok(bottom_right) = CellAddr::new(*row, last_col) else {
                                continue;
                            };
                            let formula_range = RangeRef::from_addrs(top_left, bottom_right).ok();
                            let primary = match formula_range {
                                Some(range) => {
                                    DiagnosticLocation::sheet_range(sheet.name().as_str(), range)
                                }
                                None => {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), top_left)
                                }
                            };
                            let related: Vec<DiagnosticLocation> = constant_addrs
                                .iter()
                                .take(4)
                                .map(|addr| {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), *addr)
                                })
                                .collect();
                            out.push(diagnostic_with_confidence(
                                LintRule::HardCodedConstant,
                                setting.severity,
                                format!(
                                    "{} numeric constant(s) sit next to formula range {}!{}:{} in row {}",
                                    constant_addrs.len(),
                                    sheet.name().as_str(),
                                    top_left,
                                    bottom_right,
                                    row
                                ),
                                primary,
                                related,
                            ));
                        }
                    }
                }
                start = end;
            }
        }
    }
}

/// Runs the configured reference-consistency lints.
///
/// `resolved_inputs` are the validated input binding targets used as
/// false-positive suppression ranges. The returned diagnostics are
/// deterministically sorted and deduplicated.
#[must_use]
pub fn run_lints(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    manifest: &BindingManifest,
    resolved_inputs: &BTreeMap<String, ResolvedTarget>,
    config: &LintConfig,
) -> Vec<Diagnostic> {
    if LintRule::ALL.iter().all(|rule| !config.is_enabled(*rule)) {
        return Vec::new();
    }
    let inputs = input_ranges(resolved_inputs);
    let tables = table_ranges(workbook);
    let mut formulas: Vec<FormulaInfo<'_>> = Vec::with_capacity(bound.formulas.len());
    for entry in &bound.formulas {
        let bound_formula = entry.result.bound.as_ref();
        let deps: Vec<Dependency> = match bound_formula {
            Some(formula) => {
                let DependencySet { dependencies, .. } = extract_dependencies(formula);
                dependencies
            }
            None => Vec::new(),
        };
        formulas.push(FormulaInfo {
            sheet_id: entry.sheet_id.clone(),
            sheet_name: entry.sheet_name.clone(),
            addr: entry.address,
            bound: bound_formula,
            deps,
        });
    }
    let mut diagnostics = Vec::new();
    let _ = manifest;
    let _ = SheetKind::Worksheet;

    if config.empty_cell_reference.enabled {
        run_empty_cell_lint(
            workbook,
            &formulas,
            &inputs,
            &tables,
            config.empty_cell_reference,
            &mut diagnostics,
        );
    }
    if config.outside_used_range.enabled {
        run_outside_used_range_lint(
            workbook,
            &formulas,
            &inputs,
            &tables,
            config.outside_used_range,
            &mut diagnostics,
        );
    }
    if config.inconsistent_formula_pattern.enabled {
        run_inconsistent_pattern_lint(
            &formulas,
            config.inconsistent_formula_pattern,
            &mut diagnostics,
        );
    }
    if config.self_reference.enabled {
        run_self_reference_lint(&formulas, config.self_reference, &mut diagnostics);
    }
    if config.hard_coded_constant.enabled {
        run_hard_coded_constant_lint(
            workbook,
            &formulas,
            &inputs,
            config.hard_coded_constant,
            &mut diagnostics,
        );
    }
    let _ = CellRef::new;
    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}
