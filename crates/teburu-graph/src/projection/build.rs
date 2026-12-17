//! Assemble structural records first, then project each cell and its references.
#[cfg(not(target_arch = "wasm32"))]
pub(super) mod parallel;

use super::{
    BTreeMap, CellAddr, DeclaredExternal, DefinedNameScope, Diagnostic, DiagnosticCategory,
    DiagnosticLocation, EdgeKind, GraphAssembler, GraphBuildResult, GraphValue, ModelIndex, Node,
    NodeKind, RangeBounds, RangeRef, RefWalker, ResolutionStatus, Revision, Workbook,
    WorkbookGraph, assemble_refs, basename_folded, cell_node_properties, ids, parse_formula,
    put_bool, put_int, put_str, put_u32_int, single_sheet_range_spec,
};
use super::{Edge, NodeId, SheetMeta};
use teburu_core::sheet::{Formula, Sheet};

pub(super) fn build_projection_parts(workbook: &Workbook, revision: Revision) -> GraphBuildResult {
    if let Some(graph) = WorkbookGraph::try_compact(workbook, revision) {
        return GraphBuildResult {
            graph,
            diagnostics: Vec::new(),
        };
    }
    let (records, diagnostics) = expand(workbook, revision, false);
    GraphBuildResult {
        graph: WorkbookGraph::expanded(records),
        diagnostics,
    }
}

// A point range may be shared with a cell formula. Defer that case
// and any diagnostics to the full interning and projection path.
pub(crate) fn name_counts(workbook: &Workbook) -> Option<(usize, usize)> {
    if workbook.defined_names().is_empty() {
        return Some((0, 0));
    }
    let index = ModelIndex::new(workbook);
    let mut names = GraphAssembler::new(index.workbook_id.clone());
    names.add_names(workbook, &index);
    names.add_name_edges(workbook, &index);
    if !names.diagnostics.is_empty()
        || names
            .range_keys
            .keys()
            .any(|key| key.form == crate::model::RangeForm::Cell)
    {
        return None;
    }
    Some((names.nodes.len(), names.edges.len()))
}

pub(super) fn header(
    workbook: &Workbook,
    revision: Revision,
    index: &ModelIndex,
) -> GraphAssembler {
    let mut assembler = GraphAssembler::new(index.workbook_id.clone());

    assembler.add_workbook(workbook, revision);
    assembler.add_sheets(workbook);
    assembler.add_names(workbook, index);
    assembler.add_tables(workbook, index);
    assembler.add_external_links(workbook);
    assembler.add_table_regions(workbook, index);
    assembler.add_name_edges(workbook, index);
    assembler
}

