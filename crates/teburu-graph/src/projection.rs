//! Deterministic projection from a [`WorkbookDocument`] plus parsed formula
//! ASTs into a [`WorkbookGraph`].
//!
//! The projection performs no I/O, never panics on malformed formula text or
//! unusual workbook models, and records opaque/unparseable formulas,
//! unresolved references, and undeclared external links as deterministic
//! diagnostics and node/edge properties.

use std::collections::{BTreeMap, BTreeSet};

use teburu_core::WorkbookDocument;
use teburu_core::address::{CellAddr, MAX_COLS, MAX_ROWS, RangeRef};
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation};
use teburu_core::ids::{NodeId, Revision, SheetId, WorkbookId};
use teburu_core::sheet::{Cell, CellContent, FormulaKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::{DefinedName, DefinedNameScope, Table, Workbook};
use teburu_formula::{
    BinaryOp, Expr, ExprKind, Formula as ParsedFormula, ReferenceQualifier, SheetRange,
    StructuredCompoundItem, StructuredKeyword, StructuredReference, StructuredSpecifier,
    parse_formula, print_structured_reference, strip_function_prefixes,
};

use crate::graph::{ResolvedRange, WorkbookGraph};
use crate::ids;
use crate::model::{
    Edge, EdgeKind, Node, NodeKind, RangeBounds, RangeForm, RangeKey, RangeSheetScope,
    ReferenceKind, ReferenceMarker, ResolutionStatus,
};
use crate::overlay::{
    CALC_OVERLAY_PROPERTY, CALC_PROPERTY_PREFIX, CellComputationState, ComputationFlag,
    DynamicDependencyOverlay, GraphComputationOverlay, OverlayCellKey, ScalarComputationValue,
};
use crate::value::GraphValue;

/// Result of projecting a document into a graph.
///
/// `diagnostics` is sorted deterministically (`Diagnostic` ordering) and
/// contains graph-projection warnings such as opaque formula text, unresolved
/// references, and undeclared external workbooks. Graph projection never fails
/// on malformed formula/reference input; it records warnings and opaque
/// markers instead.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphBuildResult {
    /// The projected immutable property graph.
    pub graph: WorkbookGraph,
    /// Deterministic projection diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl GraphBuildResult {
    /// Consumes the result and returns `(graph, diagnostics)`.
    #[must_use]
    pub fn into_parts(self) -> (WorkbookGraph, Vec<Diagnostic>) {
        (self.graph, self.diagnostics)
    }
}

/// Builds a deterministic property graph from a [`WorkbookDocument`].
///
/// Equivalent to [`WorkbookGraph::from_document`].
#[must_use]
pub fn build_workbook_graph(document: &WorkbookDocument) -> GraphBuildResult {
    build_projection(document)
}

/// Builds a deterministic property graph from a [`WorkbookDocument`] and
/// merges a calc-aware [`GraphComputationOverlay`].
#[must_use]
pub fn build_workbook_graph_with_overlay(
    document: &WorkbookDocument,
    overlay: &GraphComputationOverlay,
) -> GraphBuildResult {
    let mut result = build_projection(document);
    result.graph = result
        .graph
        .apply_computation_overlay(document.workbook(), overlay);
    result
}

/// Builds a deterministic static property graph from a semantic [`Workbook`]
/// and explicit revision (without a lossless package/document).
#[must_use]
pub fn build_workbook_graph_from_workbook(
    workbook: &Workbook,
    revision: Revision,
) -> GraphBuildResult {
    build_projection_parts(workbook, revision)
}

/// Builds a graph from a semantic workbook and merges a computation overlay.
#[must_use]
pub fn build_workbook_graph_from_workbook_with_overlay(
    workbook: &Workbook,
    revision: Revision,
    overlay: &GraphComputationOverlay,
) -> GraphBuildResult {
    let mut result = build_projection_parts(workbook, revision);
    result.graph = result.graph.apply_computation_overlay(workbook, overlay);
    result
}

impl WorkbookGraph {
    /// Projects `document` into a deterministic property graph plus diagnostics.
    #[must_use]
    pub fn from_document(document: &WorkbookDocument) -> GraphBuildResult {
        build_projection(document)
    }

    /// Projects a semantic workbook into a deterministic property graph with
    /// revision `0`.
    #[must_use]
    pub fn from_workbook(workbook: &Workbook) -> GraphBuildResult {
        build_projection_parts(workbook, Revision::ZERO)
    }

    /// Projects a semantic workbook with an explicit revision.
    #[must_use]
    pub fn from_workbook_with_revision(
        workbook: &Workbook,
        revision: Revision,
    ) -> GraphBuildResult {
        build_projection_parts(workbook, revision)
    }

    /// Returns a new graph with `overlay` applied. Any previous computation
    /// overlay is stripped first, so incremental repeated application is
    /// deterministic and equals a full rebuild.
    #[must_use]
    pub fn apply_computation_overlay(
        &self,
        workbook: &Workbook,
        overlay: &GraphComputationOverlay,
    ) -> Self {
        let mut normalized = overlay.clone();
        normalized.normalize();
        let mut assembler = GraphAssembler::from_overlay_stripped(self, workbook);
        apply_computation_overlay_to_assembler(&mut assembler, workbook, &normalized);
        let GraphAssembler {
            nodes,
            edges,
            range_keys,
            range_membership,
            cells_by_sheet_addr,
            ..
        } = assembler;
        WorkbookGraph::from_assembled(
            nodes.into_values().collect(),
            edges.into_values().collect(),
            range_keys,
            range_membership,
            cells_by_sheet_addr,
        )
    }

    /// Alias for [`Self::apply_computation_overlay`] emphasizing rebuild from
    /// an existing graph and overlay.
    #[must_use]
    pub fn rebuild_with_computation_overlay(
        &self,
        workbook: &Workbook,
        overlay: &GraphComputationOverlay,
    ) -> Self {
        self.apply_computation_overlay(workbook, overlay)
    }
}

/// Stabilized sheet metadata used during projection and AST resolution.
#[derive(Debug, Clone)]
struct SheetMeta {
    id: SheetId,
    name: String,
    tab_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NameScopeKey {
    Workbook,
    Sheet(SheetId),
}

/// Owned semantic model index used by formula-AST reference extraction.
#[derive(Debug)]
struct ModelIndex {
    workbook_id: WorkbookId,
    sheets: Vec<SheetMeta>,
    sheet_by_id: BTreeMap<SheetId, usize>,
    sheet_by_folded: BTreeMap<String, usize>,
    tables: Vec<Table>,
    table_by_folded: BTreeMap<String, usize>,
    defined_names: Vec<DefinedName>,
    defined_names_by_key: BTreeMap<(NameScopeKey, String), usize>,
}

impl ModelIndex {
    fn new(workbook: &Workbook) -> Self {
        let workbook_id = workbook.id().clone();
        let mut sheets = Vec::with_capacity(workbook.sheets().len());
        let mut sheet_by_id = BTreeMap::new();
        let mut sheet_by_folded = BTreeMap::new();
        for (tab_index, sheet) in workbook.sheets().iter().enumerate() {
            let meta = SheetMeta {
                id: sheet.id().clone(),
                name: sheet.name().as_str().to_owned(),
                tab_index,
            };
            sheet_by_id.insert(meta.id.clone(), tab_index);
            sheet_by_folded.insert(meta.name.to_lowercase(), tab_index);
            sheets.push(meta);
        }

        let tables: Vec<Table> = workbook.tables().to_vec();
        let mut table_by_folded = BTreeMap::new();
        for (index, table) in tables.iter().enumerate() {
            table_by_folded.insert(table.name().to_lowercase(), index);
        }

        let defined_names: Vec<DefinedName> = workbook.defined_names().to_vec();
        let mut defined_names_by_key = BTreeMap::new();
        for (index, name) in defined_names.iter().enumerate() {
            let scope = match name.scope() {
                DefinedNameScope::Workbook => NameScopeKey::Workbook,
                DefinedNameScope::Sheet(sheet_id) => NameScopeKey::Sheet(sheet_id.clone()),
            };
            defined_names_by_key.insert((scope, name.name().to_lowercase()), index);
        }

        Self {
            workbook_id,
            sheets,
            sheet_by_id,
            sheet_by_folded,
            tables,
            table_by_folded,
            defined_names,
            defined_names_by_key,
        }
    }

    fn sheet_meta(&self, sheet_id: &SheetId) -> Option<&SheetMeta> {
        self.sheet_by_id
            .get(sheet_id)
            .and_then(|&index| self.sheets.get(index))
    }

    fn sheet_meta_by_folded(&self, name: &str) -> Option<&SheetMeta> {
        self.sheet_by_folded
            .get(&name.to_lowercase())
            .and_then(|&index| self.sheets.get(index))
    }

    fn table_by_name(&self, name: &str) -> Option<&Table> {
        self.table_by_folded
            .get(&name.to_lowercase())
            .and_then(|&index| self.tables.get(index))
    }

    fn table_for_cell(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Table> {
        self.tables
            .iter()
            .find(|table| table.sheet() == sheet_id && table.reference().contains(addr))
    }

    fn defined_name(&self, sheet_id: Option<&SheetId>, name: &str) -> Option<&DefinedName> {
        let folded = name.to_lowercase();
        if let Some(sheet_id) = sheet_id
            && let Some(&index) = self
                .defined_names_by_key
                .get(&(NameScopeKey::Sheet(sheet_id.clone()), folded.clone()))
        {
            return self.defined_names.get(index);
        }
        self.defined_names_by_key
            .get(&(NameScopeKey::Workbook, folded))
            .and_then(|&index| self.defined_names.get(index))
    }
}

/// A resolved range with cell-coverage metadata.
#[derive(Debug, Clone)]
struct RangeSpec {
    key: RangeKey,
    label: String,
    resolution: ResolutionStatus,
    properties: BTreeMap<String, GraphValue>,
    resolved: Option<ResolvedRange>,
    structured_table: Option<NodeId>,
    external_target: Option<String>,
}

impl RangeSpec {
    fn new(
        key: RangeKey,
        display: String,
        resolution: ResolutionStatus,
        mut properties: BTreeMap<String, GraphValue>,
    ) -> Self {
        put_str(&mut properties, "form", key.form.as_str());
        put_str(&mut properties, "range_key", &key.canonical_string());
        put_str(&mut properties, "display", &display);
        put_str(&mut properties, "resolution", resolution.as_str());
        Self {
            key,
            label: display,
            resolution,
            properties,
            resolved: None,
            structured_table: None,
            external_target: None,
        }
    }

