//! Graph invariant validation.
//!
//! [`validate_graph`] checks the structural invariants of a node/edge table
//! pair: unique node and edge IDs, deterministic ascending ID order, existing
//! edge endpoints, finite/typed property values, and the required schema
//! properties for each node/edge kind.

use std::collections::BTreeSet;
use std::fmt;

use teburu_core::ids::{EdgeId, NodeId};

use crate::model::{Edge, EdgeKind, Node, NodeKind};
use crate::value::GraphValue;

/// A single graph invariant violation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GraphInvariantError {
    /// Two nodes share the same ID.
    DuplicateNodeId {
        /// Duplicated node identifier.
        id: NodeId,
    },
    /// Two edges share the same ID.
    DuplicateEdgeId {
        /// Duplicated edge identifier.
        id: EdgeId,
    },
    /// Node IDs are not in strictly ascending deterministic order.
    NodesNotSorted {
        /// Index of the first out-of-order node.
        index: usize,
    },
    /// Edge IDs are not in strictly ascending deterministic order.
    EdgesNotSorted {
        /// Index of the first out-of-order edge.
        index: usize,
    },
    /// An edge endpoint does not refer to any node in the graph.
    MissingEdgeEndpoint {
        /// Edge containing the dangling endpoint.
        edge: EdgeId,
        /// Missing node identifier.
        missing: NodeId,
    },
    /// A property value violates the [`GraphValue`] invariants (for example a
    /// non-finite number).
    InvalidPropertyValue {
        /// Stable description of the owning node/edge (`node nd_...` / `edge ed_...`).
        owner: String,
        /// Property key.
        property: String,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// A required schema property is missing from a node or edge.
    MissingRequiredProperty {
        /// Stable description of the owning node/edge.
        owner: String,
        /// Missing property key.
        property: &'static str,
    },
    /// A required schema property has the wrong [`GraphValue`] type.
    PropertyTypeMismatch {
        /// Stable description of the owning node/edge.
        owner: String,
        /// Property key with the wrong type.
        property: &'static str,
        /// Expected schema type name.
        expected: &'static str,
    },
}

impl fmt::Display for GraphInvariantError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateNodeId { id } => write!(formatter, "duplicate node id {id}"),
            Self::DuplicateEdgeId { id } => write!(formatter, "duplicate edge id {id}"),
            Self::NodesNotSorted { index } => {
                write!(formatter, "nodes are not sorted by id at index {index}")
            }
            Self::EdgesNotSorted { index } => {
                write!(formatter, "edges are not sorted by id at index {index}")
            }
            Self::MissingEdgeEndpoint { edge, missing } => {
                write!(formatter, "edge {edge} endpoint {missing} does not exist")
            }
            Self::InvalidPropertyValue {
                owner,
                property,
                reason,
            } => write!(
                formatter,
                "invalid property {property:?} on {owner}: {reason}"
            ),
            Self::MissingRequiredProperty { owner, property } => {
                write!(
                    formatter,
                    "missing required property {property:?} on {owner}"
                )
            }
            Self::PropertyTypeMismatch {
                owner,
                property,
                expected,
            } => write!(
                formatter,
                "property {property:?} on {owner} must be of type {expected}"
            ),
        }
    }
}

impl std::error::Error for GraphInvariantError {}

fn owner_node(id: &NodeId) -> String {
    format!("node {id}")
}

fn owner_edge(id: &EdgeId) -> String {
    format!("edge {id}")
}

fn check_value(
    owner: &str,
    property: &str,
    value: &GraphValue,
    errors: &mut Vec<GraphInvariantError>,
) {
    if !value.is_valid() {
        errors.push(GraphInvariantError::InvalidPropertyValue {
            owner: owner.to_owned(),
            property: property.to_owned(),
            reason: "graph property values must be typed values with finite numbers",
        });
    }
}