pub(crate) fn expand(
    workbook: &Workbook,
    revision: Revision,
    _compact: bool,
) -> (crate::graph::Records, Vec<Diagnostic>) {
    let index = ModelIndex::new(workbook);
    let mut assembler = header(workbook, revision, &index);
    let mut batch = Cells::new(usize::try_from(workbook.cell_count()).unwrap_or_default());
    for sheet in workbook.sheets() {
        let Some(meta) = index.sheet_meta(sheet.id()) else {
            continue;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if _compact && parallel::project(&mut assembler, &mut batch, sheet, meta, &index) {
            continue;
        }
        let mut cells = Vec::with_capacity(sheet.cell_count());
        if let Some(range) = sheet.data().used_range() {
            batch.project(&mut assembler, sheet, meta, &index, range, &mut cells);
        }
        assembler
            .cells_by_sheet_addr
            .insert(sheet.id().clone(), cells.into_iter().collect());
    }
    let Cells {
        nodes: mut cell_nodes,
        edges: mut contains,
    } = batch;

    let GraphAssembler {
        nodes,
        edges,
        diagnostics,
        range_keys,
        range_membership,
        cells_by_sheet_addr,
        ..
    } = assembler;
    cell_nodes.reserve_exact(nodes.len());
    contains.reserve_exact(edges.len());
    cell_nodes.extend(nodes.into_values());
    contains.extend(edges.into_values());
    sort_projection(&mut cell_nodes, &mut contains);
    let graph = crate::graph::Records::from_assembled(
        cell_nodes,
        contains,
        range_keys,
        range_membership,
        cells_by_sheet_addr,
    );
    (graph, diagnostics.into_iter().collect())
}

fn sort_projection(nodes: &mut [Node], edges: &mut [Edge]) {
    #[cfg(not(target_arch = "wasm32"))]
    if nodes.len() >= 16384
        && std::thread::scope(|scope| {
            let Ok(_worker) = std::thread::Builder::new()
                .spawn_scoped(scope, || sort_records(edges, |e| e.id.as_str()))
            else {
                return false;
            };
            sort_records(nodes, |n| n.id.as_str());
            true
        })
    {
        return;
    }
    sort_records(nodes, |n| n.id.as_str());
    sort_records(edges, |e| e.id.as_str());
}

// Cache the first eight hexadecimal digits on large native projections.
// This keeps the sort keys contiguous and avoids moving whole records for
// each comparison. Equal prefixes still require the complete ID comparison.
fn sort_records<T>(records: &mut [T], id: impl Fn(&T) -> &str) {
    #[cfg(not(target_arch = "wasm32"))]
    if records.len() >= 4096 {
        let prefix = |record: &T| {
            let mut key = [0; 8];
            if let Some(bytes) = id(record).as_bytes().get(3..11) {
                key.copy_from_slice(bytes);
            }
            u64::from_be_bytes(key)
        };
        records.sort_by_cached_key(prefix);
        for group in records.chunk_by_mut(|a, b| prefix(a) == prefix(b)) {
            if group.len() > 1 {
                group.sort_unstable_by(|a, b| id(a).cmp(id(b)));
            }
        }
        return;
    }
    records.sort_unstable_by(|a, b| id(a).cmp(id(b)));
}

impl GraphAssembler {
    fn add_workbook(&mut self, workbook: &Workbook, revision: Revision) {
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
        self.add_node(Node::new(
            self.workbook_node_id.clone(),
            NodeKind::Workbook,
            workbook_label,
            workbook_properties,
        ));
    }

    fn add_sheets(&mut self, workbook: &Workbook) {
        for (tab_index, sheet) in workbook.sheets().iter().enumerate() {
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
            self.add_node(Node::new(
                sheet_node_id.clone(),
                NodeKind::Sheet,
                sheet.name().as_str(),
                sheet_properties,
            ));
            let ordinal = u32::try_from(tab_index).unwrap_or(u32::MAX);
            self.add_edge(
                self.workbook_node_id.clone(),
                sheet_node_id.clone(),
                EdgeKind::Contains,
                ordinal,
                BTreeMap::new(),
            );
        }
    }

    fn add_names(&mut self, workbook: &Workbook, index: &ModelIndex) {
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
            self.add_node(Node::new(
                node_id.clone(),
                NodeKind::DefinedName,
                label,
                properties,
            ));
            let parent = match defined.scope() {
                DefinedNameScope::Workbook => self.workbook_node_id.clone(),
                DefinedNameScope::Sheet(sheet_id) => ids::sheet_node_id(workbook.id(), sheet_id),
            };
            self.add_edge(parent, node_id, EdgeKind::Contains, 0, BTreeMap::new());
        }
    }

    fn add_tables(&mut self, workbook: &Workbook, index: &ModelIndex) {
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
            self.add_node(Node::new(
                table_node_id.clone(),
                NodeKind::Table,
                table.name(),
                table_properties,
            ));
            let sheet_node_id = ids::sheet_node_id(workbook.id(), table.sheet());
            self.add_edge(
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
                self.add_node(Node::new(
                    column_node_id.clone(),
                    NodeKind::TableColumn,
                    format!("{}[{}]", table.name(), column.name()),
                    column_properties,
                ));
                let ordinal = u32::try_from(column_index).unwrap_or(u32::MAX);
                self.add_edge(
                    table_node_id.clone(),
                    column_node_id,
                    EdgeKind::Contains,
                    ordinal,
                    BTreeMap::new(),
                );
            }
        }
    }

    fn add_external_links(&mut self, workbook: &Workbook) {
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
            self.add_node(Node::new(
                node_id.clone(),
                NodeKind::ExternalWorkbook,
                link.book().target(),
                properties,
            ));
            self.add_edge(
                self.workbook_node_id.clone(),
                node_id.clone(),
                EdgeKind::Contains,
                0,
                BTreeMap::new(),
            );
            self.declared_externals.push(DeclaredExternal {
                node_id,
                link_index: link.index(),
                target_folded: link.book().target().to_lowercase(),
                basename_folded: basename_folded(link.book().target()),
            });
        }
    }

    fn add_table_regions(&mut self, workbook: &Workbook, index: &ModelIndex) {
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
                &sheet_meta.name,
                Some(sheet_meta.id.clone()),
                bounds,
                ResolutionStatus::Resolved,
            );
            let (region_node, _, _) = self.intern_range(&spec);
            self.add_edge(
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
                    &sheet_meta.name,
                    Some(sheet_meta.id.clone()),
                    column_bounds,
                    ResolutionStatus::Resolved,
                );
                let (column_range_node, _, _) = self.intern_range(&spec);
                let column_node_id =
                    ids::table_column_node_id(workbook.id(), table.name(), column.name());
                self.add_edge(
                    column_node_id,
                    column_range_node,
                    EdgeKind::ColumnRegion,
                    0,
                    BTreeMap::new(),
                );
            }
        }
    }

    fn add_name_edges(&mut self, workbook: &Workbook, index: &ModelIndex) {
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
                    let extraction = RefWalker::extract(index, context_sheet, None, &formula);
                    let reference_count = extraction.refs.len();
                    let has_dynamic = !extraction.dynamic_functions.is_empty();
                    let has_volatile = !extraction.volatile_functions.is_empty();
                    let dynamic_functions = extraction.dynamic_functions;
                    let volatile_functions = extraction.volatile_functions;
                    assemble_refs(
                        self,
                        &node_id,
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
                    self.update_node_properties(&node_id, updates);
                }
                Err(error) => {
                    let mut updates = BTreeMap::new();
                    put_str(&mut updates, "refers_to_status", "opaque");
                    put_int(&mut updates, "defines_count", 0);
                    put_bool(&mut updates, "has_dynamic_reference", false);
                    put_bool(&mut updates, "has_volatile_reference", false);
                    put_str(&mut updates, "refers_to_parse_error", &error.to_string());
                    put_str(&mut updates, "refers_to_parse_error_code", error.code());
                    self.update_node_properties(&node_id, updates);
                    self.add_diagnostic(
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
    }

    fn add_formula_references(
        &mut self,
        index: &ModelIndex,
        sheet_meta: &SheetMeta,
        addr: CellAddr,
        formula: &Formula,
        node: &mut Node,
    ) {
        let location = DiagnosticLocation::sheet_cell(sheet_meta.name.as_str(), addr);
        match parse_formula(formula.raw_text()) {
            Ok(parsed) => {
                let extraction = RefWalker::extract(index, sheet_meta, Some(addr), &parsed);
                let reference_count = extraction.refs.len();
                let dynamic_functions = extraction.dynamic_functions;
                let volatile_functions = extraction.volatile_functions;
                let has_dynamic = !dynamic_functions.is_empty();
                let has_volatile = !volatile_functions.is_empty();
                assemble_refs(
                    self,
                    &node.id,
                    EdgeKind::References,
                    extraction.refs,
                    &location,
                );
                let updates = &mut node.properties;
                put_str(updates, "formula_parse_status", "parsed");
                put_bool(updates, "formula_opaque", false);
                put_bool(updates, "formula_dynamic", has_dynamic);
                put_bool(updates, "formula_volatile", has_volatile);
                put_int(
                    updates,
                    "formula_reference_count",
                    i64::try_from(reference_count).unwrap_or(i64::MAX),
                );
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
            }
            Err(error) => {
                let parse_status = if formula.is_empty_text() {
                    "empty"
                } else {
                    "unparseable"
                };
                let updates = &mut node.properties;
                put_str(updates, "formula_parse_status", parse_status);
                put_bool(updates, "formula_opaque", true);
                put_bool(updates, "formula_dynamic", false);
                put_bool(updates, "formula_volatile", false);
                put_int(updates, "formula_reference_count", 0);
                put_str(updates, "formula_parse_error", &error.to_string());
                put_str(updates, "formula_parse_error_code", error.code());

                self.add_diagnostic(
                    Diagnostic::warning(
                        "TB-GRAPH-FORMULA-OPAQUE",
                        DiagnosticCategory::Graph,
                        format!(
                            "formula text on {location} could not be parsed to static references: {error}"
                        ),
                        location,
                    )
                    .with_note("the raw formula text is preserved on the cell node"),
                );
            }
        }
    }
}

struct Cells {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

impl Cells {
    fn new(capacity: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(capacity),
            edges: Vec::with_capacity(capacity),
        }
    }

    fn project(
        &mut self,
        assembler: &mut GraphAssembler,
        sheet: &Sheet,
        meta: &SheetMeta,
        index: &ModelIndex,
        range: RangeRef,
        addresses: &mut Vec<(CellAddr, NodeId)>,
    ) {
        let sheet_id = ids::sheet_node_id(&index.workbook_id, sheet.id());
        for (addr, cell) in sheet.data().iter_range_compact(range) {
            let address = addr.to_a1();
            let id = ids::cell_id_at(&index.workbook_id, sheet.id(), &address);
            let mut node = Node::new(
                id.clone(),
                NodeKind::Cell,
                format!("{}!{address}", meta.name),
                cell_node_properties(meta, address, &cell),
            );
            if let Some(formula) = cell.formula() {
                assembler.add_formula_references(index, meta, addr, formula, &mut node);
            }
            self.nodes.push(node);
            let kind = EdgeKind::Contains;
            let edge_id = ids::edge_id(&sheet_id, &id, kind, 0);
            self.edges.push(Edge::new(
                edge_id,
                sheet_id.clone(),
                id.clone(),
                kind,
                0,
                BTreeMap::new(),
            ));
            addresses.push((addr, id));
        }
    }
}