    fn with_resolved(mut self, resolved: Option<ResolvedRange>) -> Self {
        self.resolved = resolved;
        self
    }

    fn with_structured_table(mut self, table: Option<NodeId>) -> Self {
        self.structured_table = table;
        self
    }

    fn with_external_target(mut self, target: Option<String>) -> Self {
        self.external_target = target;
        self
    }
}

#[derive(Debug, Clone)]
enum RefTarget {
    Range(Box<RangeSpec>),
    DefinedNameNode(NodeId),
}

#[derive(Debug, Clone)]
struct ExtractedRef {
    target: RefTarget,
    reference_kind: ReferenceKind,
    marker: ReferenceMarker,
    resolution: ResolutionStatus,
    spill: bool,
}

#[derive(Debug)]
struct Extraction {
    refs: Vec<ExtractedRef>,
    dynamic_functions: BTreeSet<String>,
    volatile_functions: BTreeSet<String>,
}

struct RefWalker<'a> {
    index: &'a ModelIndex,
    current_sheet: &'a SheetMeta,
    anchor: Option<CellAddr>,
    locals: Vec<String>,
    spill: bool,
    extraction: Extraction,
}

impl<'a> RefWalker<'a> {
    fn extract(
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
            ExprKind::Unary { operand, .. }
            | ExprKind::Percent(operand)
            | ExprKind::ImplicitIntersection(operand) => self.walk_expr(operand),
            ExprKind::Spill(operand) => {
                let previous = self.spill;
                self.spill = true;
                self.walk_expr(operand);
                self.spill = previous;
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Range && self.try_walk_combined_range(left, right) {
                    return;
                }
                self.walk_expr(left);
                self.walk_expr(right);
            }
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

    fn walk_name(&mut self, name: &teburu_formula::Name) {
        if self.is_local(&name.text) {
            return;
        }
        if let Some(qualifier) = name.qualifier.as_ref() {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let spec = external_range_spec(
                    workbook_name.clone(),
                    sheet_range_text(&qualifier.sheets),
                    None,
                    Some(name.text.clone()),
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
            let spec = dynamic_spec(&base, call_expr.to_string());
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

fn normalize_local_name(text: &str) -> String {
    let lowered = text.to_lowercase();
    lowered
        .strip_prefix("_xlpm.")
        .unwrap_or(&lowered)
        .to_owned()
}

fn binding_name(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) if name.qualifier.is_none() => Some(normalize_local_name(&name.text)),
        _ => None,
    }
}

fn function_base(raw_name: &str) -> String {
    strip_function_prefixes(raw_name).to_ascii_uppercase()
}

fn is_volatile_function(base: &str) -> bool {
    matches!(
        base,
        "NOW"
            | "TODAY"
            | "RAND"
            | "RANDBETWEEN"
            | "RANDARRAY"
            | "OFFSET"
            | "INDIRECT"
            | "INFO"
            | "CELL"
    )
}

enum SimpleOperand<'a> {
    Cell {
        qualifier: Option<&'a ReferenceQualifier>,
        addr: CellAddr,
    },
    Column {
        qualifier: Option<&'a ReferenceQualifier>,
        col: u32,
    },
    Row {
        qualifier: Option<&'a ReferenceQualifier>,
        row: u32,
    },
}

fn simple_operand(expr: &Expr) -> Option<SimpleOperand<'_>> {
    match &expr.kind {
        ExprKind::CellRef(cell) => {
            let addr = CellAddr::new(cell.row, cell.col).ok()?;
            Some(SimpleOperand::Cell {
                qualifier: cell.qualifier.as_ref(),
                addr,
            })
        }
        ExprKind::ColumnRef(column) => {
            if column.col == 0 || column.col > MAX_COLS {
                return None;
            }
            Some(SimpleOperand::Column {
                qualifier: column.qualifier.as_ref(),
                col: column.col,
            })
        }
        ExprKind::RowRef(row) => {
            if row.row == 0 || row.row > MAX_ROWS {
                return None;
            }
            Some(SimpleOperand::Row {
                qualifier: row.qualifier.as_ref(),
                row: row.row,
            })
        }
        _ => None,
    }
}

fn combine_qualifiers<'a>(
    left: Option<&'a ReferenceQualifier>,
    right: Option<&'a ReferenceQualifier>,
) -> Option<Option<&'a ReferenceQualifier>> {
    match (left, right) {
        (None, None) => Some(None),
        (Some(qualifier), None) | (None, Some(qualifier)) => Some(Some(qualifier)),
        (Some(left), Some(right)) if left == right => Some(Some(left)),
        (Some(_), Some(_)) => None,
    }
}

fn sheet_range_text(sheets: &SheetRange) -> String {
    match sheets {
        SheetRange::Single(sheet) => sheet.clone(),
        SheetRange::Range { first, last } => format!("{first}:{last}"),
    }
}

fn reference_kind_for_qualifier(
    qualifier: Option<&ReferenceQualifier>,
    default: ReferenceKind,
) -> ReferenceKind {
    match qualifier {
        Some(qualifier) if qualifier.workbook.is_some() => ReferenceKind::External,
        Some(qualifier) if qualifier.sheets.is_3d() => ReferenceKind::ThreeD,
        _ => default,
    }
}

trait SheetRangeExt {
    fn is_3d(&self) -> bool;
}

impl SheetRangeExt for SheetRange {
    fn is_3d(&self) -> bool {
        matches!(self, Self::Range { .. })
    }
}

fn put_str(properties: &mut BTreeMap<String, GraphValue>, key: &str, value: &str) {
    properties.insert(key.to_owned(), GraphValue::String(value.to_owned()));
}

fn put_bool(properties: &mut BTreeMap<String, GraphValue>, key: &str, value: bool) {
    properties.insert(key.to_owned(), GraphValue::Bool(value));
}

fn put_int(properties: &mut BTreeMap<String, GraphValue>, key: &str, value: i64) {
    properties.insert(key.to_owned(), GraphValue::Int(value));
}

fn put_u32_int(properties: &mut BTreeMap<String, GraphValue>, key: &str, value: u32) {
    put_int(properties, key, i64::from(value));
}

fn put_bounds_properties(properties: &mut BTreeMap<String, GraphValue>, bounds: RangeBounds) {
    put_str(properties, "bounds", &bounds.to_a1());
    put_str(properties, "top_left", &bounds.top_left().to_a1());
    put_str(properties, "bottom_right", &bounds.bottom_right().to_a1());
    put_u32_int(properties, "row_count", bounds.row_count());
    put_u32_int(properties, "col_count", bounds.col_count());
    put_int(
        properties,
        "cell_count",
        i64::try_from(bounds.cell_count()).unwrap_or(i64::MAX),
    );
}

fn single_sheet_range_spec(
    sheet_key_name: String,
    sheet_id: Option<SheetId>,
    bounds: RangeBounds,
    resolution: ResolutionStatus,
) -> RangeSpec {
    let form = bounds.canonical_form();
    let key = RangeKey::new(
        form,
        RangeSheetScope::Single(sheet_key_name.clone()),
        Some(bounds),
        None,
    );
    let display = format!("{sheet_key_name}!{}", bounds.to_a1());
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "sheet", &sheet_key_name);
    if let Some(sheet_id) = &sheet_id {
        put_str(&mut properties, "sheet_id", sheet_id.as_str());
    }
    put_bounds_properties(&mut properties, bounds);
    let resolved = if resolution == ResolutionStatus::Resolved {
        sheet_id.map(|id| ResolvedRange {
            sheet_ids: vec![id],
            bounds,
        })
    } else {
        None
    };
    RangeSpec::new(key, display, resolution, properties).with_resolved(resolved)
}

fn three_d_range_spec(
    index: &ModelIndex,
    first: &str,
    last: &str,
    bounds: RangeBounds,
) -> RangeSpec {
    let start_meta = index.sheet_meta_by_folded(first);
    let end_meta = index.sheet_meta_by_folded(last);
    let (start_key, start_display) = match start_meta {
        Some(meta) => (meta.name.clone(), meta.name.clone()),
        None => (first.to_lowercase(), first.to_lowercase()),
    };
    let (end_key, end_display) = match end_meta {
        Some(meta) => (meta.name.clone(), meta.name.clone()),
        None => (last.to_lowercase(), last.to_lowercase()),
    };
    let resolved_ids: Option<Vec<SheetId>> = match (start_meta, end_meta) {
        (Some(start), Some(end)) if start.tab_index <= end.tab_index => Some(
            index.sheets[start.tab_index..=end.tab_index]
                .iter()
                .map(|meta| meta.id.clone())
                .collect(),
        ),
        _ => None,
    };
    let resolution = if resolved_ids.is_some() {
        ResolutionStatus::Resolved
    } else {
        ResolutionStatus::Unresolved
    };
    let key = RangeKey::new(
        RangeForm::ThreeD,
        RangeSheetScope::ThreeD {
            start: start_key.clone(),
            end: end_key.clone(),
        },
        Some(bounds),
        None,
    );
    let display = format!("{start_display}:{end_display}!{}", bounds.to_a1());
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "start_sheet", &start_key);
    put_str(&mut properties, "end_sheet", &end_key);
    if let Some(ids) = &resolved_ids {
        if let Some(first_id) = ids.first() {
            put_str(&mut properties, "start_sheet_id", first_id.as_str());
        }
        if let Some(last_id) = ids.last() {
            put_str(&mut properties, "end_sheet_id", last_id.as_str());
        }
        properties.insert(
            "sheet_ids".to_owned(),
            GraphValue::array(
                ids.iter()
                    .map(|id| GraphValue::String(id.as_str().to_owned())),
            ),
        );
    }
    put_bounds_properties(&mut properties, bounds);
    let resolved = resolved_ids.map(|sheet_ids| ResolvedRange { sheet_ids, bounds });
    RangeSpec::new(key, display, resolution, properties).with_resolved(resolved)
}

fn external_range_spec(
    workbook: String,
    sheets: String,
    bounds: Option<RangeBounds>,
    name: Option<String>,
) -> RangeSpec {
    let normalized_name = name.as_ref().map(|name| name.to_lowercase());
    let detail = normalized_name.as_ref().map(|name| format!("name:{name}"));
    let key = RangeKey::new(
        RangeForm::External,
        RangeSheetScope::External {
            workbook: workbook.clone(),
            sheets: sheets.clone(),
        },
        bounds,
        detail,
    );
    let body = match (&normalized_name, bounds) {
        (Some(name), _) => name.clone(),
        (None, Some(bounds)) => bounds.to_a1(),
        (None, None) => String::new(),
    };
    let display = format!("[{workbook}]{sheets}!{body}");
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "workbook", &workbook);
    put_str(&mut properties, "sheets", &sheets);
    if let Some(bounds) = bounds {
        put_bounds_properties(&mut properties, bounds);
    }
    if let Some(name) = &normalized_name {
        put_str(&mut properties, "name", name);
    }
    RangeSpec::new(key, display, ResolutionStatus::External, properties)
        .with_external_target(Some(workbook))
}

