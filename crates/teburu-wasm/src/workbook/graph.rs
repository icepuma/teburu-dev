use super::{
    JsValue, JsonValue, NodeId, WasmError, WorkbookHandle, diagnostics_json, edge_json, js_to_json,
    json, json_to_js, node_json, parse_cell_addr, wasm_bindgen,
};

#[wasm_bindgen(js_class = "Workbook")]
impl WorkbookHandle {
    /// Returns the full property graph snapshot (`{nodes, edges, diagnostics}`).
    #[wasm_bindgen(js_name = "graph")]
    pub fn graph_js(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let diagnostics = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            let diagnostics = diagnostics_json(&diagnostics)?;
            // Move the JSON arrays into the snapshot. Serializing them again
            // would copy every property while both arrays are still live.
            let mut snapshot = serde_json::Map::new();
            snapshot.insert(
                "nodes".into(),
                JsonValue::Array(graph.nodes().iter().map(node_json).collect()),
            );
            snapshot.insert(
                "edges".into(),
                JsonValue::Array(graph.edges().iter().map(edge_json).collect()),
            );
            snapshot.insert("diagnostics".into(), diagnostics);
            snapshot.insert("nodeCount".into(), graph.node_count().into());
            snapshot.insert("edgeCount".into(), graph.edge_count().into());
            Ok(JsonValue::Object(snapshot))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns graph nodes (`Node[]`).
    #[wasm_bindgen(js_name = "nodes")]
    pub fn nodes(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            Ok(JsonValue::Array(
                graph.nodes().iter().map(node_json).collect(),
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns graph edges (`Edge[]`).
    #[wasm_bindgen(js_name = "edges")]
    pub fn edges(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            Ok(JsonValue::Array(
                graph.edges().iter().map(edge_json).collect(),
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Looks up a graph node by canonical node id.
    #[wasm_bindgen(js_name = "nodeById")]
    pub fn node_by_id(&mut self, id: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let _ = self.ensure_graph();
            let node_id = NodeId::parse(id).map_err(|error| {
                WasmError::invalid_argument(format!("invalid node id: {error}"))
            })?;
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            Ok(graph.node(&node_id).map_or(JsonValue::Null, node_json))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Looks up a cell graph node by sheet name and A1 address.
    #[wasm_bindgen(js_name = "cellNode")]
    pub fn cell_node(&mut self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let addr = parse_cell_addr(cell)?;
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            Ok(graph
                .cell_node_by_name(sheet, addr)
                .map_or(JsonValue::Null, node_json))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Direct precedents of a node id.
    #[wasm_bindgen(js_name = "directPrecedents")]
    pub fn direct_precedents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_json(id, teburu::prelude::WorkbookGraph::direct_precedents)
    }

    /// Direct dependents of a node id.
    #[wasm_bindgen(js_name = "directDependents")]
    pub fn direct_dependents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_json(id, teburu::prelude::WorkbookGraph::direct_dependents)
    }

    /// Transitive precedents of a node id.
    #[wasm_bindgen(js_name = "transitivePrecedents")]
    pub fn transitive_precedents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_json(id, teburu::prelude::WorkbookGraph::transitive_precedents)
    }

    /// Transitive dependents of a node id.
    #[wasm_bindgen(js_name = "transitiveDependents")]
    pub fn transitive_dependents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_json(id, teburu::prelude::WorkbookGraph::transitive_dependents)
    }

    /// Impact set for a list of node ids.
    #[wasm_bindgen(js_name = "impactSet")]
    pub fn impact_set(&mut self, ids: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(ids)?;
            let strings = json.as_array().ok_or_else(|| {
                WasmError::invalid_argument("impactSet expects an array of node id strings")
            })?;
            let mut parsed = Vec::with_capacity(strings.len());
            for item in strings {
                let id = item
                    .as_str()
                    .ok_or_else(|| WasmError::invalid_argument("node id must be a string"))?;
                parsed.push(NodeId::parse(id).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid node id: {error}"))
                })?);
            }
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            let impacted = graph.impact_set(&parsed);
            Ok(json!(
                impacted.iter().map(ToString::to_string).collect::<Vec<_>>()
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Strongly connected components (arrays of node ids).
    #[wasm_bindgen(js_name = "cycles")]
    pub fn cycles(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            let cycles = graph
                .cycles()
                .into_iter()
                .map(|cycle| cycle.iter().map(ToString::to_string).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            Ok(json!(cycles))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Deterministic topological order of node ids (fails on cycles).
    #[wasm_bindgen(js_name = "topologicalOrder")]
    pub fn topological_order(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            let order = graph
                .topological_order()
                .map_err(|error| WasmError::invalid_state(format!("graph has a cycle: {error}")))?;
            Ok(json!(
                order.iter().map(ToString::to_string).collect::<Vec<_>>()
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }
}
