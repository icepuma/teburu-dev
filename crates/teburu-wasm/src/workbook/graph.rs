use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use teburu::teburu_graph::{Edge, Node};
use teburu::teburu_wire::bundle::DiagnosticDto;

use super::metadata::{EdgeView, NodeView};
use super::{JsValue, NodeId, WasmError, WorkbookHandle, parse_cell_addr, wasm_bindgen};
use crate::util::{diagnostics_to_dtos, js_to_json, to_js_serializable};

struct NodeSlice<'a>(&'a [Node]);

impl Serialize for NodeSlice<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for node in self.0 {
            seq.serialize_element(&NodeView(node))?;
        }
        seq.end()
    }
}

struct EdgeSlice<'a>(&'a [Edge]);

impl Serialize for EdgeSlice<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for edge in self.0 {
            seq.serialize_element(&EdgeView(edge))?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GraphSnapshotView<'a> {
    nodes: NodeSlice<'a>,
    edges: EdgeSlice<'a>,
    diagnostics: Vec<DiagnosticDto>,
    node_count: usize,
    edge_count: usize,
}

#[wasm_bindgen(js_class = "Workbook")]
impl WorkbookHandle {
    /// Returns the full property graph snapshot (`{nodes, edges, diagnostics}`).
    #[wasm_bindgen(js_name = "graph")]
    pub fn graph_js(&mut self) -> Result<JsValue, JsValue> {
        let diagnostics = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        let snapshot = GraphSnapshotView {
            nodes: NodeSlice(graph.nodes()),
            edges: EdgeSlice(graph.edges()),
            diagnostics: diagnostics_to_dtos(&diagnostics),
            node_count: graph.node_count(),
            edge_count: graph.edge_count(),
        };
        to_js_serializable(&snapshot).map_err(|error| error.to_js())
    }

    /// Returns graph nodes (`Node[]`).
    #[wasm_bindgen(js_name = "nodes")]
    pub fn nodes(&mut self) -> Result<JsValue, JsValue> {
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        to_js_serializable(&NodeSlice(graph.nodes())).map_err(|error| error.to_js())
    }

    /// Returns graph edges (`Edge[]`).
    #[wasm_bindgen(js_name = "edges")]
    pub fn edges(&mut self) -> Result<JsValue, JsValue> {
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        to_js_serializable(&EdgeSlice(graph.edges())).map_err(|error| error.to_js())
    }

    /// Looks up a graph node by canonical node id.
    #[wasm_bindgen(js_name = "nodeById")]
    pub fn node_by_id(&mut self, id: &str) -> Result<JsValue, JsValue> {
        let node_id = NodeId::parse(id).map_err(|error| {
            WasmError::invalid_argument(format!("invalid node id: {error}")).to_js()
        })?;
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        match graph.node(&node_id) {
            Some(node) => to_js_serializable(&NodeView(node)).map_err(|error| error.to_js()),
            None => Ok(JsValue::NULL),
        }
    }

    /// Looks up a cell graph node by sheet name and A1 address.
    #[wasm_bindgen(js_name = "cellNode")]
    pub fn cell_node(&mut self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        let addr = parse_cell_addr(cell).map_err(|error| error.to_js())?;
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        match graph.cell_node_by_name(sheet, addr) {
            Some(node) => to_js_serializable(&NodeView(node)).map_err(|error| error.to_js()),
            None => Ok(JsValue::NULL),
        }
    }

    /// Direct precedents of a node id.
    #[wasm_bindgen(js_name = "directPrecedents")]
    pub fn direct_precedents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_js(id, teburu::prelude::WorkbookGraph::direct_precedents)
    }

    /// Direct dependents of a node id.
    #[wasm_bindgen(js_name = "directDependents")]
    pub fn direct_dependents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_js(id, teburu::prelude::WorkbookGraph::direct_dependents)
    }

    /// Transitive precedents of a node id.
    #[wasm_bindgen(js_name = "transitivePrecedents")]
    pub fn transitive_precedents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_js(id, teburu::prelude::WorkbookGraph::transitive_precedents)
    }

    /// Transitive dependents of a node id.
    #[wasm_bindgen(js_name = "transitiveDependents")]
    pub fn transitive_dependents(&mut self, id: &str) -> Result<JsValue, JsValue> {
        self.node_traversal_js(id, teburu::prelude::WorkbookGraph::transitive_dependents)
    }

    /// Impact set for a list of node ids.
    #[wasm_bindgen(js_name = "impactSet")]
    pub fn impact_set(&mut self, ids: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<Vec<String>, WasmError> {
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
            Ok(graph
                .impact_set(&parsed)
                .iter()
                .map(ToString::to_string)
                .collect())
        })();
        result
            .and_then(|impacted| to_js_serializable(&impacted))
            .map_err(|error| error.to_js())
    }

    /// Strongly connected components (arrays of node ids).
    #[wasm_bindgen(js_name = "cycles")]
    pub fn cycles(&mut self) -> Result<JsValue, JsValue> {
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        let cycles: Vec<Vec<String>> = graph
            .cycles()
            .into_iter()
            .map(|cycle| cycle.iter().map(ToString::to_string).collect())
            .collect();
        to_js_serializable(&cycles).map_err(|error| error.to_js())
    }

    /// Deterministic topological order of node ids (fails on cycles).
    #[wasm_bindgen(js_name = "topologicalOrder")]
    pub fn topological_order(&mut self) -> Result<JsValue, JsValue> {
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        let order: Vec<String> = graph
            .topological_order()
            .map_err(|error| {
                WasmError::invalid_state(format!("graph has a cycle: {error}")).to_js()
            })?
            .iter()
            .map(ToString::to_string)
            .collect();
        to_js_serializable(&order).map_err(|error| error.to_js())
    }
}