fn build_ref_range_spec(
    index: &ModelIndex,
    current: &SheetMeta,
    qualifier: Option<&ReferenceQualifier>,
    bounds: RangeBounds,
) -> RangeSpec {
    match qualifier {
        Some(qualifier) => {
            if let Some(workbook) = qualifier.workbook.as_ref() {
                return external_range_spec(
                    workbook.clone(),
                    sheet_range_text(&qualifier.sheets),
                    Some(bounds),
                    None,
                );
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    if let Some(meta) = index.sheet_meta_by_folded(sheet_name) {
                        single_sheet_range_spec(
                            meta.name.clone(),
                            Some(meta.id.clone()),
                            bounds,
                            ResolutionStatus::Resolved,
                        )
                    } else {
                        single_sheet_range_spec(
                            sheet_name.to_lowercase(),
                            None,
                            bounds,
                            ResolutionStatus::Unresolved,
                        )
                    }
                }
                SheetRange::Range { first, last } => three_d_range_spec(index, first, last, bounds),
            }
        }
        None => single_sheet_range_spec(
            current.name.clone(),
            Some(current.id.clone()),
            bounds,
            ResolutionStatus::Resolved,
        ),
    }
}

fn unresolved_name_spec(
    index: &ModelIndex,
    qualifier: Option<&ReferenceQualifier>,
    current: &SheetMeta,
    name: &str,
) -> RangeSpec {
    let folded = name.to_lowercase();
    match qualifier {
        Some(qualifier) if qualifier.workbook.is_some() => external_range_spec(
            qualifier.workbook.clone().unwrap_or_default(),
            sheet_range_text(&qualifier.sheets),
            None,
            Some(folded),
        ),
        Some(qualifier) => match &qualifier.sheets {
            SheetRange::Single(sheet_name) => {
                let scope_name = index
                    .sheet_meta_by_folded(sheet_name)
                    .map(|meta| meta.name.clone())
                    .unwrap_or_else(|| sheet_name.to_lowercase());
                let key = RangeKey::new(
                    RangeForm::UnresolvedName,
                    RangeSheetScope::Single(scope_name.clone()),
                    None,
                    Some(folded.clone()),
                );
                let display = format!("{scope_name}!{folded}");
                let mut properties = BTreeMap::new();
                put_str(&mut properties, "sheet", &scope_name);
                put_str(&mut properties, "name", &folded);
                RangeSpec::new(key, display, ResolutionStatus::Unresolved, properties)
            }
            SheetRange::Range { first, last } => {
                let start_name = index
                    .sheet_meta_by_folded(first)
                    .map(|meta| meta.name.clone())
                    .unwrap_or_else(|| first.to_lowercase());
                let end_name = index
                    .sheet_meta_by_folded(last)
                    .map(|meta| meta.name.clone())
                    .unwrap_or_else(|| last.to_lowercase());
                let key = RangeKey::new(
                    RangeForm::UnresolvedName,
                    RangeSheetScope::ThreeD {
                        start: start_name.clone(),
                        end: end_name.clone(),
                    },
                    None,
                    Some(folded.clone()),
                );
                let display = format!("{start_name}:{end_name}!{folded}");
                let mut properties = BTreeMap::new();
                put_str(&mut properties, "start_sheet", &start_name);
                put_str(&mut properties, "end_sheet", &end_name);
                put_str(&mut properties, "name", &folded);
                RangeSpec::new(key, display, ResolutionStatus::Unresolved, properties)
            }
        },
        None => {
            let key = RangeKey::new(
                RangeForm::UnresolvedName,
                RangeSheetScope::Single(current.name.clone()),
                None,
                Some(folded.clone()),
            );
            let display = format!("{}!{folded}", current.name);
            let mut properties = BTreeMap::new();
            put_str(&mut properties, "sheet", &current.name);
            put_str(&mut properties, "name", &folded);
            RangeSpec::new(key, display, ResolutionStatus::Unresolved, properties)
        }
    }
}

fn dynamic_spec(function: &str, call: String) -> RangeSpec {
    let key = RangeKey::new(
        RangeForm::Dynamic,
        RangeSheetScope::None,
        None,
        Some(call.clone()),
    );
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "dynamic_function", function);
    put_str(&mut properties, "call", &call);
    let display = call.clone();
    RangeSpec::new(key, display, ResolutionStatus::Dynamic, properties)
}

fn specifier_uses_this_row(specifier: &StructuredSpecifier) -> bool {
    match specifier {
        StructuredSpecifier::ThisRow(_) => true,
        StructuredSpecifier::Compound(items) => items.iter().any(|item| {
            matches!(
                item,
                StructuredCompoundItem::Keyword(StructuredKeyword::ThisRow)
            )
        }),
        StructuredSpecifier::Column(_) | StructuredSpecifier::Keyword(_) => false,
    }
}

fn structured_spec(
    index: &ModelIndex,
    current: &SheetMeta,
    anchor: Option<CellAddr>,
    reference: &StructuredReference,
) -> RangeSpec {
    let table = match reference.table.as_ref() {
        Some(table_name) => index.table_by_name(table_name),
        None => anchor.and_then(|addr| index.table_for_cell(&current.id, addr)),
    };
    let uses_this_row = specifier_uses_this_row(&reference.specifier);
    let anchor_suffix = if uses_this_row {
        format!(
            "@row={}",
            anchor.map_or_else(|| "none".to_owned(), |addr| addr.row().to_string())
        )
    } else {
        String::new()
    };
    let specifier_only = print_structured_reference(&StructuredReference {
        table: None,
        specifier: reference.specifier.clone(),
    });

    match table {
        Some(table) => {
            let sheet_meta = index.sheet_meta(table.sheet());
            let canonical_text = print_structured_reference(&StructuredReference {
                table: Some(table.name().to_owned()),
                specifier: reference.specifier.clone(),
            });
            let key_detail = format!("{canonical_text}{anchor_suffix}");
            let scope_name = sheet_meta
                .map(|meta| meta.name.clone())
                .unwrap_or_else(|| table.sheet().as_str().to_owned());
            let key = RangeKey::new(
                RangeForm::Structured,
                RangeSheetScope::Single(scope_name.clone()),
                None,
                Some(key_detail),
            );
            let resolved_bounds = resolve_structured_bounds(table, &reference.specifier, anchor);
            let resolution = if resolved_bounds.is_ok() && sheet_meta.is_some() {
                ResolutionStatus::Resolved
            } else {
                ResolutionStatus::Unresolved
            };
            let mut properties = BTreeMap::new();
            put_str(&mut properties, "sheet", &scope_name);
            if let Some(meta) = sheet_meta {
                put_str(&mut properties, "sheet_id", meta.id.as_str());
            }
            put_u32_int(&mut properties, "table_id", table.id());
            put_str(&mut properties, "table", table.name());
            put_str(&mut properties, "specifier", &specifier_only);
            put_str(&mut properties, "structured", &canonical_text);
            if uses_this_row {
                match anchor {
                    Some(addr) => put_u32_int(&mut properties, "anchor_row", addr.row()),
                    None => {
                        properties.insert("anchor_row".to_owned(), GraphValue::Null);
                    }
                }
            }
            let mut resolved_range = None;
            match resolved_bounds {
                Ok(bounds) => {
                    if let Some(meta) = sheet_meta {
                        put_bounds_properties(&mut properties, bounds);
                        resolved_range = Some(ResolvedRange {
                            sheet_ids: vec![meta.id.clone()],
                            bounds,
                        });
                    }
                }
                Err(reason) => {
                    put_str(&mut properties, "resolution_reason", reason);
                }
            }
            RangeSpec::new(key, canonical_text, resolution, properties)
                .with_resolved(resolved_range)
                .with_structured_table(Some(ids::table_node_id(&index.workbook_id, table.name())))
        }
        None => {
            let canonical_text = print_structured_reference(reference);
            let key_detail = format!("{canonical_text}{anchor_suffix}");
            let key = RangeKey::new(
                RangeForm::Structured,
                RangeSheetScope::None,
                None,
                Some(key_detail),
            );
            let mut properties = BTreeMap::new();
            if let Some(table_name) = &reference.table {
                put_str(&mut properties, "table", &table_name.to_lowercase());
            }
            put_str(&mut properties, "specifier", &specifier_only);
            put_str(&mut properties, "structured", &canonical_text);
            if uses_this_row {
                match anchor {
                    Some(addr) => put_u32_int(&mut properties, "anchor_row", addr.row()),
                    None => {
                        properties.insert("anchor_row".to_owned(), GraphValue::Null);
                    }
                }
            }
            put_str(&mut properties, "resolution_reason", "table not found");
            RangeSpec::new(
                key,
                canonical_text,
                ResolutionStatus::Unresolved,
                properties,
            )
        }
    }
}

struct TableGeometry<'a> {
    table: &'a Table,
    top: u32,
    bottom: u32,
    left: u32,
    header: u32,
    totals: u32,
}

impl<'a> TableGeometry<'a> {
    fn new(table: &'a Table) -> Result<Self, &'static str> {
        let RangeRef::Cells { start, end } = table.reference() else {
            return Err("table reference is not a cell rectangle");
        };
        Ok(Self {
            table,
            top: start.addr().row(),
            bottom: end.addr().row(),
            left: start.addr().col(),
            header: table.header_row_count(),
            totals: table.totals_row_count(),
        })
    }

    fn right(&self) -> u32 {
        self.left + (self.table.columns().len() as u32).saturating_sub(1)
    }

    fn data_interval(&self) -> Result<(u32, u32), &'static str> {
        let data_start = self
            .top
            .checked_add(self.header)
            .ok_or("table rows overflow")?;
        let data_end = self
            .bottom
            .checked_sub(self.totals)
            .ok_or("table has no data rows")?;
        if data_start > data_end {
            return Err("table has no data rows");
        }
        Ok((data_start, data_end))
    }

