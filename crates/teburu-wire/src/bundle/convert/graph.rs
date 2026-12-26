use super::{
    BTreeMap, BundleError, Edge, EdgeId, EdgeKind, GraphValue, JsonMap, JsonNumber, JsonValue,
    Node, NodeId, NodeKind, non_finite,
};

/// Encodes a graph property value into canonical JSON.
pub(crate) fn graph_value_to_json(
    value: &GraphValue,
    property: &str,
) -> Result<JsonValue, BundleError> {
    match value {
        GraphValue::Null => Ok(JsonValue::Null),
        GraphValue::Bool(flag) => Ok(JsonValue::Bool(*flag)),
        GraphValue::Int(number) => Ok(JsonValue::Number(JsonNumber::from(*number))),
        GraphValue::Number(number) => {
            if !number.is_finite() {
                return Err(non_finite(format!("graph property {property:?}")));
            }
            let normalized = if *number == 0.0 { 0.0 } else { *number };
            let encoded = JsonNumber::from_f64(normalized)
                .ok_or_else(|| non_finite(format!("graph property {property:?}")))?;
            Ok(JsonValue::Number(encoded))
        }
        GraphValue::String(text) => Ok(JsonValue::String(text.to_string())),
        GraphValue::Array(items) => Ok(JsonValue::Array(
            items
                .iter()
                .map(|item| graph_value_to_json(item, property))
                .collect::<Result<Vec<_>, BundleError>>()?,
        )),
        GraphValue::Map(entries) => {
            let mut map = JsonMap::new();
            for (key, item) in entries {
                map.insert(key.to_string(), graph_value_to_json(item, property)?);
            }
            Ok(JsonValue::Object(map))
        }
    }
}

/// Decodes canonical JSON into a typed graph property value.
pub(crate) fn graph_value_from_json(
    value: &JsonValue,
    property: &str,
) -> Result<GraphValue, BundleError> {
    match value {
        JsonValue::Null => Ok(GraphValue::Null),
        JsonValue::Bool(flag) => Ok(GraphValue::Bool(*flag)),
        JsonValue::Number(number) => {
            if number.is_i64()
                && let Some(value) = number.as_i64()
            {
                return Ok(GraphValue::Int(value));
            }
            if number.is_u64()
                && let Some(value) = number.as_u64()
            {
                let value = i64::try_from(value).map_err(|_| BundleError::InvalidGraphValue {
                    property: property.to_owned(),
                    reason: "unsigned integer exceeds signed 64-bit range".to_owned(),
                })?;
                return Ok(GraphValue::Int(value));
            }
            if number.is_f64()
                && let Some(value) = number.as_f64()
            {
                if !value.is_finite() {
                    return Err(non_finite(format!("graph property {property:?}")));
                }
                return Ok(GraphValue::Number(if value == 0.0 { 0.0 } else { value }));
            }
            Err(BundleError::InvalidGraphValue {
                property: property.to_owned(),
                reason: "JSON number is not representable as i64 or finite f64".to_owned(),
            })
        }
        JsonValue::String(text) => Ok(GraphValue::String(text.as_str().into())),
        JsonValue::Array(items) => Ok(GraphValue::Array(
            items
                .iter()
                .map(|item| graph_value_from_json(item, property))
                .collect::<Result<Vec<_>, BundleError>>()?,
        )),
        JsonValue::Object(entries) => {
            let mut map = BTreeMap::new();
            for (key, item) in entries {
                map.insert(key.as_str().into(), graph_value_from_json(item, property)?);
            }
            Ok(GraphValue::Map(map))
        }
    }
}

/// Converts a graph node kind into its stable schema tag.
pub(crate) fn node_kind_tag(kind: NodeKind) -> &'static str {
    kind.as_str()
}

/// Parses a graph node-kind schema tag.
pub(crate) fn node_kind_from_tag(tag: &str) -> Result<NodeKind, BundleError> {
    match tag {
        "workbook" => Ok(NodeKind::Workbook),
        "sheet" => Ok(NodeKind::Sheet),
        "cell" => Ok(NodeKind::Cell),
        "range" => Ok(NodeKind::Range),
        "defined_name" => Ok(NodeKind::DefinedName),
        "table" => Ok(NodeKind::Table),
        "table_column" => Ok(NodeKind::TableColumn),
        "external_workbook" => Ok(NodeKind::ExternalWorkbook),
        other => Err(BundleError::invalid_field(
            "node",
            "kind",
            format!("unknown node kind {other:?}"),
        )),
    }
}

