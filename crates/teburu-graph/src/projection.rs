//! Deterministic projection from a [`WorkbookDocument`] plus parsed formula
//! ASTs into a [`WorkbookGraph`].
//!
//! The projection performs no I/O, never panics on malformed formula text or
//! unusual workbook models, and records opaque/unparseable formulas,
//! unresolved references, and undeclared external links as deterministic
//! diagnostics and node/edge properties.

mod build;
mod overlay;
mod packed;
pub use packed::{PackedEdgeRef, PackedGraph, PackedNodeRef};
mod ranges;
mod structured;
mod walker;

use crate::Text;
use build::build_projection_parts;
pub(crate) use build::{expand_with_refs, name_counts};
use overlay::apply_computation_overlay_to_assembler;
use ranges::{
    build_ref_range_spec, dynamic_spec, external_range_spec, single_sheet_range_spec,
    unresolved_name_spec,
};
use structured::structured_spec;

use std::collections::btree_map::Entry;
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
        let cells_by_sheet_addr = cells_by_sheet_addr
            .into_iter()
            .map(|(sheet_id, cells)| (sheet_id, cells.into_iter().collect()))
            .collect();
        WorkbookGraph::expanded(crate::graph::Records::from_assembled(
            nodes.into_values().collect(),
            edges.into_values().collect(),
            range_keys,
            range_membership,
            cells_by_sheet_addr,
        ))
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
    // Every record of the sheet shares these two.
    id_text: Text,
    name: Text,
    tab_index: usize,
}

impl SheetMeta {
    // The sheet ID and its shared text form.
    fn id_pair(&self) -> (SheetId, Text) {
        (self.id.clone(), self.id_text.clone())
    }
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
                id_text: sheet.id().to_text().as_str().into(),
                name: sheet.name().as_str().into(),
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
    label: Text,
    resolution: ResolutionStatus,
    properties: crate::Properties,
    resolved: Option<ResolvedRange>,
    structured_table: Option<NodeId>,
    external_target: Option<String>,
}