    fn keyword_interval(
        &self,
        keyword: StructuredKeyword,
        anchor: Option<CellAddr>,
    ) -> Result<(u32, u32), &'static str> {
        match keyword {
            StructuredKeyword::All => Ok((self.top, self.bottom)),
            StructuredKeyword::Data => self.data_interval(),
            StructuredKeyword::Headers => {
                if self.header > 0 {
                    Ok((self.top, self.top))
                } else {
                    Err("table has no header row")
                }
            }
            StructuredKeyword::Totals => {
                if self.totals > 0 {
                    Ok((self.bottom, self.bottom))
                } else {
                    Err("table has no totals row")
                }
            }
            StructuredKeyword::ThisRow => {
                let Some(anchor) = anchor else {
                    return Err("this-row reference has no formula cell anchor");
                };
                let row = anchor.row();
                if row < self.top || row > self.bottom {
                    return Err("this-row reference anchor is outside table");
                }
                Ok((row, row))
            }
        }
    }

    fn column(&self, name: &str) -> Result<u32, &'static str> {
        let folded = name.to_lowercase();
        let index = self
            .table
            .columns()
            .iter()
            .position(|column| column.name().to_lowercase() == folded)
            .ok_or("unknown structured column")?;
        let offset = u32::try_from(index).map_err(|_| "structured column index overflow")?;
        let col = self
            .left
            .checked_add(offset)
            .ok_or("structured column overflow")?;
        if col > self.right() {
            return Err("structured column is outside table");
        }
        Ok(col)
    }
}

fn merge_intervals(
    mut intervals: Vec<(u32, u32)>,
    error: &'static str,
) -> Result<(u32, u32), &'static str> {
    intervals.sort_unstable();
    let Some(&(first_start, first_end)) = intervals.first() else {
        return Err(error);
    };
    let mut current_start = first_start;
    let mut current_end = first_end;
    for &(start, end) in intervals.iter().skip(1) {
        if start <= current_end.saturating_add(1) {
            current_end = current_end.max(end);
        } else {
            return Err(error);
        }
    }
    if current_start > current_end {
        current_start = current_end;
    }
    Ok((current_start, current_end))
}

fn resolve_structured_bounds(
    table: &Table,
    specifier: &StructuredSpecifier,
    anchor: Option<CellAddr>,
) -> Result<RangeBounds, &'static str> {
    let geometry = TableGeometry::new(table)?;
    let left = geometry.left;
    let right = geometry.right();
    let build = |top: u32,
                 bottom: u32,
                 col_start: u32,
                 col_end: u32|
     -> Result<RangeBounds, &'static str> {
        let top_left =
            CellAddr::new(top, col_start).map_err(|_| "structured bounds outside worksheet")?;
        let bottom_right =
            CellAddr::new(bottom, col_end).map_err(|_| "structured bounds outside worksheet")?;
        Ok(RangeBounds::Cells {
            top_left,
            bottom_right,
        })
    };
    match specifier {
        StructuredSpecifier::Column(column) => {
            let (row_start, row_end) = geometry.data_interval()?;
            let col = geometry.column(&column.name)?;
            build(row_start, row_end, col, col)
        }
        StructuredSpecifier::ThisRow(column) => {
            let Some(anchor) = anchor else {
                return Err("this-row reference has no formula cell anchor");
            };
            let row = anchor.row();
            if row < geometry.top || row > geometry.bottom {
                return Err("this-row reference anchor is outside table");
            }
            let (col_start, col_end) = match column {
                Some(column) => {
                    let col = geometry.column(&column.name)?;
                    (col, col)
                }
                None => (left, right),
            };
            build(row, row, col_start, col_end)
        }
        StructuredSpecifier::Keyword(keyword) => {
            let (row_start, row_end) = geometry.keyword_interval(*keyword, anchor)?;
            build(row_start, row_end, left, right)
        }
        StructuredSpecifier::Compound(items) => {
            let mut row_intervals = Vec::new();
            let mut col_intervals = Vec::new();
            for item in items {
                match item {
                    StructuredCompoundItem::Keyword(keyword) => {
                        row_intervals.push(geometry.keyword_interval(*keyword, anchor)?);
                    }
                    StructuredCompoundItem::Column(column) => {
                        let col = geometry.column(&column.name)?;
                        col_intervals.push((col, col));
                    }
                    StructuredCompoundItem::ColumnRange { start, end } => {
                        let start_col = geometry.column(&start.name)?;
                        let end_col = geometry.column(&end.name)?;
                        if start_col > end_col {
                            return Err("inverted structured column range");
                        }
                        col_intervals.push((start_col, end_col));
                    }
                }
            }
            if row_intervals.is_empty() {
                row_intervals.push(geometry.data_interval()?);
            }
            if col_intervals.is_empty() {
                col_intervals.push((left, right));
            }
            let (row_start, row_end) =
                merge_intervals(row_intervals, "discontiguous structured rows")?;
            let (col_start, col_end) =
                merge_intervals(col_intervals, "discontiguous structured columns")?;
            build(row_start, row_end, col_start, col_end)
        }
    }
}

fn value_kind_and_value(value: &CellValue) -> (&'static str, GraphValue) {
    match value {
        CellValue::Empty => ("empty", GraphValue::Null),
        CellValue::Number(number) if number.is_finite() => ("number", GraphValue::Number(*number)),
        CellValue::Number(_) => ("non_finite", GraphValue::Null),
        CellValue::Text(text) => ("text", GraphValue::String(text.clone())),
        CellValue::Bool(flag) => ("bool", GraphValue::Bool(*flag)),
        CellValue::Error(error) => ("error", GraphValue::String(error.as_str().to_owned())),
    }
}

fn insert_cell_value_properties(
    properties: &mut BTreeMap<String, GraphValue>,
    kind_key: &str,
    value_key: &str,
    value: &CellValue,
) {
    let (kind, graph_value) = value_kind_and_value(value);
    put_str(properties, kind_key, kind);
    properties.insert(value_key.to_owned(), graph_value);
}

fn cell_node_properties(
    sheet: &SheetMeta,
    addr: CellAddr,
    cell: &Cell,
) -> BTreeMap<String, GraphValue> {
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "sheet_id", sheet.id.as_str());
    put_str(&mut properties, "sheet_name", &sheet.name);
    put_str(&mut properties, "address", &addr.to_a1());
    if let Some(style_index) = cell.style_index() {
        put_u32_int(&mut properties, "style_index", style_index);
    }
    if let Some(cm) = cell.metadata_cm() {
        put_u32_int(&mut properties, "metadata_cm", cm);
    }
    if let Some(vm) = cell.metadata_vm() {
        put_u32_int(&mut properties, "metadata_vm", vm);
    }
    match cell.content() {
        CellContent::Value(value) => {
            put_str(&mut properties, "content_kind", "value");
            insert_cell_value_properties(&mut properties, "value_kind", "value", value);
        }
        CellContent::Formula(formula) => {
            put_str(&mut properties, "content_kind", "formula");
            put_str(&mut properties, "formula_raw", formula.raw_text());
            put_str(&mut properties, "formula_kind", formula.kind().name());
            if let Some(cached) = formula.cached_value() {
                insert_cell_value_properties(
                    &mut properties,
                    "cached_value_kind",
                    "cached_value",
                    cached,
                );
            }
            match formula.kind() {
                FormulaKind::Normal => {}
                FormulaKind::Shared {
                    index,
                    master,
                    range,
                } => {
                    put_u32_int(&mut properties, "formula_shared_index", index);
                    if let Some(master) = master {
                        put_str(&mut properties, "formula_shared_master", &master.to_a1());
                    }
                    if let Some(range) = range {
                        put_str(&mut properties, "formula_range", &range.to_string());
                    }
                }
                FormulaKind::Array { range } => {
                    if let Some(range) = range {
                        put_str(&mut properties, "formula_range", &range.to_string());
                    }
                }
                FormulaKind::DataTable {
                    range,
                    two_dimensional,
                    row_input,
                } => {
                    if let Some(range) = range {
                        put_str(&mut properties, "formula_range", &range.to_string());
                    }
                    put_bool(&mut properties, "formula_data_table_2d", two_dimensional);
                    put_bool(&mut properties, "formula_data_table_row_input", row_input);
                }
                FormulaKind::DynamicArray { range } => {
                    if let Some(range) = range {
                        put_str(&mut properties, "formula_range", &range.to_string());
                    }
                }
            }
        }
    }
    properties
}

#[derive(Debug, Clone)]
struct DeclaredExternal {
    node_id: NodeId,
    link_index: u32,
    target_folded: String,
    basename_folded: String,
}

#[derive(Debug)]
struct GraphAssembler {
    workbook_id: WorkbookId,
    workbook_node_id: NodeId,
    nodes: BTreeMap<NodeId, Node>,
    edges: BTreeMap<teburu_core::ids::EdgeId, Edge>,
    diagnostics: BTreeSet<Diagnostic>,
    range_keys: BTreeMap<RangeKey, NodeId>,
    range_membership: BTreeMap<NodeId, ResolvedRange>,
    cells_by_sheet_addr: BTreeMap<SheetId, BTreeMap<CellAddr, NodeId>>,
    declared_externals: Vec<DeclaredExternal>,
    synthetic_externals: BTreeMap<String, NodeId>,
}

fn basename_folded(text: &str) -> String {
    text.rsplit(['/', '\\'])
        .next()
        .unwrap_or(text)
        .to_lowercase()
}

impl GraphAssembler {
    fn new(workbook_id: WorkbookId) -> Self {
        let workbook_node_id = ids::workbook_node_id(&workbook_id);
        Self {
            workbook_id,
            workbook_node_id,
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            diagnostics: BTreeSet::new(),
            range_keys: BTreeMap::new(),
            range_membership: BTreeMap::new(),
            cells_by_sheet_addr: BTreeMap::new(),
            declared_externals: Vec::new(),
            synthetic_externals: BTreeMap::new(),
        }
    }

    fn add_node(&mut self, node: Node) {
        self.nodes.entry(node.id.clone()).or_insert(node);
    }

    fn add_edge(
        &mut self,
        from: NodeId,
        to: NodeId,
        kind: EdgeKind,
        ordinal: u32,
        properties: BTreeMap<String, GraphValue>,
    ) {
        let id = ids::edge_id(&from, &to, kind, ordinal);
        self.edges
            .entry(id.clone())
            .or_insert_with(|| Edge::new(id, from, to, kind, ordinal, properties));
    }

    fn update_node_properties(&mut self, node_id: &NodeId, updates: BTreeMap<String, GraphValue>) {
        if let Some(node) = self.nodes.get_mut(node_id) {
            for (key, value) in updates {
                node.properties.insert(key, value);
            }
        }
    }