/// Converts a graph edge kind into its stable schema tag.
pub(crate) fn edge_kind_tag(kind: EdgeKind) -> &'static str {
    kind.as_str()
}

/// Parses a graph edge-kind schema tag.
pub(crate) fn edge_kind_from_tag(tag: &str) -> Result<EdgeKind, BundleError> {
    match tag {
        "contains" => Ok(EdgeKind::Contains),
        "references" => Ok(EdgeKind::References),
        "defines" => Ok(EdgeKind::Defines),
        "table_region" => Ok(EdgeKind::TableRegion),
        "column_region" => Ok(EdgeKind::ColumnRegion),
        "structured_table" => Ok(EdgeKind::StructuredTable),
        "external" => Ok(EdgeKind::External),
        "spill" => Ok(EdgeKind::Spill),
        other => Err(BundleError::invalid_field(
            "edge",
            "kind",
            format!("unknown edge kind {other:?}"),
        )),
    }
}

/// Converts a domain graph node into its wire record.
pub(crate) fn node_to_dto(node: &Node) -> Result<super::super::dto::NodeRecordDto, BundleError> {
    let mut properties = BTreeMap::new();
    for (key, value) in &node.properties {
        properties.insert(key.to_string(), graph_value_to_json(value, key)?);
    }
    Ok(super::super::dto::NodeRecordDto {
        id: node.id.to_string().to_owned(),
        kind: node_kind_tag(node.kind).to_owned(),
        label: node.label.to_string(),
        properties,
    })
}

/// Converts a wire node record into a domain graph node.
pub(crate) fn node_from_dto(dto: &super::super::dto::NodeRecordDto) -> Result<Node, BundleError> {
    let id = NodeId::parse(&dto.id).map_err(|error| BundleError::InvalidId {
        kind: "node_id",
        value: dto.id.clone(),
        reason: error.to_string(),
    })?;
    let kind = node_kind_from_tag(&dto.kind)?;
    let mut properties = BTreeMap::new();
    for (key, value) in &dto.properties {
        properties.insert(key.as_str().into(), graph_value_from_json(value, key)?);
    }
    Ok(Node::new(id, kind, dto.label.as_str(), properties))
}

/// Converts a domain graph edge into its wire record.
pub(crate) fn edge_to_dto(edge: &Edge) -> Result<super::super::dto::EdgeRecordDto, BundleError> {
    let mut properties = BTreeMap::new();
    for (key, value) in &edge.properties {
        properties.insert(key.to_string(), graph_value_to_json(value, key)?);
    }
    Ok(super::super::dto::EdgeRecordDto {
        id: edge.id.to_string().to_owned(),
        from: edge.from.to_string().to_owned(),
        to: edge.to.to_string().to_owned(),
        kind: edge_kind_tag(edge.kind).to_owned(),
        ordinal: edge.ordinal,
        properties,
    })
}

/// Converts a wire edge record into a domain graph edge.
pub(crate) fn edge_from_dto(dto: &super::super::dto::EdgeRecordDto) -> Result<Edge, BundleError> {
    let id = EdgeId::parse(&dto.id).map_err(|error| BundleError::InvalidId {
        kind: "edge_id",
        value: dto.id.clone(),
        reason: error.to_string(),
    })?;
    let from = NodeId::parse(&dto.from).map_err(|error| BundleError::InvalidId {
        kind: "node_id",
        value: dto.from.clone(),
        reason: error.to_string(),
    })?;
    let to = NodeId::parse(&dto.to).map_err(|error| BundleError::InvalidId {
        kind: "node_id",
        value: dto.to.clone(),
        reason: error.to_string(),
    })?;
    let kind = edge_kind_from_tag(&dto.kind)?;
    let mut properties = BTreeMap::new();
    for (key, value) in &dto.properties {
        properties.insert(key.as_str().into(), graph_value_from_json(value, key)?);
    }
    Ok(Edge::new(id, from, to, kind, dto.ordinal, properties))
}