fn require_string(
    owner: &str,
    properties: &std::collections::BTreeMap<String, GraphValue>,
    key: &'static str,
    errors: &mut Vec<GraphInvariantError>,
) {
    match properties.get(key) {
        Some(GraphValue::String(_)) => {}
        Some(_) => errors.push(GraphInvariantError::PropertyTypeMismatch {
            owner: owner.to_owned(),
            property: key,
            expected: "string",
        }),
        None => errors.push(GraphInvariantError::MissingRequiredProperty {
            owner: owner.to_owned(),
            property: key,
        }),
    }
}

fn require_int(
    owner: &str,
    properties: &std::collections::BTreeMap<String, GraphValue>,
    key: &'static str,
    errors: &mut Vec<GraphInvariantError>,
) {
    match properties.get(key) {
        Some(GraphValue::Int(_)) => {}
        Some(_) => errors.push(GraphInvariantError::PropertyTypeMismatch {
            owner: owner.to_owned(),
            property: key,
            expected: "integer",
        }),
        None => errors.push(GraphInvariantError::MissingRequiredProperty {
            owner: owner.to_owned(),
            property: key,
        }),
    }
}

fn require_bool(
    owner: &str,
    properties: &std::collections::BTreeMap<String, GraphValue>,
    key: &'static str,
    errors: &mut Vec<GraphInvariantError>,
) {
    match properties.get(key) {
        Some(GraphValue::Bool(_)) => {}
        Some(_) => errors.push(GraphInvariantError::PropertyTypeMismatch {
            owner: owner.to_owned(),
            property: key,
            expected: "boolean",
        }),
        None => errors.push(GraphInvariantError::MissingRequiredProperty {
            owner: owner.to_owned(),
            property: key,
        }),
    }
}

fn require_present(
    owner: &str,
    properties: &std::collections::BTreeMap<String, GraphValue>,
    key: &'static str,
    errors: &mut Vec<GraphInvariantError>,
) {
    if !properties.contains_key(key) {
        errors.push(GraphInvariantError::MissingRequiredProperty {
            owner: owner.to_owned(),
            property: key,
        });
    }
}

fn require_number_or_null(
    owner: &str,
    properties: &std::collections::BTreeMap<String, GraphValue>,
    key: &'static str,
    errors: &mut Vec<GraphInvariantError>,
) {
    match properties.get(key) {
        Some(GraphValue::Number(_) | GraphValue::Null) => {}
        Some(_) => errors.push(GraphInvariantError::PropertyTypeMismatch {
            owner: owner.to_owned(),
            property: key,
            expected: "number or null",
        }),
        None => errors.push(GraphInvariantError::MissingRequiredProperty {
            owner: owner.to_owned(),
            property: key,
        }),
    }
}

