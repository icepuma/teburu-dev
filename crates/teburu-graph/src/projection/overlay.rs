use super::{
    BTreeMap, BTreeSet, CALC_OVERLAY_PROPERTY, CALC_PROPERTY_PREFIX, CellComputationState,
    ComputationFlag, DynamicDependencyOverlay, EdgeKind, GraphAssembler, GraphComputationOverlay,
    GraphValue, Node, NodeId, NodeKind, OverlayCellKey, RangeBounds, ReferenceKind,
    ReferenceMarker, ResolutionStatus, ScalarComputationValue, Workbook, WorkbookGraph, ids,
    put_bool, put_int, put_str, put_u32_int, single_sheet_range_spec,
};
use crate::Text;

fn property_is_true(properties: &crate::Properties, key: &str) -> bool {
    matches!(properties.get(key), Some(GraphValue::Bool(true)))
}

impl GraphAssembler {
    /// Reconstructs an assembler from an existing graph after removing all
    /// overlay-added nodes/edges and `calc_*` properties.
    pub(super) fn from_overlay_stripped(graph: &WorkbookGraph, workbook: &Workbook) -> Self {
        let graph = graph.records();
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
                node.properties.insert(
                    Text::from_static("formula_reference_count"),
                    GraphValue::Int(count),
                );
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
        node.properties.insert(
            Text::from_static(CALC_OVERLAY_PROPERTY),
            GraphValue::Bool(true),
        );
    }
}

fn graph_value_for_scalar(value: &ScalarComputationValue) -> GraphValue {
    match value {
        ScalarComputationValue::Empty => GraphValue::Null,
        ScalarComputationValue::Number(number) => {
            GraphValue::number(*number).unwrap_or(GraphValue::Null)
        }
        ScalarComputationValue::Text(text) => GraphValue::String(text.as_str().into()),
        ScalarComputationValue::Bool(flag) => GraphValue::Bool(*flag),
        ScalarComputationValue::Error(error) => GraphValue::String(error.as_str().into()),
    }
}

fn put_scalar_value_properties(
    properties: &mut crate::Properties,
    kind_key: &'static str,
    value_key: &'static str,
    value: Option<&ScalarComputationValue>,
) {
    if let Some(value) = value {
        put_str(properties, kind_key, value.kind_str());
        properties.insert(Text::from_static(value_key), graph_value_for_scalar(value));
    } else {
        put_str(properties, kind_key, "empty");
        properties.insert(Text::from_static(value_key), GraphValue::Null);
    }
}

fn cell_overlay_properties(
    state: &CellComputationState,
    overlay: &GraphComputationOverlay,
) -> crate::Properties {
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
        Text::from_static("calc_flags"),
        GraphValue::array(
            state
                .flags
                .iter()
                .map(|flag| GraphValue::String(flag.as_str().into())),
        ),
    );
    if let Some(value) = &state.computed_value {
        put_str(
            &mut properties,
            "calc_computed_value_kind",
            value.kind_str(),
        );
        properties.insert(
            Text::from_static("calc_computed_value"),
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
                Text::from_static(key),
                GraphValue::array(list.iter().cloned().map(GraphValue::from)),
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
            owner_sheet_id.to_text().as_str(),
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

pub(super) fn apply_computation_overlay_to_assembler(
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
            &sheet_name,
            Some((spill.sheet_id.clone(), spill.sheet_id.to_string().into())),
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
        put_str(
            &mut edge_props,
            "sheet_id",
            spill.sheet_id.to_text().as_str(),
        );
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
                put_str(
                    &mut properties,
                    "sheet_id",
                    spill.sheet_id.to_text().as_str(),
                );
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
    let base_reference_counts = if by_source.is_empty() {
        BTreeMap::new()
    } else {
        let mut counts: BTreeMap<NodeId, usize> = BTreeMap::new();
        for edge in assembler.edges.values() {
            if edge.kind == EdgeKind::References
                && !property_is_true(&edge.properties, CALC_OVERLAY_PROPERTY)
            {
                *counts.entry(edge.from.clone()).or_insert(0) += 1;
            }
        }
        counts
    };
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
        let base_count = base_reference_counts.get(&source_id).copied().unwrap_or(0);
        for (index, dependency) in edges.iter().enumerate() {
            let bounds = RangeBounds::from_range_ref(dependency.bounds);
            let spec = single_sheet_range_spec(
                &dependency.target_sheet_name,
                Some((
                    dependency.target_sheet_id.clone(),
                    dependency.target_sheet_id.to_string().into(),
                )),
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