    fn add_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.insert(diagnostic);
    }

    fn resolve_external_node(&mut self, qualifier: &str) -> (NodeId, bool) {
        if let Ok(index) = qualifier.trim().parse::<u32>()
            && let Some(declared) = self
                .declared_externals
                .iter()
                .find(|declared| declared.link_index == index)
        {
            return (declared.node_id.clone(), true);
        }
        let folded = qualifier.to_lowercase();
        let base = basename_folded(qualifier);
        if let Some(declared) = self.declared_externals.iter().find(|declared| {
            declared.target_folded == folded
                || declared.basename_folded == folded
                || declared.basename_folded == base
        }) {
            return (declared.node_id.clone(), true);
        }
        if let Some(node_id) = self.synthetic_externals.get(&folded) {
            return (node_id.clone(), false);
        }
        let node_id = ids::undeclared_external_workbook_node_id(&self.workbook_id, qualifier);
        let mut properties = BTreeMap::new();
        put_str(&mut properties, "target", &folded);
        put_bool(&mut properties, "declared", false);
        put_str(&mut properties, "status", "undeclared");
        properties.insert(
            "sheet_names".to_owned(),
            GraphValue::array(Vec::<GraphValue>::new()),
        );
        self.add_node(Node::new(
            node_id.clone(),
            NodeKind::ExternalWorkbook,
            folded.clone(),
            properties,
        ));
        self.add_edge(
            self.workbook_node_id.clone(),
            node_id.clone(),
            EdgeKind::Contains,
            0,
            BTreeMap::new(),
        );
        self.synthetic_externals.insert(folded, node_id.clone());
        (node_id, false)
    }

    fn intern_range(&mut self, spec: RangeSpec) -> (NodeId, String, bool) {
        let node_id = ids::range_node_id(&self.workbook_id, &spec.key);
        let label = spec.label.clone();
        if !self.nodes.contains_key(&node_id) {
            self.range_keys.insert(spec.key.clone(), node_id.clone());
            self.nodes.insert(
                node_id.clone(),
                Node::new(
                    node_id.clone(),
                    NodeKind::Range,
                    spec.label.clone(),
                    spec.properties.clone(),
                ),
            );
            if let Some(resolved) = spec.resolved.clone() {
                self.range_membership.insert(node_id.clone(), resolved);
            }
        }
        if let Some(table_node) = spec.structured_table.clone() {
            self.add_edge(
                node_id.clone(),
                table_node,
                EdgeKind::StructuredTable,
                0,
                BTreeMap::new(),
            );
        }
        let mut external_undeclared = false;
        if let Some(external_target) = spec.external_target.clone() {
            let (external_node, declared) = self.resolve_external_node(&external_target);
            external_undeclared = !declared;
            let mut edge_properties = BTreeMap::new();
            put_bool(&mut edge_properties, "declared", declared);
            self.add_edge(
                node_id.clone(),
                external_node,
                EdgeKind::External,
                0,
                edge_properties,
            );
        }
        (node_id, label, external_undeclared)
    }
}

fn assemble_refs(
    assembler: &mut GraphAssembler,
    source: NodeId,
    edge_kind: EdgeKind,
    refs: Vec<ExtractedRef>,
    location: &DiagnosticLocation,
) {
    for (index, extracted) in refs.into_iter().enumerate() {
        let ordinal = u32::try_from(index).unwrap_or(u32::MAX);
        let (target, label, external_undeclared) = match extracted.target {
            RefTarget::DefinedNameNode(node_id) => (node_id, String::new(), false),
            RefTarget::Range(spec) => {
                let (node_id, label, undeclared) = assembler.intern_range(*spec);
                (node_id, label, undeclared)
            }
        };
        if extracted.resolution == ResolutionStatus::Unresolved {
            assembler.add_diagnostic(
                Diagnostic::warning(
                    "TB-GRAPH-REFERENCE-UNRESOLVED",
                    DiagnosticCategory::Graph,
                    format!(
                        "unresolved {} reference {}",
                        extracted.reference_kind.as_str(),
                        if label.is_empty() {
                            "<unknown>"
                        } else {
                            &label
                        }
                    ),
                    location.clone(),
                )
                .with_note("the reference target was not found in the workbook model"),
            );
        }
        if external_undeclared {
            assembler.add_diagnostic(
                Diagnostic::warning(
                    "TB-GRAPH-EXTERNAL-UNDECLARED",
                    DiagnosticCategory::Graph,
                    format!(
                        "external reference {} does not match a declared workbook external link",
                        if label.is_empty() {
                            "<unknown>"
                        } else {
                            &label
                        }
                    ),
                    location.clone(),
                )
                .with_note("external links are recorded but never followed implicitly"),
            );
        }
        let mut properties = BTreeMap::new();
        put_str(
            &mut properties,
            "reference_kind",
            extracted.reference_kind.as_str(),
        );
        put_str(&mut properties, "marker", extracted.marker.as_str());
        put_str(&mut properties, "resolution", extracted.resolution.as_str());
        if extracted.spill {
            put_bool(&mut properties, "spill", true);
        }
        assembler.add_edge(source.clone(), target, edge_kind, ordinal, properties);
    }
}

fn build_projection(document: &WorkbookDocument) -> GraphBuildResult {
    build_projection_parts(document.workbook(), document.revision())
}