impl RangeSpec {
    fn new(
        key: RangeKey,
        display: impl Into<Text>,
        resolution: ResolutionStatus,
        mut properties: crate::Properties,
    ) -> Self {
        let display = display.into();
        put_text(
            &mut properties,
            "form",
            Text::from_static(key.form.as_str()),
        );
        put_text(&mut properties, "range_key", key.canonical_string().into());
        put_text(&mut properties, "display", display.clone());
        put_text(
            &mut properties,
            "resolution",
            Text::from_static(resolution.as_str()),
        );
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

fn put_str(properties: &mut crate::Properties, key: &'static str, value: &str) {
    put_text(properties, key, value.into());
}

// A value that is a constant, or that many records share.
fn put_text(properties: &mut crate::Properties, key: &'static str, value: Text) {
    properties.insert(Text::from_static(key), GraphValue::String(value));
}

fn put_bool(properties: &mut crate::Properties, key: &'static str, value: bool) {
    properties.insert(Text::from_static(key), GraphValue::Bool(value));
}

fn put_int(properties: &mut crate::Properties, key: &'static str, value: i64) {
    properties.insert(Text::from_static(key), GraphValue::Int(value));
}

fn put_u32_int(properties: &mut crate::Properties, key: &'static str, value: u32) {
    put_int(properties, key, i64::from(value));
}

fn put_bounds_properties(properties: &mut crate::Properties, bounds: RangeBounds) {
    if bounds.is_single_cell() {
        let addr = Text::from_cell_addr(bounds.top_left());
        put_text(properties, "bounds", addr.clone());
        put_text(properties, "top_left", addr.clone());
        put_text(properties, "bottom_right", addr);
        put_u32_int(properties, "row_count", 1);
        put_u32_int(properties, "col_count", 1);
        put_int(properties, "cell_count", 1);
        return;
    }
    put_text(properties, "bounds", Text::from_display(bounds));
    put_text(
        properties,
        "top_left",
        Text::from_cell_addr(bounds.top_left()),
    );
    put_text(
        properties,
        "bottom_right",
        Text::from_cell_addr(bounds.bottom_right()),
    );
    put_u32_int(properties, "row_count", bounds.row_count());
    put_u32_int(properties, "col_count", bounds.col_count());
    put_int(
        properties,
        "cell_count",
        i64::try_from(bounds.cell_count()).unwrap_or(i64::MAX),
    );
}

struct TableGeometry<'a> {
    table: &'a Table,
    top: u32,
    bottom: u32,
    left: u32,
    header: u32,
    totals: u32,
}

fn value_kind_and_value(value: &CellValue) -> (&'static str, GraphValue) {
    match value {
        CellValue::Empty => ("empty", GraphValue::Null),
        CellValue::Number(number) if number.is_finite() => ("number", GraphValue::Number(*number)),
        CellValue::Number(_) => ("non_finite", GraphValue::Null),
        CellValue::Text(text) => ("text", GraphValue::String(text.as_str().into())),
        CellValue::Bool(flag) => ("bool", GraphValue::Bool(*flag)),
        CellValue::Error(error) => ("error", GraphValue::String(error.as_str().into())),
    }
}

fn insert_cell_value_properties(
    properties: &mut crate::Properties,
    kind_key: &'static str,
    value_key: &'static str,
    value: &CellValue,
) {
    let (kind, graph_value) = value_kind_and_value(value);
    put_text(properties, kind_key, Text::from_static(kind));
    properties.insert(Text::from_static(value_key), graph_value);
}

fn cell_node_properties(sheet: &SheetMeta, address: Text, cell: &Cell) -> crate::Properties {
    if cell.style_index().is_none()
        && cell.metadata_cm().is_none()
        && cell.metadata_vm().is_none()
        && let CellContent::Value(value) = cell.content()
    {
        let (kind, graph_value) = value_kind_and_value(value);
        return BTreeMap::from([
            (Text::from_static("address"), GraphValue::String(address)),
            (
                Text::from_static("content_kind"),
                GraphValue::String(Text::from_static("value")),
            ),
            (
                Text::from_static("sheet_id"),
                GraphValue::String(sheet.id_text.clone()),
            ),
            (
                Text::from_static("sheet_name"),
                GraphValue::String(sheet.name.clone()),
            ),
            (Text::from_static("value"), graph_value),
            (
                Text::from_static("value_kind"),
                GraphValue::String(Text::from_static(kind)),
            ),
        ]);
    }
    let mut properties = BTreeMap::new();
    put_text(&mut properties, "sheet_id", sheet.id_text.clone());
    put_text(&mut properties, "sheet_name", sheet.name.clone());
    put_text(&mut properties, "address", address);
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
            put_text(&mut properties, "content_kind", Text::from_static("value"));
            insert_cell_value_properties(&mut properties, "value_kind", "value", value);
        }
        CellContent::Formula(formula) => {
            put_text(
                &mut properties,
                "content_kind",
                Text::from_static("formula"),
            );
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
                FormulaKind::Array { range } | FormulaKind::DynamicArray { range } => {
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
    // The ID scope of the sheet whose single-cell ranges were interned last.
    points: Option<(RangeSheetScope, ids::Structural)>,
    // Cached structural edge scope for `references` edges sharing a 16-byte source prefix.
    references: Option<([u8; 16], ids::Structural)>,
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
            points: None,
            references: None,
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
        properties: crate::Properties,
    ) {
        let id = if kind == EdgeKind::References {
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&from.digest()[..16]);
            let scope = match self.references {
                Some((cached, scope)) if cached == prefix => scope,
                _ => {
                    let scope = ids::Structural::references(from.digest());
                    self.references = Some((prefix, scope));
                    scope
                }
            };
            teburu_core::ids::EdgeId::from_digest(scope.edge(from.digest(), ordinal))
        } else {
            ids::edge_id(&from, &to, kind, ordinal)
        };
        match self.edges.entry(id.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(Edge::new(id, from, to, kind, ordinal, properties));
            }
            // A `references` ID has no target. Ordinals must be unique per
            // source.
            Entry::Occupied(slot) => debug_assert_eq!(slot.get().to, to, "two edges share one ID"),
        }
    }

    fn update_node_properties(&mut self, node_id: &NodeId, updates: crate::Properties) {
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
            Text::from_static("sheet_names"),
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

    fn range_node_id(&mut self, key: &RangeKey) -> NodeId {
        let Some(address) = ids::point(key) else {
            return ids::range_node_id(&self.workbook_id, key);
        };
        // Single-cell ranges of one sheet share a scope. Hash it once.
        let points = match &self.points {
            Some((scope, points)) if *scope == key.sheet_scope => *points,
            _ => {
                let scope = key.sheet_scope.canonical_string();
                let points = ids::Structural::points(&self.workbook_id, &scope);
                self.points = Some((key.sheet_scope.clone(), points));
                points
            }
        };
        NodeId::from_digest(points.at(address))
    }

    fn intern_range(&mut self, spec: RangeSpec) -> (NodeId, Text, bool) {
        let node_id = self.range_node_id(&spec.key);
        let label = spec.label;
        if let Entry::Vacant(slot) = self.nodes.entry(node_id.clone()) {
            slot.insert(Node::new(
                node_id.clone(),
                NodeKind::Range,
                label.clone(),
                spec.properties,
            ));
            self.range_keys.insert(spec.key, node_id.clone());
            if let Some(resolved) = spec.resolved {
                self.range_membership.insert(node_id.clone(), resolved);
            }
        }
        if let Some(table_node) = spec.structured_table {
            self.add_edge(
                node_id.clone(),
                table_node,
                EdgeKind::StructuredTable,
                0,
                BTreeMap::new(),
            );
        }
        let mut external_undeclared = false;
        if let Some(external_target) = spec.external_target {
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
    source: &NodeId,
    edge_kind: EdgeKind,
    refs: Vec<ExtractedRef>,
    location: &DiagnosticLocation,
) {
    for (index, extracted) in refs.into_iter().enumerate() {
        let ordinal = u32::try_from(index).unwrap_or(u32::MAX);
        let (target, label, external_undeclared) = match extracted.target {
            RefTarget::DefinedNameNode(node_id) => (node_id, Text::default(), false),
            RefTarget::Range(spec) => assembler.intern_range(*spec),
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
        for (key, value) in [
            ("reference_kind", extracted.reference_kind.as_str()),
            ("marker", extracted.marker.as_str()),
            ("resolution", extracted.resolution.as_str()),
        ] {
            put_text(&mut properties, key, Text::from_static(value));
        }
        if extracted.spill {
            put_bool(&mut properties, "spill", true);
        }
        assembler.add_edge(source.clone(), target, edge_kind, ordinal, properties);
    }
}

fn build_projection(document: &WorkbookDocument) -> GraphBuildResult {
    build_projection_parts(document.workbook(), document.revision())
}