fn validate_node_schema(node: &Node, errors: &mut Vec<GraphInvariantError>) {
    let owner = owner_node(&node.id);
    for (key, value) in &node.properties {
        check_value(&owner, key, value, errors);
    }
    match node.kind {
        NodeKind::Workbook => {
            for key in ["workbook_id", "revision", "calc_mode", "date_system"] {
                require_string(&owner, &node.properties, key, errors);
            }
            for key in ["iterate", "full_calc_on_load"] {
                require_bool(&owner, &node.properties, key, errors);
            }
            for key in [
                "iterate_count",
                "sheet_count",
                "cell_count",
                "defined_name_count",
                "table_count",
                "external_workbook_count",
            ] {
                require_int(&owner, &node.properties, key, errors);
            }
            require_number_or_null(&owner, &node.properties, "iterate_delta", errors);
        }
        NodeKind::Sheet => {
            for key in ["sheet_id", "name", "kind", "visibility"] {
                require_string(&owner, &node.properties, key, errors);
            }
            require_int(&owner, &node.properties, "tab_index", errors);
            require_int(&owner, &node.properties, "cell_count", errors);
        }
        NodeKind::Cell => {
            for key in ["sheet_id", "sheet_name", "address", "content_kind"] {
                require_string(&owner, &node.properties, key, errors);
            }
            match node.properties.get("content_kind") {
                Some(GraphValue::String(kind)) if kind == "value" => {
                    require_string(&owner, &node.properties, "value_kind", errors);
                    require_present(&owner, &node.properties, "value", errors);
                }
                Some(GraphValue::String(kind)) if kind == "formula" => {
                    for key in ["formula_raw", "formula_kind", "formula_parse_status"] {
                        require_string(&owner, &node.properties, key, errors);
                    }
                    for key in ["formula_opaque", "formula_dynamic", "formula_volatile"] {
                        require_bool(&owner, &node.properties, key, errors);
                    }
                    require_int(&owner, &node.properties, "formula_reference_count", errors);
                    if node.properties.get("formula_parse_status")
                        != Some(&GraphValue::String("parsed".to_owned()))
                    {
                        require_string(&owner, &node.properties, "formula_parse_error", errors);
                        require_string(
                            &owner,
                            &node.properties,
                            "formula_parse_error_code",
                            errors,
                        );
                    }
                }
                Some(_) => errors.push(GraphInvariantError::PropertyTypeMismatch {
                    owner: owner.clone(),
                    property: "content_kind",
                    expected: "\"value\" or \"formula\"",
                }),
                None => {}
            }
        }
        NodeKind::Range => {
            for key in ["form", "range_key", "display", "resolution"] {
                require_string(&owner, &node.properties, key, errors);
            }
            if let Some(GraphValue::String(form)) = node.properties.get("form") {
                match form.as_str() {
                    "cell" | "bounds" | "whole_columns" | "whole_rows" => {
                        require_string(&owner, &node.properties, "sheet", errors);
                        require_string(&owner, &node.properties, "bounds", errors);
                        require_string(&owner, &node.properties, "top_left", errors);
                        require_string(&owner, &node.properties, "bottom_right", errors);
                        require_int(&owner, &node.properties, "row_count", errors);
                        require_int(&owner, &node.properties, "col_count", errors);
                        require_int(&owner, &node.properties, "cell_count", errors);
                    }
                    "three_d" => {
                        for key in [
                            "start_sheet",
                            "end_sheet",
                            "bounds",
                            "top_left",
                            "bottom_right",
                        ] {
                            require_string(&owner, &node.properties, key, errors);
                        }
                        for key in ["row_count", "col_count", "cell_count"] {
                            require_int(&owner, &node.properties, key, errors);
                        }
                    }
                    "external" => {
                        require_string(&owner, &node.properties, "workbook", errors);
                        require_string(&owner, &node.properties, "sheets", errors);
                    }
                    "structured" => {
                        require_string(&owner, &node.properties, "specifier", errors);
                        require_string(&owner, &node.properties, "structured", errors);
                    }
                    "dynamic" => {
                        require_string(&owner, &node.properties, "dynamic_function", errors);
                        require_string(&owner, &node.properties, "call", errors);
                    }
                    "unresolved_name" => {
                        require_string(&owner, &node.properties, "name", errors);
                    }
                    _ => {}
                }
            }
        }
        NodeKind::DefinedName => {
            for key in ["name", "scope", "refers_to", "refers_to_status"] {
                require_string(&owner, &node.properties, key, errors);
            }
            for key in [
                "hidden",
                "builtin",
                "has_dynamic_reference",
                "has_volatile_reference",
            ] {
                require_bool(&owner, &node.properties, key, errors);
            }
            require_int(&owner, &node.properties, "defines_count", errors);
            if node.properties.get("scope") == Some(&GraphValue::String("sheet".to_owned())) {
                require_string(&owner, &node.properties, "scope_sheet_id", errors);
                require_string(&owner, &node.properties, "scope_sheet_name", errors);
            }
        }
        NodeKind::Table => {
            for key in ["name", "sheet_id", "sheet_name", "range"] {
                require_string(&owner, &node.properties, key, errors);
            }
            for key in [
                "table_id",
                "header_row_count",
                "totals_row_count",
                "column_count",
            ] {
                require_int(&owner, &node.properties, key, errors);
            }
            for key in ["has_header_row", "has_totals_row"] {
                require_bool(&owner, &node.properties, key, errors);
            }
        }
        NodeKind::TableColumn => {
            for key in ["table_name", "name"] {
                require_string(&owner, &node.properties, key, errors);
            }
            for key in ["table_id", "column_id", "column_index"] {
                require_int(&owner, &node.properties, key, errors);
            }
            require_bool(&owner, &node.properties, "has_calculated_formula", errors);
        }
        NodeKind::ExternalWorkbook => {
            for key in ["target", "status"] {
                require_string(&owner, &node.properties, key, errors);
            }
            require_bool(&owner, &node.properties, "declared", errors);
            require_present(&owner, &node.properties, "sheet_names", errors);
            if node.properties.get("declared") == Some(&GraphValue::Bool(true)) {
                require_int(&owner, &node.properties, "index", errors);
            }
        }
    }
}