fn build_projection_parts(workbook: &Workbook, revision: Revision) -> GraphBuildResult {
    let index = ModelIndex::new(workbook);
    let mut assembler = GraphAssembler::new(index.workbook_id.clone());

    // 1. Workbook node.
    let calc = workbook.calc_settings();
    let mut workbook_properties = BTreeMap::new();
    put_str(
        &mut workbook_properties,
        "workbook_id",
        workbook.id().as_str(),
    );
    put_str(&mut workbook_properties, "revision", &revision.to_string());
    if let Some(title) = workbook.metadata().title.as_deref() {
        put_str(&mut workbook_properties, "title", title);
    }
    if let Some(creator) = workbook.metadata().creator.as_deref() {
        put_str(&mut workbook_properties, "creator", creator);
    }
    put_str(&mut workbook_properties, "calc_mode", calc.mode().as_str());
    put_bool(&mut workbook_properties, "iterate", calc.iterate());
    put_u32_int(
        &mut workbook_properties,
        "iterate_count",
        calc.iterate_count(),
    );
    if let Ok(number) = GraphValue::number(calc.iterate_delta()) {
        workbook_properties.insert("iterate_delta".to_owned(), number);
    } else {
        workbook_properties.insert("iterate_delta".to_owned(), GraphValue::Null);
    }
    put_bool(
        &mut workbook_properties,
        "full_calc_on_load",
        calc.full_calc_on_load(),
    );
    put_str(
        &mut workbook_properties,
        "date_system",
        if calc.date_system().is_1904() {
            "1904"
        } else {
            "1900"
        },
    );
    put_int(
        &mut workbook_properties,
        "sheet_count",
        i64::try_from(workbook.sheets().len()).unwrap_or(i64::MAX),
    );
    put_int(
        &mut workbook_properties,
        "cell_count",
        i64::try_from(workbook.cell_count()).unwrap_or(i64::MAX),
    );
    put_int(
        &mut workbook_properties,
        "defined_name_count",
        i64::try_from(workbook.defined_names().len()).unwrap_or(i64::MAX),
    );
    put_int(
        &mut workbook_properties,
        "table_count",
        i64::try_from(workbook.tables().len()).unwrap_or(i64::MAX),
    );
    put_int(
        &mut workbook_properties,
        "external_workbook_count",
        i64::try_from(workbook.external_links().len()).unwrap_or(i64::MAX),
    );
    let workbook_label = workbook
        .metadata()
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .map_or_else(|| workbook.id().as_str().to_owned(), str::to_owned);
    assembler.add_node(Node::new(
        assembler.workbook_node_id.clone(),
        NodeKind::Workbook,
        workbook_label,
        workbook_properties,
    ));

    // 2. Sheets, cells, and sheet containment.
    for (tab_index, sheet) in workbook.sheets().iter().enumerate() {
        let Some(meta) = index.sheet_meta(sheet.id()) else {
            continue;
        };
        let sheet_node_id = ids::sheet_node_id(workbook.id(), sheet.id());
        let mut sheet_properties = BTreeMap::new();
        put_str(&mut sheet_properties, "sheet_id", sheet.id().as_str());
        put_str(&mut sheet_properties, "name", sheet.name().as_str());
        put_str(&mut sheet_properties, "kind", sheet.kind().as_str());
        put_str(
            &mut sheet_properties,
            "visibility",
            sheet.visibility().as_str(),
        );
        put_int(
            &mut sheet_properties,
            "tab_index",
            i64::try_from(tab_index).unwrap_or(i64::MAX),
        );
        put_int(
            &mut sheet_properties,
            "cell_count",
            i64::try_from(sheet.cell_count()).unwrap_or(i64::MAX),
        );
        assembler.add_node(Node::new(
            sheet_node_id.clone(),
            NodeKind::Sheet,
            sheet.name().as_str(),
            sheet_properties,
        ));
        let ordinal = u32::try_from(tab_index).unwrap_or(u32::MAX);
        assembler.add_edge(
            assembler.workbook_node_id.clone(),
            sheet_node_id.clone(),
            EdgeKind::Contains,
            ordinal,
            BTreeMap::new(),
        );
        for (addr, cell) in sheet.data().iter() {
            let cell_id = ids::cell_node_id(workbook.id(), sheet.id(), addr);
            let properties = cell_node_properties(meta, addr, cell);
            assembler.add_node(Node::new(
                cell_id.clone(),
                NodeKind::Cell,
                format!("{}!{}", meta.name, addr.to_a1()),
                properties,
            ));
            assembler.add_edge(
                sheet_node_id.clone(),
                cell_id.clone(),
                EdgeKind::Contains,
                0,
                BTreeMap::new(),
            );
            assembler
                .cells_by_sheet_addr
                .entry(sheet.id().clone())
                .or_default()
                .insert(addr, cell_id);
        }
    }

    // 3. Defined names and containment.
    for defined in workbook.defined_names() {
        let node_id = ids::defined_name_node_id(workbook.id(), defined.scope(), defined.name());
        let mut properties = BTreeMap::new();
        put_str(&mut properties, "name", defined.name());
        match defined.scope() {
            DefinedNameScope::Workbook => put_str(&mut properties, "scope", "workbook"),
            DefinedNameScope::Sheet(sheet_id) => {
                put_str(&mut properties, "scope", "sheet");
                put_str(&mut properties, "scope_sheet_id", sheet_id.as_str());
                if let Some(meta) = index.sheet_meta(sheet_id) {
                    put_str(&mut properties, "scope_sheet_name", &meta.name);
                }
            }
        }
        put_bool(&mut properties, "hidden", defined.is_hidden());
        put_bool(&mut properties, "builtin", defined.is_builtin());
        put_str(&mut properties, "refers_to", defined.refers_to());
        if let Some(comment) = defined.comment() {
            put_str(&mut properties, "comment", comment);
        }
        let label = match defined.scope() {
            DefinedNameScope::Workbook => defined.name().to_owned(),
            DefinedNameScope::Sheet(sheet_id) => match index.sheet_meta(sheet_id) {
                Some(meta) => format!("{}!{}", meta.name, defined.name()),
                None => format!("{}!{}", sheet_id.as_str(), defined.name()),
            },
        };
        assembler.add_node(Node::new(
            node_id.clone(),
            NodeKind::DefinedName,
            label,
            properties,
        ));
        let parent = match defined.scope() {
            DefinedNameScope::Workbook => assembler.workbook_node_id.clone(),
            DefinedNameScope::Sheet(sheet_id) => ids::sheet_node_id(workbook.id(), sheet_id),
        };
        assembler.add_edge(parent, node_id, EdgeKind::Contains, 0, BTreeMap::new());
    }

    // 4. Tables, table columns, and containment.
    for table in workbook.tables() {
        let Some(sheet_meta) = index.sheet_meta(table.sheet()) else {
            continue;
        };
        let table_node_id = ids::table_node_id(workbook.id(), table.name());
        let mut table_properties = BTreeMap::new();
        put_u32_int(&mut table_properties, "table_id", table.id());
        put_str(&mut table_properties, "name", table.name());
        put_str(&mut table_properties, "sheet_id", table.sheet().as_str());
        put_str(&mut table_properties, "sheet_name", &sheet_meta.name);
        put_str(
            &mut table_properties,
            "range",
            &table.reference().to_string(),
        );
        put_u32_int(
            &mut table_properties,
            "header_row_count",
            table.header_row_count(),
        );
        put_u32_int(
            &mut table_properties,
            "totals_row_count",
            table.totals_row_count(),
        );
        put_int(
            &mut table_properties,
            "column_count",
            i64::try_from(table.columns().len()).unwrap_or(i64::MAX),
        );
        put_bool(
            &mut table_properties,
            "has_header_row",
            table.has_header_row(),
        );
        put_bool(
            &mut table_properties,
            "has_totals_row",
            table.has_totals_row(),
        );
        assembler.add_node(Node::new(
            table_node_id.clone(),
            NodeKind::Table,
            table.name(),
            table_properties,
        ));
        let sheet_node_id = ids::sheet_node_id(workbook.id(), table.sheet());
        assembler.add_edge(
            sheet_node_id,
            table_node_id.clone(),
            EdgeKind::Contains,
            0,
            BTreeMap::new(),
        );
        for (column_index, column) in table.columns().iter().enumerate() {
            let column_node_id =
                ids::table_column_node_id(workbook.id(), table.name(), column.name());
            let mut column_properties = BTreeMap::new();
            put_u32_int(&mut column_properties, "table_id", table.id());
            put_str(&mut column_properties, "table_name", table.name());
            put_u32_int(&mut column_properties, "column_id", column.id());
            put_str(&mut column_properties, "name", column.name());
            put_int(
                &mut column_properties,
                "column_index",
                i64::try_from(column_index).unwrap_or(i64::MAX),
            );
            put_bool(
                &mut column_properties,
                "has_calculated_formula",
                column.calculated_column_formula().is_some(),
            );
            if let Some(formula) = column.calculated_column_formula() {
                put_str(
                    &mut column_properties,
                    "calculated_column_formula",
                    formula.raw_text(),
                );
                put_str(
                    &mut column_properties,
                    "calculated_column_formula_kind",
                    formula.kind().name(),
                );
            }
            if let Some(function) = column.totals_row_function() {
                put_str(&mut column_properties, "totals_row_function", function);
            }
            if let Some(label) = column.totals_row_label() {
                put_str(&mut column_properties, "totals_row_label", label);
            }
            assembler.add_node(Node::new(
                column_node_id.clone(),
                NodeKind::TableColumn,
                format!("{}[{}]", table.name(), column.name()),
                column_properties,
            ));
            let ordinal = u32::try_from(column_index).unwrap_or(u32::MAX);
            assembler.add_edge(
                table_node_id.clone(),
                column_node_id,
                EdgeKind::Contains,
                ordinal,
                BTreeMap::new(),
            );
        }
    }

    // 5. Declared external workbooks and containment.
    for link in workbook.external_links() {
        let node_id = ids::declared_external_workbook_node_id(
            workbook.id(),
            link.index(),
            link.book().target(),
        );
        let mut properties = BTreeMap::new();
        put_str(&mut properties, "target", link.book().target());
        put_u32_int(&mut properties, "index", link.index());
        if let Some(relationship_id) = link.book().relationship_id() {
            put_str(&mut properties, "relationship_id", relationship_id);
        }
        if let Some(mode) = link.book().target_mode() {
            put_str(&mut properties, "target_mode", mode.as_str());
        }
        properties.insert(
            "sheet_names".to_owned(),
            GraphValue::array(
                link.book()
                    .sheet_names()
                    .iter()
                    .map(|name| GraphValue::String(name.clone())),
            ),
        );
        put_bool(&mut properties, "declared", true);
        put_str(&mut properties, "status", "declared");
        assembler.add_node(Node::new(
            node_id.clone(),
            NodeKind::ExternalWorkbook,
            link.book().target(),
            properties,
        ));
        assembler.add_edge(
            assembler.workbook_node_id.clone(),
            node_id.clone(),
            EdgeKind::Contains,
            0,
            BTreeMap::new(),
        );
        assembler.declared_externals.push(DeclaredExternal {
            node_id,
            link_index: link.index(),
            target_folded: link.book().target().to_lowercase(),
            basename_folded: basename_folded(link.book().target()),
        });
    }

    // 6. Table and column region range links.
    for table in workbook.tables() {
        let Some(sheet_meta) = index.sheet_meta(table.sheet()) else {
            continue;
        };
        let table_node_id = ids::table_node_id(workbook.id(), table.name());
        let RangeRef::Cells { start, end } = table.reference() else {
            continue;
        };
        let bounds = RangeBounds::cells(start.addr(), end.addr());
        let spec = single_sheet_range_spec(
            sheet_meta.name.clone(),
            Some(sheet_meta.id.clone()),
            bounds,
            ResolutionStatus::Resolved,
        );
        let (region_node, _, _) = assembler.intern_range(spec);
        assembler.add_edge(
            table_node_id,
            region_node,
            EdgeKind::TableRegion,
            0,
            BTreeMap::new(),
        );
        let top = start.addr().row();
        let bottom = end.addr().row();
        let left = start.addr().col();
        for (column_index, column) in table.columns().iter().enumerate() {
            let offset = u32::try_from(column_index).unwrap_or(u32::MAX);
            let col = left.saturating_add(offset);
            let Ok(column_addr) = CellAddr::new(top, col) else {
                continue;
            };
            let Ok(bottom_addr) = CellAddr::new(bottom, col) else {
                continue;
            };
            let column_bounds = RangeBounds::cells(column_addr, bottom_addr);
            let spec = single_sheet_range_spec(
                sheet_meta.name.clone(),
                Some(sheet_meta.id.clone()),
                column_bounds,
                ResolutionStatus::Resolved,
            );
            let (column_range_node, _, _) = assembler.intern_range(spec);
            let column_node_id =
                ids::table_column_node_id(workbook.id(), table.name(), column.name());
            assembler.add_edge(
                column_node_id,
                column_range_node,
                EdgeKind::ColumnRegion,
                0,
                BTreeMap::new(),
            );
        }
    }

    // 7. Defined name `defines` edges.
    for defined in workbook.defined_names() {
        let node_id = ids::defined_name_node_id(workbook.id(), defined.scope(), defined.name());
        let context_sheet = match defined.scope() {
            DefinedNameScope::Sheet(sheet_id) => index.sheet_meta(sheet_id),
            DefinedNameScope::Workbook => index.sheets.first(),
        };
        let Some(context_sheet) = context_sheet else {
            continue;
        };
        let location = DiagnosticLocation::sheet(context_sheet.name.as_str());
        match parse_formula(defined.refers_to()) {
            Ok(formula) => {
                let extraction = RefWalker::extract(&index, context_sheet, None, &formula);
                let reference_count = extraction.refs.len();
                let has_dynamic = !extraction.dynamic_functions.is_empty();
                let has_volatile = !extraction.volatile_functions.is_empty();
                let dynamic_functions = extraction.dynamic_functions.clone();
                let volatile_functions = extraction.volatile_functions.clone();
                assemble_refs(
                    &mut assembler,
                    node_id.clone(),
                    EdgeKind::Defines,
                    extraction.refs,
                    &location,
                );
                let mut updates = BTreeMap::new();
                put_str(
                    &mut updates,
                    "refers_to_status",
                    if reference_count > 0 {
                        "reference"
                    } else {
                        "constant"
                    },
                );
                put_int(
                    &mut updates,
                    "defines_count",
                    i64::try_from(reference_count).unwrap_or(i64::MAX),
                );
                put_bool(&mut updates, "has_dynamic_reference", has_dynamic);
                put_bool(&mut updates, "has_volatile_reference", has_volatile);
                if !dynamic_functions.is_empty() {
                    updates.insert(
                        "dynamic_functions".to_owned(),
                        GraphValue::array(dynamic_functions.into_iter().map(GraphValue::String)),
                    );
                }
                if !volatile_functions.is_empty() {
                    updates.insert(
                        "volatile_functions".to_owned(),
                        GraphValue::array(volatile_functions.into_iter().map(GraphValue::String)),
                    );
                }
                assembler.update_node_properties(&node_id, updates);
            }
            Err(error) => {
                let mut updates = BTreeMap::new();
                put_str(&mut updates, "refers_to_status", "opaque");
                put_int(&mut updates, "defines_count", 0);
                put_bool(&mut updates, "has_dynamic_reference", false);
                put_bool(&mut updates, "has_volatile_reference", false);
                put_str(&mut updates, "refers_to_parse_error", &error.to_string());
                put_str(&mut updates, "refers_to_parse_error_code", error.code());
                assembler.update_node_properties(&node_id, updates);
                assembler.add_diagnostic(
                    Diagnostic::warning(
                        "TB-GRAPH-NAME-OPAQUE",
                        DiagnosticCategory::Graph,
                        format!(
                            "defined name {:?} refers_to could not be parsed: {error}",
                            defined.name()
                        ),
                        location,
                    )
                    .with_note("the raw refers_to text is preserved on the defined name node"),
                );
            }
        }
    }

    // 8. Formula cell references and metadata.
    for sheet in workbook.sheets() {
        let Some(sheet_meta) = index.sheet_meta(sheet.id()) else {
            continue;
        };
        for (addr, cell) in sheet.data().iter() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            let cell_node_id = ids::cell_node_id(workbook.id(), sheet.id(), addr);
            let location = DiagnosticLocation::sheet_cell(sheet_meta.name.as_str(), addr);
            match parse_formula(formula.raw_text()) {
                Ok(parsed) => {
                    let extraction = RefWalker::extract(&index, sheet_meta, Some(addr), &parsed);
                    let reference_count = extraction.refs.len();
                    let dynamic_functions = extraction.dynamic_functions.clone();
                    let volatile_functions = extraction.volatile_functions.clone();
                    let has_dynamic = !dynamic_functions.is_empty();
                    let has_volatile = !volatile_functions.is_empty();
                    assemble_refs(
                        &mut assembler,
                        cell_node_id.clone(),
                        EdgeKind::References,
                        extraction.refs,
                        &location,
                    );
                    let mut updates = BTreeMap::new();
                    put_str(&mut updates, "formula_parse_status", "parsed");
                    put_bool(&mut updates, "formula_opaque", false);
                    put_bool(&mut updates, "formula_dynamic", has_dynamic);
                    put_bool(&mut updates, "formula_volatile", has_volatile);
                    put_int(
                        &mut updates,
                        "formula_reference_count",
                        i64::try_from(reference_count).unwrap_or(i64::MAX),
                    );
                    if !dynamic_functions.is_empty() {
                        updates.insert(
                            "dynamic_functions".to_owned(),
                            GraphValue::array(
                                dynamic_functions.into_iter().map(GraphValue::String),
                            ),
                        );
                    }
                    if !volatile_functions.is_empty() {
                        updates.insert(
                            "volatile_functions".to_owned(),
                            GraphValue::array(
                                volatile_functions.into_iter().map(GraphValue::String),
                            ),
                        );
                    }
                    assembler.update_node_properties(&cell_node_id, updates);
                }
                Err(error) => {
                    let parse_status = if formula.is_empty_text() {
                        "empty"
                    } else {
                        "unparseable"
                    };
                    let mut updates = BTreeMap::new();
                    put_str(&mut updates, "formula_parse_status", parse_status);
                    put_bool(&mut updates, "formula_opaque", true);
                    put_bool(&mut updates, "formula_dynamic", false);
                    put_bool(&mut updates, "formula_volatile", false);
                    put_int(&mut updates, "formula_reference_count", 0);
                    put_str(&mut updates, "formula_parse_error", &error.to_string());
                    put_str(&mut updates, "formula_parse_error_code", error.code());
                    assembler.update_node_properties(&cell_node_id, updates);
                    assembler.add_diagnostic(
                        Diagnostic::warning(
                            "TB-GRAPH-FORMULA-OPAQUE",
                            DiagnosticCategory::Graph,
                            format!(
                                "formula text on {} could not be parsed to static references: {error}",
                                location
                            ),
                            location,
                        )
                        .with_note("the raw formula text is preserved on the cell node"),
                    );
                }
            }
        }
    }

    let GraphAssembler {
        nodes,
        edges,
        diagnostics,
        range_keys,
        range_membership,
        cells_by_sheet_addr,
        ..
    } = assembler;
    let graph = WorkbookGraph::from_assembled(
        nodes.into_values().collect(),
        edges.into_values().collect(),
        range_keys,
        range_membership,
        cells_by_sheet_addr,
    );
    GraphBuildResult {
        graph,
        diagnostics: diagnostics.into_iter().collect(),
    }
}