fn validate_edge_schema(edge: &Edge, errors: &mut Vec<GraphInvariantError>) {
    let owner = owner_edge(&edge.id);
    for (key, value) in &edge.properties {
        check_value(&owner, key, value, errors);
    }
    if matches!(edge.kind, EdgeKind::References | EdgeKind::Defines) {
        require_string(&owner, &edge.properties, "reference_kind", errors);
        require_string(&owner, &edge.properties, "marker", errors);
        require_string(&owner, &edge.properties, "resolution", errors);
    }
    if edge.kind == EdgeKind::External {
        require_bool(&owner, &edge.properties, "declared", errors);
    }
    if edge.kind == EdgeKind::Spill {
        require_string(&owner, &edge.properties, "spill_status", errors);
        require_string(&owner, &edge.properties, "spill_role", errors);
    }
}

/// Validates a node/edge table pair against graph invariants.
///
/// Checks:
///
/// - node IDs are unique and sorted in strictly ascending order;
/// - edge IDs are unique and sorted in strictly ascending order;
/// - every edge endpoint refers to an existing node;
/// - property values are valid [`GraphValue`]s (finite numbers, valid nested
///   values) and required schema properties exist with the expected type.
///
/// # Errors
///
/// Returns all violations found in deterministic discovery order.
pub fn validate_graph(nodes: &[Node], edges: &[Edge]) -> Result<(), Vec<GraphInvariantError>> {
    let mut errors = Vec::new();
    let mut seen_nodes = BTreeSet::new();
    let mut previous_node: Option<&NodeId> = None;
    for (index, node) in nodes.iter().enumerate() {
        if !seen_nodes.insert(node.id.clone()) {
            errors.push(GraphInvariantError::DuplicateNodeId {
                id: node.id.clone(),
            });
        }
        if let Some(previous) = previous_node
            && previous > &node.id
        {
            errors.push(GraphInvariantError::NodesNotSorted { index });
        }
        previous_node = Some(&node.id);
        validate_node_schema(node, &mut errors);
    }

    let mut seen_edges = BTreeSet::new();
    let mut previous_edge: Option<&EdgeId> = None;
    for (index, edge) in edges.iter().enumerate() {
        if !seen_edges.insert(edge.id.clone()) {
            errors.push(GraphInvariantError::DuplicateEdgeId {
                id: edge.id.clone(),
            });
        }
        if let Some(previous) = previous_edge
            && previous > &edge.id
        {
            errors.push(GraphInvariantError::EdgesNotSorted { index });
        }
        previous_edge = Some(&edge.id);
        if !seen_nodes.contains(&edge.from) {
            errors.push(GraphInvariantError::MissingEdgeEndpoint {
                edge: edge.id.clone(),
                missing: edge.from.clone(),
            });
        }
        if !seen_nodes.contains(&edge.to) {
            errors.push(GraphInvariantError::MissingEdgeEndpoint {
                edge: edge.id.clone(),
                missing: edge.to.clone(),
            });
        }
        validate_edge_schema(edge, &mut errors);
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