// ---------------------------------------------------------------------------
// Calc-aware computation overlay merge
// ---------------------------------------------------------------------------

fn property_is_true(properties: &BTreeMap<String, GraphValue>, key: &str) -> bool {
    matches!(properties.get(key), Some(GraphValue::Bool(true)))
}

impl GraphAssembler {
    /// Reconstructs an assembler from an existing graph after removing all
    /// overlay-added nodes/edges and `calc_*` properties.
    fn from_overlay_stripped(graph: &WorkbookGraph, workbook: &Workbook) -> Self {
        let mut assembler = GraphAssembler::new(workbook.id().clone());
        let mut removed_nodes: BTreeSet<NodeId> = BTreeSet::new();
        for node in &graph.nodes {
            if property_is_true(&node.properties, CALC_OVERLAY_PROPERTY) {
                removed_nodes.insert(node.id.clone());
                continue;
            }
            let mut node = node.clone();
            node.properties
                .retain(|key, _| key == "calc_mode" || !key.starts_with(CALC_PROPERTY_PREFIX));
            assembler.nodes.insert(node.id.clone(), node);
        }
        for edge in &graph.edges {
            if removed_nodes.contains(&edge.from)
                || removed_nodes.contains(&edge.to)
                || property_is_true(&edge.properties, CALC_OVERLAY_PROPERTY)
            {
                continue;
            }
            assembler.edges.insert(edge.id.clone(), edge.clone());
        }
        // Recompute base formula reference counts after overlay dynamic edges
        // were removed.
        let mut reference_counts: BTreeMap<NodeId, i64> = BTreeMap::new();
        for edge in assembler.edges.values() {
            if edge.kind == EdgeKind::References
                && !property_is_true(&edge.properties, CALC_OVERLAY_PROPERTY)
            {
                *reference_counts.entry(edge.from.clone()).or_insert(0) += 1;
            }
        }
        for (source, count) in reference_counts {
            if let Some(node) = assembler.nodes.get_mut(&source) {
                node.properties
                    .insert("formula_reference_count".to_owned(), GraphValue::Int(count));
            }
        }
        assembler.range_keys = graph
            .range_keys
            .iter()
            .filter(|(_, node_id)| !removed_nodes.contains(*node_id))
            .map(|(key, node_id)| (key.clone(), node_id.clone()))
            .collect();
        assembler.range_membership = graph
            .range_membership
            .iter()
            .filter(|(node_id, _)| !removed_nodes.contains(*node_id))
            .map(|(node_id, resolved)| (node_id.clone(), resolved.clone()))
            .collect();
        assembler.cells_by_sheet_addr = graph
            .cells_by_sheet_addr
            .iter()
            .map(|(sheet_id, cells)| {
                let filtered = cells
                    .iter()
                    .filter(|(_, node_id)| !removed_nodes.contains(*node_id))
                    .map(|(addr, node_id)| (*addr, node_id.clone()))
                    .collect::<BTreeMap<_, _>>();
                (sheet_id.clone(), filtered)
            })
            .collect();
        // Declared external index is not needed by the overlay, but keep
        // assembler invariants tidy for any future intern_range external use.
        assembler
    }
}

fn mark_overlay_node_if_new(assembler: &mut GraphAssembler, node_id: &NodeId, existed: bool) {
    if !existed && let Some(node) = assembler.nodes.get_mut(node_id) {
        node.properties
            .insert(CALC_OVERLAY_PROPERTY.to_owned(), GraphValue::Bool(true));
    }
}

fn graph_value_for_scalar(value: &ScalarComputationValue) -> GraphValue {
    match value {
        ScalarComputationValue::Empty => GraphValue::Null,
        ScalarComputationValue::Number(number) => {
            GraphValue::number(*number).unwrap_or(GraphValue::Null)
        }
        ScalarComputationValue::Text(text) => GraphValue::String(text.clone()),
        ScalarComputationValue::Bool(flag) => GraphValue::Bool(*flag),
        ScalarComputationValue::Error(error) => GraphValue::String(error.as_str().to_owned()),
    }
}

fn put_scalar_value_properties(
    properties: &mut BTreeMap<String, GraphValue>,
    kind_key: &str,
    value_key: &str,
    value: Option<&ScalarComputationValue>,
) {
    match value {
        Some(value) => {
            put_str(properties, kind_key, value.kind_str());
            properties.insert(value_key.to_owned(), graph_value_for_scalar(value));
        }
        None => {
            put_str(properties, kind_key, "empty");
            properties.insert(value_key.to_owned(), GraphValue::Null);
        }
    }
}

fn cell_overlay_properties(
    state: &CellComputationState,
    overlay: &GraphComputationOverlay,
) -> BTreeMap<String, GraphValue> {
    let mut properties = BTreeMap::new();
    put_bool(&mut properties, "calc_authored", state.authored);
    put_bool(&mut properties, "calc_computed", state.computed);
    put_bool(&mut properties, "calc_dirty", state.dirty);
    let provenance = match (state.authored, state.computed) {
        (true, true) => "authored_and_computed",
        (true, false) => "authored",
        (false, true) => "computed",
        (false, false) => "none",
    };
    put_str(&mut properties, "calc_provenance", provenance);
    put_int(
        &mut properties,
        "calc_revision",
        i64::try_from(overlay.calculation_revision).unwrap_or(i64::MAX),
    );
    put_int(
        &mut properties,
        "calc_epoch",
        i64::try_from(overlay.calculation_epoch).unwrap_or(i64::MAX),
    );
    properties.insert(
        "calc_flags".to_owned(),
        GraphValue::array(
            state
                .flags
                .iter()
                .map(|flag| GraphValue::String(flag.as_str().to_owned())),
        ),
    );
    if let Some(value) = &state.computed_value {
        put_str(
            &mut properties,
            "calc_computed_value_kind",
            value.kind_str(),
        );
        properties.insert(
            "calc_computed_value".to_owned(),
            graph_value_for_scalar(value),
        );
    }
    for (key, list) in [
        ("calc_dynamic_functions", &state.dynamic_functions),
        ("calc_volatile_functions", &state.volatile_functions),
        ("calc_capability_functions", &state.capability_functions),
        ("calc_host_functions", &state.host_functions),
    ] {
        if !list.is_empty() {
            properties.insert(
                key.to_owned(),
                GraphValue::array(list.iter().cloned().map(GraphValue::String)),
            );
        }
    }
    if state.unresolved_references > 0 {
        put_int(
            &mut properties,
            "calc_unresolved_references",
            i64::try_from(state.unresolved_references).unwrap_or(i64::MAX),
        );
    }
    if let Some((owner_sheet_id, owner_addr)) = &state.spill_owner {
        put_str(
            &mut properties,
            "calc_spill_owner_sheet_id",
            owner_sheet_id.as_str(),
        );
        put_str(
            &mut properties,
            "calc_spill_owner_address",
            &owner_addr.to_a1(),
        );
    }
    if let Some(anchor) = &state.spill_anchor {
        put_str(
            &mut properties,
            "calc_spill_bounds",
            &RangeBounds::from_range_ref(anchor.bounds).to_a1(),
        );
        put_u32_int(&mut properties, "calc_spill_rows", anchor.rows);
        put_u32_int(&mut properties, "calc_spill_cols", anchor.cols);
        put_str(&mut properties, "calc_spill_status", &anchor.status);
        put_int(
            &mut properties,
            "calc_spill_child_count",
            i64::try_from(anchor.child_count).unwrap_or(i64::MAX),
        );
        if let Some(obstructed) = anchor.obstructed_by {
            put_str(
                &mut properties,
                "calc_spill_obstructed_by",
                &obstructed.to_a1(),
            );
        }
    }
    properties
}

fn apply_computation_overlay_to_assembler(
    assembler: &mut GraphAssembler,
    workbook: &Workbook,
    overlay: &GraphComputationOverlay,
) {
    // Workbook-level calculation state properties.
    if let Some(workbook_node) = assembler.nodes.get_mut(&assembler.workbook_node_id) {
        put_int(
            &mut workbook_node.properties,
            "calc_revision",
            i64::try_from(overlay.calculation_revision).unwrap_or(i64::MAX),
        );
        put_int(
            &mut workbook_node.properties,
            "calc_epoch",
            i64::try_from(overlay.calculation_epoch).unwrap_or(i64::MAX),
        );
        put_bool(&mut workbook_node.properties, "calc_dirty", overlay.dirty);
        put_bool(
            &mut workbook_node.properties,
            "calc_values_persisted",
            overlay.computed_values_persisted,
        );
        put_int(&mut workbook_node.properties, "calc_overlay_version", 1);
    }

    // Apply per-cell state to existing stored cells.
    for (key, state) in &overlay.cells {
        let cell_id = ids::cell_node_id(workbook.id(), &key.0, key.1);
        if assembler.nodes.contains_key(&cell_id) {
            let updates = cell_overlay_properties(state, overlay);
            assembler.update_node_properties(&cell_id, updates);
        }
    }

    // Spill relationships: anchor -> spill range (ordinal 0), anchor -> child
    // synthetic computed cells (ordinal 1 + row-major child index).
    for spill in &overlay.spills {
        let Some(sheet) = workbook.sheet(&spill.sheet_id) else {
            continue;
        };
        let sheet_name = sheet.name().as_str().to_owned();
        let anchor_id = ids::cell_node_id(workbook.id(), &spill.sheet_id, spill.anchor);
        if !assembler.nodes.contains_key(&anchor_id) {
            continue;
        }
        let bounds = RangeBounds::from_range_ref(spill.bounds);
        let spec = single_sheet_range_spec(
            sheet_name.clone(),
            Some(spill.sheet_id.clone()),
            bounds,
            ResolutionStatus::Resolved,
        );
        let range_id = ids::range_node_id(&assembler.workbook_id, &spec.key);
        let existed = assembler.nodes.contains_key(&range_id);
        let (range_node, _, _) = assembler.intern_range(spec);
        mark_overlay_node_if_new(assembler, &range_node, existed);
        let mut edge_props = BTreeMap::new();
        put_str(&mut edge_props, "spill_role", "range");
        put_str(&mut edge_props, "spill_status", &spill.status);
        put_str(&mut edge_props, "sheet_id", spill.sheet_id.as_str());
        put_str(&mut edge_props, "sheet_name", &sheet_name);
        put_str(&mut edge_props, "anchor", &spill.anchor.to_a1());
        put_str(&mut edge_props, "bounds", &bounds.to_a1());
        put_u32_int(&mut edge_props, "rows", spill.rows);
        put_u32_int(&mut edge_props, "cols", spill.cols);
        put_int(
            &mut edge_props,
            "child_count",
            i64::try_from(spill.children.len()).unwrap_or(i64::MAX),
        );
        if let Some(obstructed) = spill.obstructed_by {
            put_str(&mut edge_props, "obstructed_by", &obstructed.to_a1());
        }
        put_bool(&mut edge_props, CALC_OVERLAY_PROPERTY, true);
        assembler.add_edge(
            anchor_id.clone(),
            range_node,
            EdgeKind::Spill,
            0,
            edge_props,
        );

        let sheet_node_id = ids::sheet_node_id(workbook.id(), &spill.sheet_id);
        for (index, child) in spill.children.iter().enumerate() {
            let child_id = ids::cell_node_id(workbook.id(), &spill.sheet_id, child.address);
            let existed = assembler.nodes.contains_key(&child_id);
            if !existed {
                let mut properties = BTreeMap::new();
                put_str(&mut properties, "sheet_id", spill.sheet_id.as_str());
                put_str(&mut properties, "sheet_name", &sheet_name);
                put_str(&mut properties, "address", &child.address.to_a1());
                put_str(&mut properties, "content_kind", "value");
                let value = child.value.clone().or_else(|| {
                    overlay
                        .cells
                        .get(&(spill.sheet_id.clone(), child.address))
                        .and_then(|state| state.computed_value.clone())
                });
                put_scalar_value_properties(&mut properties, "value_kind", "value", value.as_ref());
                put_bool(&mut properties, CALC_OVERLAY_PROPERTY, true);
                assembler.add_node(Node::new(
                    child_id.clone(),
                    NodeKind::Cell,
                    format!("{sheet_name}!{}", child.address.to_a1()),
                    properties,
                ));
                let mut contains_props = BTreeMap::new();
                put_bool(&mut contains_props, CALC_OVERLAY_PROPERTY, true);
                assembler.add_edge(
                    sheet_node_id.clone(),
                    child_id.clone(),
                    EdgeKind::Contains,
                    0,
                    contains_props,
                );
                assembler
                    .cells_by_sheet_addr
                    .entry(spill.sheet_id.clone())
                    .or_default()
                    .insert(child.address, child_id.clone());
            }
            let mut state = overlay
                .cells
                .get(&(spill.sheet_id.clone(), child.address))
                .cloned()
                .unwrap_or_default();
            if state.computed_value.is_none() {
                state.computed_value = child.value.clone();
            }
            state.authored = false;
            state.computed = true;
            state.dirty = overlay.dirty;
            state.spill_owner = Some((spill.sheet_id.clone(), spill.anchor));
            state.flags.insert(ComputationFlag::SpillChild);
            state.normalize();
            let updates = cell_overlay_properties(&state, overlay);
            assembler.update_node_properties(&child_id, updates);
            let mut child_props = BTreeMap::new();
            put_str(&mut child_props, "spill_role", "child");
            put_str(&mut child_props, "spill_status", &spill.status);
            put_str(&mut child_props, "spill_owner", &spill.anchor.to_a1());
            put_u32_int(
                &mut child_props,
                "row_offset",
                child.address.row().saturating_sub(spill.anchor.row()),
            );
            put_u32_int(
                &mut child_props,
                "col_offset",
                child.address.col().saturating_sub(spill.anchor.col()),
            );
            put_int(
                &mut child_props,
                "child_index",
                i64::try_from(index).unwrap_or(i64::MAX),
            );
            put_bool(&mut child_props, CALC_OVERLAY_PROPERTY, true);
            let ordinal = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
            assembler.add_edge(
                anchor_id.clone(),
                child_id,
                EdgeKind::Spill,
                ordinal,
                child_props,
            );
        }
    }

    // Resolved dynamic dependency edges.
    let mut by_source: BTreeMap<OverlayCellKey, Vec<&DynamicDependencyOverlay>> = BTreeMap::new();
    for edge in &overlay.dynamic_edges {
        by_source
            .entry((edge.dependent_sheet_id.clone(), edge.dependent_address))
            .or_default()
            .push(edge);
    }
    for (source_key, mut edges) in by_source {
        let source_id = ids::cell_node_id(workbook.id(), &source_key.0, source_key.1);
        if !assembler.nodes.contains_key(&source_id) {
            continue;
        }
        edges.sort_by(|left, right| {
            (
                &left.function,
                &left.target_sheet_id,
                left.target_sheet_name.as_str(),
                left.bounds.to_string(),
            )
                .cmp(&(
                    &right.function,
                    &right.target_sheet_id,
                    right.target_sheet_name.as_str(),
                    right.bounds.to_string(),
                ))
        });
        edges.dedup_by(|left, right| {
            left.function == right.function
                && left.target_sheet_id == right.target_sheet_id
                && left.bounds == right.bounds
        });
        let base_count = assembler
            .edges
            .values()
            .filter(|edge| {
                edge.from == source_id
                    && edge.kind == EdgeKind::References
                    && !property_is_true(&edge.properties, CALC_OVERLAY_PROPERTY)
            })
            .count();
        for (index, dependency) in edges.iter().enumerate() {
            let bounds = RangeBounds::from_range_ref(dependency.bounds);
            let spec = single_sheet_range_spec(
                dependency.target_sheet_name.clone(),
                Some(dependency.target_sheet_id.clone()),
                bounds,
                ResolutionStatus::Resolved,
            );
            let range_id = ids::range_node_id(&assembler.workbook_id, &spec.key);
            let existed = assembler.nodes.contains_key(&range_id);
            let (range_node, _, _) = assembler.intern_range(spec);
            mark_overlay_node_if_new(assembler, &range_node, existed);
            let reference_kind = if bounds.is_single_cell() {
                ReferenceKind::Cell
            } else {
                ReferenceKind::Range
            };
            let mut properties = BTreeMap::new();
            put_str(&mut properties, "reference_kind", reference_kind.as_str());
            put_str(&mut properties, "marker", ReferenceMarker::Dynamic.as_str());
            put_str(
                &mut properties,
                "resolution",
                ResolutionStatus::Resolved.as_str(),
            );
            put_str(&mut properties, "dynamic_function", &dependency.function);
            put_bool(&mut properties, "resolved_by_evaluation", true);
            put_bool(&mut properties, CALC_OVERLAY_PROPERTY, true);
            let ordinal = u32::try_from(base_count.saturating_add(index)).unwrap_or(u32::MAX);
            assembler.add_edge(
                source_id.clone(),
                range_node,
                EdgeKind::References,
                ordinal,
                properties,
            );
        }
        let mut updates = BTreeMap::new();
        put_int(
            &mut updates,
            "formula_reference_count",
            i64::try_from(base_count.saturating_add(edges.len())).unwrap_or(i64::MAX),
        );
        put_int(
            &mut updates,
            "calc_dynamic_reference_count",
            i64::try_from(edges.len()).unwrap_or(i64::MAX),
        );
        assembler.update_node_properties(&source_id, updates);
    }
}
