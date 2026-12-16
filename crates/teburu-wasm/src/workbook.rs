//! `Workbook` facade: import, inspection, graph queries, edits, recalculation,
//! lossless bundle export/import, and emission.
//!
//! All behavior delegates to the `teburu` facade crates; this module only
//! adapts JavaScript values to the Rust API and converts results to
//! JS/JSON-compatible objects.

use std::collections::BTreeMap;

use serde_json::{Value as JsonValue, json};
use teburu::bundle::{
    export_bundle_json, export_bundle_json_bytes, export_bundle_ndjson, export_bundle_zip_bytes,
    export_graph_only_json, import_bundle_json, import_bundle_zip_bytes,
};
use teburu::teburu_calc::{FunctionRegistry, WorkbookEvaluation, WorkbookEvaluator};
use teburu::teburu_core::address::{CellAddr, RangeRef};
use teburu::teburu_core::diagnostic::Diagnostic;
use teburu::teburu_core::document::{CellEdit, WorkbookDocument};
use teburu::teburu_core::ids::NodeId;
use teburu::teburu_graph::{Edge, GraphValue, Node, WorkbookGraph};
use teburu::teburu_ooxml::OoxmlInfo;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{OutputValue, raw_output_from_calc, raw_output_from_cell};
use teburu::workbook::ImportedWorkbook;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::*;

use crate::error::{WasmError, map_facade};
use crate::util::{
    diagnostics_json, input_value_from_js, js_to_json, json_to_js, mock_environment_from_json,
    output_value_json, parse_import_limits, scalar_cell_value,
};

// Host timing is opt-in. The Rust calculation and import crates receive only a callback.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn now_ms() -> f64;
}

/// JS `Workbook` handle wrapping an imported/mutated lossless document.
#[wasm_bindgen(js_name = "Workbook")]
pub struct WorkbookHandle {
    document: WorkbookDocument,
    info: Option<OoxmlInfo>,
    graph: Option<WorkbookGraph>,
    graph_diagnostics: Vec<Diagnostic>,
    evaluation: Option<WorkbookEvaluation>,
    import_profile: Option<teburu::teburu_ooxml::ImportProfile>,
    #[cfg(feature = "full-functions")]
    styles: Option<teburu::teburu_ooxml::styles::CellStyles>,
    last_emit_report: Option<JsonValue>,
}

impl std::fmt::Debug for WorkbookHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkbookHandle")
            .field("revision", &self.document.revision().get())
            .field("sheets", &self.document.workbook().sheets().len())
            .finish()
    }
}

#[wasm_bindgen(js_class = "Workbook")]
impl WorkbookHandle {
    /// Imports workbook bytes (`new Workbook(bytes, options?)`).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8], options: Option<JsValue>) -> Result<WorkbookHandle, JsValue> {
        Self::import_internal(bytes, options).map_err(|error| error.to_js())
    }

    /// Import with host timing. Requires a host with performance.now().
    #[wasm_bindgen(js_name = importProfiled)]
    pub fn import_profiled(
        bytes: &[u8],
        options: Option<JsValue>,
    ) -> Result<WorkbookHandle, JsValue> {
        let limits = parse_import_limits(options).map_err(|e| e.to_js())?;
        let (info, document, profile) =
            teburu::teburu_ooxml::read_document_profiled(bytes.to_vec(), &limits, &now_ms)
                .map_err(|e| map_facade(teburu::FacadeError::Ooxml(e)).to_js())?;
        let mut book = Self::from_document(document, Some(info));
        book.import_profile = Some(profile);
        Ok(book)
    }

    /// Return anonymous import timings when profiling was enabled.
    #[wasm_bindgen(js_name = importProfile)]
    pub fn import_profile(&self) -> Result<JsValue, JsValue> {
        let Some(p) = &self.import_profile else {
            return Ok(JsValue::UNDEFINED);
        };
        json_to_js(
            json!({"zipMs":p.zip_ms,"sharedStringsMs":p.shared_strings_ms,
            "worksheetsMs":p.worksheets_ms,"totalMs":p.total_ms,"directCells":p.direct_cells,"compactMs":p.compact_ms}),
        )
        .map_err(|e| e.to_js())
    }

    /// Imports workbook bytes (alias of the constructor).
    #[wasm_bindgen(js_name = "import")]
    pub fn import(bytes: &[u8], options: Option<JsValue>) -> Result<WorkbookHandle, JsValue> {
        Self::import_internal(bytes, options).map_err(|error| error.to_js())
    }

    /// Imports workbook bytes (`Workbook.fromBytes`).
    #[wasm_bindgen(js_name = "fromBytes")]
    pub fn from_bytes(bytes: &[u8], options: Option<JsValue>) -> Result<WorkbookHandle, JsValue> {
        Self::import_internal(bytes, options).map_err(|error| error.to_js())
    }

    /// Restores a workbook from a canonical single-file JSON bundle.
    #[wasm_bindgen(js_name = "fromBundleJson")]
    pub fn from_bundle_json(json: &str) -> Result<WorkbookHandle, JsValue> {
        Self::from_bundle_json_internal(json).map_err(|error| error.to_js())
    }

    /// Restores a workbook from a deterministic ZIP bundle.
    #[wasm_bindgen(js_name = "fromBundleZip")]
    pub fn from_bundle_zip(bytes: &[u8]) -> Result<WorkbookHandle, JsValue> {
        Self::from_bundle_zip_internal(bytes).map_err(|error| error.to_js())
    }

    /// Restores a workbook from bundle bytes in `"json"` or `"zip"` format.
    #[wasm_bindgen(js_name = "fromBundleBytes")]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen export accepts Option<String> for a JS optional string"
    )]
    pub fn from_bundle_bytes(
        bytes: &[u8],
        format: Option<String>,
    ) -> Result<WorkbookHandle, JsValue> {
        let result: Result<WorkbookHandle, WasmError> = match format.as_deref().unwrap_or("json") {
            "json" => std::str::from_utf8(bytes)
                .map_err(|error| {
                    WasmError::invalid_argument(format!("bundle JSON is not UTF-8: {error}"))
                })
                .and_then(Self::from_bundle_json_internal),
            "zip" | "zip_container" => Self::from_bundle_zip_internal(bytes),
            other => Err(WasmError::invalid_argument(format!(
                "unknown bundle format {other:?}; expected \"json\" or \"zip\""
            ))),
        };
        result.map_err(|error| error.to_js())
    }

    /// Restores a workbook from an NDJSON directory map (`{path: Uint8Array}`).
    #[wasm_bindgen(js_name = "fromBundleNdjson")]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen export accepts owned JsValue"
    )]
    pub fn from_bundle_ndjson(entries: JsValue) -> Result<WorkbookHandle, JsValue> {
        let result = (|| -> Result<WorkbookHandle, WasmError> {
            let map = js_byte_map_to_btree(&entries)?;
            let restored = teburu::bundle::import_bundle_ndjson(&map).map_err(map_facade)?;
            let document = restored
                .into_document()
                .map_err(|error| map_facade(teburu::FacadeError::Bundle(error)))?;
            Ok(Self::from_document(document, None))
        })();
        result.map_err(|error| error.to_js())
    }

    /// Returns the format/capability/fidelity/diagnostics snapshot.
    #[wasm_bindgen(js_name = "info")]
    pub fn info_js(&self) -> Result<JsValue, JsValue> {
        info_json(self)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns the OCXML capability report.
    #[wasm_bindgen(js_name = "capabilities")]
    pub fn capabilities(&self) -> Result<JsValue, JsValue> {
        capabilities_json(self)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns the fidelity report (opaque features, edit blockers, notes).
    #[wasm_bindgen(js_name = "fidelity")]
    pub fn fidelity(&self) -> Result<JsValue, JsValue> {
        fidelity_json(self)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns import + graph diagnostics/warnings as `DiagnosticDto` objects.
    #[wasm_bindgen(js_name = "warnings")]
    pub fn warnings(&self) -> Result<JsValue, JsValue> {
        let mut diagnostics = self.document.diagnostics().to_vec();
        if self.graph.is_some() {
            diagnostics.extend(self.graph_diagnostics.iter().cloned());
        }
        diagnostics.sort();
        diagnostics.dedup();
        diagnostics_json(&diagnostics)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns import diagnostics as `DiagnosticDto` objects.
    #[wasm_bindgen(js_name = "diagnostics")]
    pub fn diagnostics(&self) -> Result<JsValue, JsValue> {
        diagnostics_json(self.document.diagnostics())
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns whether the document is eligible for F0 byte-identical emission.
    #[wasm_bindgen(js_name = "isF0Eligible")]
    pub fn is_f0_eligible(&self) -> bool {
        self.document.is_f0_eligible()
    }

    /// Returns the committed document revision.
    #[wasm_bindgen(js_name = "revision")]
    pub fn revision(&self) -> f64 {
        self.document.revision().get() as f64
    }

    /// Returns the workbook's shared display tables.
    #[cfg(feature = "full-functions")]
    #[wasm_bindgen(js_name = "cellStyles")]
    pub fn cell_styles(&self) -> Result<JsValue, JsValue> {
        let styles = teburu::teburu_ooxml::styles::read_cell_styles(
            self.document.package(),
            self.document.limits(),
        )
        .map_err(|error| map_facade(teburu::FacadeError::Ooxml(error)).to_js())?;
        style_tables(&styles)
    }

    /// Read up to 1024 format IDs in request order, with local component indices.
    #[cfg(feature = "full-functions")]
    #[wasm_bindgen(js_name=cellStylesFor)]
    pub fn cell_styles_for(&mut self, indices: &[u32]) -> Result<JsValue, JsValue> {
        if indices.len() > 1024 {
            return Err(WasmError::invalid_argument("too many style indices").to_js());
        }
        let styles = if let Some(styles) = &self.styles {
            styles
        } else {
            self.styles.insert(
                teburu::teburu_ooxml::styles::read_cell_styles(
                    self.document.package(),
                    self.document.limits(),
                )
                .map_err(|e| map_facade(teburu::FacadeError::Ooxml(e)).to_js())?,
            )
        };
        style_tables(&styles.select(indices))
    }

    /// Formats a number using this workbook's date system. Unsupported codes return undefined.
    #[cfg(feature = "full-functions")]
    #[wasm_bindgen(js_name = "formatNumber")]
    pub fn format_number(&self, value: f64, code: &str) -> Option<String> {
        teburu::teburu_calc::format_number_code(
            value,
            code,
            &teburu::teburu_calc::Locale::default(),
            self.document.workbook().calc_settings().date_system(),
        )
        .ok()
    }

    /// Returns sheet names in tab order.
    #[wasm_bindgen(js_name = "sheetNames")]
    pub fn sheet_names(&self) -> Result<JsValue, JsValue> {
        let names: Vec<&str> = self
            .document
            .workbook()
            .sheets()
            .iter()
            .map(|sheet| sheet.name().as_str())
            .collect();
        crate::util::to_js_serializable(&names).map_err(|error| error.to_js())
    }

    /// Returns a compact snapshot summary of the workbook handle.
    #[wasm_bindgen(js_name = "snapshot")]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        let value = json!({
            "revision": self.document.revision().get(),
            "workbookId": self.document.workbook().id().as_str(),
            "sheetNames": self.document.workbook().sheets().iter().map(|sheet| sheet.name().as_str()).collect::<Vec<_>>(),
            "sheetCount": self.document.workbook().sheets().len(),
            "cellCount": self.document.workbook().cell_count(),
            "f0Eligible": self.document.is_f0_eligible(),
            "dirty": self.document.is_dirty(),
            "readiness": self.document.emission_readiness().as_str(),
            "hasVbaProject": self.document.package().vba_project_bytes().is_some(),
            "evaluated": self.evaluation.is_some(),
            "evaluatedCells": self.evaluation.as_ref().map_or(0, teburu::teburu_calc::WorkbookEvaluation::len),
        });
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns a cell descriptor (`value`, `formula`, `formulaKind`, `cached`).
    #[wasm_bindgen(js_name = "cell")]
    pub fn cell(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        cell_json(self, sheet, cell)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Reads up to 1024 stored cells in row order, strictly after the optional cursor.
    /// Each row contains address, effective value, raw formula and style index.
    #[wasm_bindgen(js_name = "readCells")]
    pub fn read_cells(
        &self,
        sheet: &str,
        range: &str,
        after: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let worksheet = find_sheet(self, sheet)?;
            let mut range = RangeRef::parse_a1(range)
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            let cursor = after.map(|a| parse_cell_addr(&a)).transpose()?;
            if let Some(addr) = cursor {
                if !range.contains(addr) {
                    return Err(WasmError::invalid_argument("cursor outside range"));
                }
                // Resume at the start of this row so later rows keep their left edge.
                range = CellAddr::new(addr.row(), range.top_left().col())
                    .and_then(|start| RangeRef::from_addrs(start, range.bottom_right()))
                    .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
            }
            let mut rows = Vec::new();
            for (addr, cell) in worksheet
                .data()
                .iter_range_compact(range)
                .filter(|(addr, _)| cursor.is_none_or(|last| *addr > last))
                .take(1024)
            {
                let value = cell_output(self, worksheet.id(), addr, cell.cached_value())?;
                rows.push(json!([
                    addr.to_a1(),
                    value,
                    cell.formula().map(teburu::teburu_core::Formula::raw_text),
                    cell.style_index()
                ]));
            }
            Ok(JsonValue::Array(rows))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns the effective value of a cell as an `OutputValueDto` object.
    ///
    /// Uses the last recalculation result when available, otherwise the cell
    /// value / cached formula value.
    #[wasm_bindgen(js_name = "getValue")]
    pub fn get_value(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        effective_cell_value_json(self, sheet, cell)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Returns the raw formula text for a cell, or `null`.
    #[wasm_bindgen(js_name = "getFormula")]
    pub fn get_formula(&self, sheet: &str, cell: &str) -> Result<Option<String>, JsValue> {
        let addr = parse_cell_addr(cell).map_err(|error| error.to_js())?;
        let worksheet = find_sheet(self, sheet).map_err(|error| error.to_js())?;
        Ok(worksheet
            .cell(addr)
            .and_then(|cell| cell.formula().map(|formula| formula.raw_text().to_owned())))
    }

    /// Sets a scalar cell value (committed edit, advances revision).
    #[wasm_bindgen(js_name = "setValue")]
    pub fn set_value(
        &mut self,
        sheet: &str,
        cell: &str,
        value: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let input = input_value_from_js(value)?;
            let date_system = self.document.workbook().calc_settings().date_system();
            let cell_value = scalar_cell_value(&input, date_system)?;
            let sheet_id = self
                .document
                .workbook()
                .sheet_by_name(sheet)
                .ok_or_else(|| WasmError::not_found(format!("unknown sheet {sheet:?}")))?
                .id()
                .clone();
            let outcome = self
                .document
                .apply_a1_edit(&sheet_id, cell, CellEdit::SetValue(cell_value))
                .map_err(|error| map_facade(teburu::FacadeError::Document(error)))?;
            self.invalidate_caches();
            Ok(json!({
                "applied": outcome.is_applied(),
                "unchanged": outcome.is_unchanged(),
                "revision": self.document.revision().get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets a normal formula on a cell (committed edit, advances revision).
    #[wasm_bindgen(js_name = "setFormula")]
    pub fn set_formula(
        &mut self,
        sheet: &str,
        cell: &str,
        formula: &str,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            if formula.trim().is_empty() {
                return Err(WasmError::invalid_argument("formula text cannot be empty"));
            }
            let text = if formula.starts_with('=') {
                formula.to_owned()
            } else {
                format!("={formula}")
            };
            let sheet_id = self
                .document
                .workbook()
                .sheet_by_name(sheet)
                .ok_or_else(|| WasmError::not_found(format!("unknown sheet {sheet:?}")))?
                .id()
                .clone();
            let outcome = self
                .document
                .apply_a1_edit(
                    &sheet_id,
                    cell,
                    CellEdit::SetFormula(teburu::teburu_core::sheet::Formula::normal(text)),
                )
                .map_err(|error| map_facade(teburu::FacadeError::Document(error)))?;
            self.invalidate_caches();
            Ok(json!({
                "applied": outcome.is_applied(),
                "unchanged": outcome.is_unchanged(),
                "revision": self.document.revision().get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Clears a cell (committed edit, advances revision).
    #[wasm_bindgen(js_name = "clearCell")]
    pub fn clear_cell(&mut self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let sheet_id = self
                .document
                .workbook()
                .sheet_by_name(sheet)
                .ok_or_else(|| WasmError::not_found(format!("unknown sheet {sheet:?}")))?
                .id()
                .clone();
            let outcome = self
                .document
                .apply_a1_edit(&sheet_id, cell, CellEdit::Clear)
                .map_err(|error| map_facade(teburu::FacadeError::Document(error)))?;
            self.invalidate_caches();
            Ok(json!({
                "applied": outcome.is_applied(),
                "unchanged": outcome.is_unchanged(),
                "revision": self.document.revision().get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Recalculates all formulas with the deterministic injected environment.
    ///
    /// Accepts optional `{environment: {year, month, day, hour, minute, second,
    /// seed, locale, capabilities}}`; defaults are fixed clock 2026-01-01,
    /// midnight, deterministic seed, `en-US` locale.
    #[wasm_bindgen(js_name = "recalculate")]
    pub fn recalculate(&mut self, options: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.calculate(options, false)
    }

    /// Recalculate every formula and collect anonymous counts and inclusive function times.
    #[wasm_bindgen(js_name=recalculateProfiled)]
    pub fn recalculate_profiled(&mut self, options: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.calculate(options, true)
    }

    /// Returns a computed/cached cell value as `OutputValueDto` (or `empty`).
    #[wasm_bindgen(js_name = "computedValue")]
    pub fn computed_value(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        effective_cell_value_json(self, sheet, cell)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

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
            Ok(json!({
                "nodes": graph.nodes().iter().map(node_json).collect::<Vec<_>>(),
                "edges": graph.edges().iter().map(edge_json).collect::<Vec<_>>(),
                "diagnostics": diagnostics,
                "nodeCount": graph.node_count(),
                "edgeCount": graph.edge_count(),
            }))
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

    /// Exports a canonical single-file bundle JSON string.
    #[wasm_bindgen(js_name = "exportBundleJson")]
    pub fn export_bundle_json(&self) -> Result<String, JsValue> {
        export_bundle_json(&self.document).map_err(|error| map_facade(error).to_js())
    }

    /// Exports canonical single-file bundle JSON bytes.
    #[wasm_bindgen(js_name = "exportBundleJsonBytes")]
    pub fn export_bundle_json_bytes(&self) -> Result<Vec<u8>, JsValue> {
        export_bundle_json_bytes(&self.document).map_err(|error| map_facade(error).to_js())
    }

    /// Exports a deterministic ZIP bundle container.
    #[wasm_bindgen(js_name = "exportBundleZip")]
    pub fn export_bundle_zip(&self) -> Result<Vec<u8>, JsValue> {
        export_bundle_zip_bytes(&self.document).map_err(|error| map_facade(error).to_js())
    }

    /// Exports bundle bytes in `"json"` or `"zip"` format.
    #[wasm_bindgen(js_name = "exportBundleBytes")]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen export accepts Option<String> for a JS optional string"
    )]
    pub fn export_bundle_bytes(&self, format: Option<String>) -> Result<Vec<u8>, JsValue> {
        match format.as_deref().unwrap_or("json") {
            "json" => self.export_bundle_json_bytes(),
            "zip" | "zip_container" => self.export_bundle_zip(),
            other => Err(WasmError::invalid_argument(format!(
                "unknown bundle format {other:?}; expected \"json\" or \"zip\""
            ))
            .to_js()),
        }
    }

    /// Exports the NDJSON tables + blob files as `{path: Uint8Array}`.
    #[wasm_bindgen(js_name = "exportBundleNdjson")]
    pub fn export_bundle_ndjson(&self) -> Result<JsValue, JsValue> {
        let map =
            export_bundle_ndjson(&self.document).map_err(|error| map_facade(error).to_js())?;
        btree_byte_map_to_js(&map).map_err(|error| error.to_js())
    }

    /// Exports a read-only graph-only bundle JSON string.
    #[wasm_bindgen(js_name = "exportGraphOnlyJson")]
    pub fn export_graph_only_json(&mut self) -> Result<String, JsValue> {
        let _ = self.ensure_graph();
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WasmError::invalid_state("graph is unavailable").to_js())?;
        export_graph_only_json(graph).map_err(|error| map_facade(error).to_js())
    }

    /// Emits workbook bytes (F0 exact original bytes when unmodified; F1
    /// lossless patch for committed edits).
    #[wasm_bindgen(js_name = "emitWorkbook")]
    pub fn emit_workbook(&mut self) -> Result<Vec<u8>, JsValue> {
        let emitted = teburu::bundle::emit_document_default(&self.document)
            .map_err(|error| map_facade(error).to_js())?;
        let report = emission_report_json(&emitted);
        self.last_emit_report = Some(report);
        Ok(emitted.bytes)
    }

    /// Alias of `emitWorkbook`.
    #[wasm_bindgen(js_name = "emit")]
    pub fn emit(&mut self) -> Result<Vec<u8>, JsValue> {
        self.emit_workbook()
    }

    /// Returns the report from the last `emitWorkbook` call, if any.
    #[wasm_bindgen(js_name = "emissionReport")]
    pub fn emission_report(&self) -> Result<JsValue, JsValue> {
        json_to_js(self.last_emit_report.clone().unwrap_or(JsonValue::Null))
            .map_err(|error| error.to_js())
    }

    /// Creates a `WorkbookRuntime` from a clone of this workbook document.
    #[cfg(feature = "runtime")]
    #[wasm_bindgen(js_name = "runtime")]
    pub fn runtime(
        &self,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<crate::runtime::WorkbookRuntimeHandle, JsValue> {
        crate::runtime::WorkbookRuntimeHandle::from_document_clone(
            self.document.clone(),
            manifest,
            options,
        )
    }

    /// Parses the workbook's read-only `vbaProject.bin`, or returns `null`.
    #[cfg(feature = "vba")]
    #[wasm_bindgen(js_name = "vbaProject")]
    pub fn vba_project(&self) -> Result<Option<crate::vba::VbaProjectHandle>, JsValue> {
        match self.document.package().vba_project_bytes() {
            Some(bytes) => crate::vba::VbaProjectHandle::parse_internal(bytes)
                .map(Some)
                .map_err(|error| error.to_js()),
            None => Ok(None),
        }
    }
}

impl WorkbookHandle {
    fn calculate(&mut self, options: Option<JsValue>, profiled: bool) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let options_json = match options {
                Some(value) if !value.is_undefined() && !value.is_null() => {
                    Some(js_to_json(value)?)
                }
                _ => None,
            };
            let environment_json = options_json
                .as_ref()
                .and_then(|value| value.as_object())
                .and_then(|object| object.get("environment"));
            let mut environment = mock_environment_from_json(environment_json)?;
            let registry = FunctionRegistry::with_builtins();
            let mut evaluator = WorkbookEvaluator::new(
                self.document.workbook(),
                &registry,
                &mut environment,
                self.document.limits(),
            );
            let map_error = |error| map_facade(teburu::FacadeError::Evaluation(error));
            let (evaluation, profile) = if profiled {
                let (out, p) = evaluator.evaluate_profiled(&now_ms).map_err(map_error)?;
                (
                    out,
                    Some(
                        json!({"formulas":p.formulas,"dependencies":p.dependencies,"passes":p.passes,
                    "prepareMs":p.prepare_ms,"totalMs":p.total_ms,"functions":p.functions,
                    "parseMs":p.parse_ms,"graphMs":p.graph_ms,"templateHits":p.template_hits,
                    "lookupHits":p.lookup_hits,"lookupBuilds":p.lookup_builds,"sumHits":p.sum_hits,
                    "arrayCells":p.array_cells,"passStats":p.pass_stats,"exclusiveMs":p.exclusive_ms}),
                    ),
                )
            } else {
                (evaluator.evaluate_all().map_err(map_error)?, None)
            };
            let diagnostics = diagnostics_json(&evaluation.diagnostics)?;
            let mut summary = json!({
                "evaluatedCells": evaluation.len(),
                "spills": evaluation.spills.len(),
                "diagnostics": diagnostics,
            });
            if let Some(p) = profile {
                summary["profile"] = p;
            }
            self.evaluation = Some(evaluation);
            Ok(summary)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }
    fn import_internal(bytes: &[u8], options: Option<JsValue>) -> Result<Self, WasmError> {
        let limits = parse_import_limits(options)?;
        let imported =
            ImportedWorkbook::from_bytes_with_limits(bytes, &limits).map_err(map_facade)?;
        let info = imported.info().clone();
        let document = imported.into_document();
        Ok(Self::from_document(document, Some(info)))
    }

    fn from_bundle_json_internal(json: &str) -> Result<Self, WasmError> {
        let restored = import_bundle_json(json).map_err(map_facade)?;
        let document = restored
            .into_document()
            .map_err(|error| map_facade(teburu::FacadeError::Bundle(error)))?;
        Ok(Self::from_document(document, None))
    }

    fn from_bundle_zip_internal(bytes: &[u8]) -> Result<Self, WasmError> {
        let restored = import_bundle_zip_bytes(bytes).map_err(map_facade)?;
        let document = restored
            .into_document()
            .map_err(|error| map_facade(teburu::FacadeError::Bundle(error)))?;
        Ok(Self::from_document(document, None))
    }

    fn from_document(document: WorkbookDocument, info: Option<OoxmlInfo>) -> Self {
        Self {
            document,
            info,
            graph: None,
            graph_diagnostics: Vec::new(),
            evaluation: None,
            import_profile: None,
            #[cfg(feature = "full-functions")]
            styles: None,
            last_emit_report: None,
        }
    }

    fn invalidate_caches(&mut self) {
        self.graph = None;
        self.graph_diagnostics.clear();
        self.evaluation = None;
        self.last_emit_report = None;
    }

    fn ensure_graph(&mut self) -> Vec<Diagnostic> {
        if self.graph.is_none() {
            let result = WorkbookGraph::from_document(&self.document);
            self.graph_diagnostics = result.diagnostics;
            self.graph = Some(result.graph);
        }
        self.graph_diagnostics.clone()
    }

    fn node_traversal_json<F>(&mut self, id: &str, query: F) -> Result<JsValue, JsValue>
    where
        F: FnOnce(&WorkbookGraph, &NodeId) -> Vec<NodeId>,
    {
        let result = (|| -> Result<JsonValue, WasmError> {
            let node_id = NodeId::parse(id).map_err(|error| {
                WasmError::invalid_argument(format!("invalid node id: {error}"))
            })?;
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            let nodes = query(graph, &node_id);
            Ok(json!(
                nodes.iter().map(ToString::to_string).collect::<Vec<_>>()
            ))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }
}

fn parse_cell_addr(cell: &str) -> Result<CellAddr, WasmError> {
    CellAddr::parse_a1(cell).map_err(|error| {
        WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
    })
}

fn find_sheet<'a>(
    workbook: &'a WorkbookHandle,
    sheet: &str,
) -> Result<&'a teburu::teburu_core::sheet::Sheet, WasmError> {
    workbook
        .document
        .workbook()
        .sheet_by_name(sheet)
        .ok_or_else(|| WasmError::not_found(format!("unknown sheet {sheet:?}")))
}

#[cfg(feature = "full-functions")]
fn style_tables(styles: &teburu::teburu_ooxml::styles::CellStyles) -> Result<JsValue, JsValue> {
    use teburu::teburu_ooxml::styles::Color;
    fn color(c: &Option<Color>) -> JsonValue {
        c.as_ref().map_or(
            JsonValue::Null,
            |c| json!({"rgb":c.rgb,"theme":c.theme,"indexed":c.indexed,"tint":c.tint}),
        )
    }
    let fonts: Vec<_> = styles
        .fonts
        .iter()
        .map(|f| {
            json!({
                "name":f.name,"size":f.size,"bold":f.bold,"italic":f.italic,
                "underline":f.underline,"strike":f.strike,"color":color(&f.color)
            })
        })
        .collect();
    let borders: Vec<_> = styles
        .borders
        .iter()
        .map(|b| {
            b.each_ref()
                .map(|edge| json!({"style":edge.style,"color":color(&edge.color)}))
        })
        .collect();
    let formats: Vec<_> = styles
        .formats
        .iter()
        .map(|f| {
            json!({
                "font":f.font,"fill":f.fill,"border":f.border,"number":f.number,
                "horizontal":f.horizontal,"vertical":f.vertical,"wrap":f.wrap
            })
        })
        .collect();
    json_to_js(json!({"fonts":fonts,"borders":borders,"formats":formats,
            "fills":styles.fills.iter().map(color).collect::<Vec<_>>(),
            "numbers":styles.numbers,"theme":styles.theme}))
    .map_err(|error| error.to_js())
}

fn cell_json(workbook: &WorkbookHandle, sheet: &str, cell: &str) -> Result<JsonValue, WasmError> {
    let addr = parse_cell_addr(cell)?;
    let worksheet = find_sheet(workbook, sheet)?;
    let Some(cell_ref) = worksheet.data().get_compact(addr) else {
        return Ok(json!({
            "sheet": sheet,
            "cell": addr.to_a1(),
            "content": "empty",
            "styleIndex": null,
            "cached": null,
            "value": output_value_json(&OutputValue::Empty)?,
            "formula": null,
            "formulaKind": null,
        }));
    };
    let (content, formula, formula_kind, cached) = match cell_ref.content() {
        teburu::teburu_core::sheet::CellContent::Value(value) => (
            "value",
            None,
            None,
            Some(output_value_json(&raw_output_from_cell(value))?),
        ),
        teburu::teburu_core::sheet::CellContent::Formula(formula) => (
            "formula",
            Some(formula.raw_text().to_owned()),
            Some(formula.kind().name().to_owned()),
            formula.cached_value().map(|value| {
                output_value_json(&raw_output_from_cell(value)).unwrap_or(JsonValue::Null)
            }),
        ),
    };
    let effective = cell_output(workbook, worksheet.id(), addr, cell_ref.cached_value())?;
    Ok(json!({
        "sheet": sheet,
        "cell": addr.to_a1(),
        "content": content,
        "styleIndex": cell_ref.style_index(),
        "value": effective,
        "formula": formula,
        "formulaKind": formula_kind,
        "cached": cached,
    }))
}

fn cell_output(
    workbook: &WorkbookHandle,
    sheet_id: &teburu::teburu_core::ids::SheetId,
    addr: CellAddr,
    cached: Option<&teburu::teburu_core::value::CellValue>,
) -> Result<JsonValue, WasmError> {
    if let Some(evaluation) = &workbook.evaluation
        && let Some(value) = evaluation.cell_value(sheet_id, addr)
    {
        let output = raw_output_from_calc(value)
            .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
        return output_value_json(&output);
    }
    output_value_json(&cached.map_or(OutputValue::Empty, raw_output_from_cell))
}

fn effective_cell_value_json(
    workbook: &WorkbookHandle,
    sheet: &str,
    cell: &str,
) -> Result<JsonValue, WasmError> {
    let addr = parse_cell_addr(cell)?;
    let worksheet = find_sheet(workbook, sheet)?;
    let cell = worksheet.data().get_compact(addr);
    cell_output(
        workbook,
        worksheet.id(),
        addr,
        cell.as_ref().and_then(|c| c.cached_value()),
    )
}

fn info_json(workbook: &WorkbookHandle) -> Result<JsonValue, WasmError> {
    let mut value = json!({
        "format": workbook.info.as_ref().map(|info| json!({
            "kind": ooxml_kind(info.kind()),
            "namespace": namespace_name(info.namespace_flavor()),
            "extension": info.extension_hint(),
            "workbookPart": info.workbook_part().as_str(),
            "contentType": info.workbook_content_type(),
        })),
        "revision": workbook.document.revision().get(),
        "workbookId": workbook.document.workbook().id().as_str(),
        "f0Eligible": workbook.document.is_f0_eligible(),
        "readiness": workbook.document.emission_readiness().as_str(),
        "capabilities": capabilities_json(workbook)?,
        "fidelity": fidelity_json(workbook)?,
        "diagnostics": diagnostics_json(workbook.document.diagnostics())?,
        "sheetCount": workbook.document.workbook().sheets().len(),
        "cellCount": workbook.document.workbook().cell_count(),
        "hasVbaProject": workbook.document.package().vba_project_bytes().is_some(),
    });
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "sheets".to_owned(),
            json!(
                workbook
                    .document
                    .workbook()
                    .sheets()
                    .iter()
                    .map(|sheet| json!({
                        "id": sheet.id().as_str(),
                        "name": sheet.name().as_str(),
                        "kind": sheet.kind().as_str(),
                        "visibility": sheet.visibility().as_str(),
                        "cellCount": sheet.cell_count(),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
    }
    Ok(value)
}

fn capabilities_json(workbook: &WorkbookHandle) -> Result<JsonValue, WasmError> {
    let technical = &workbook.document.capabilities();
    let mut value = json!({
        "hasVbaProject": technical.has_vba_project,
        "hasExternalLinks": technical.has_external_links,
        "hasTables": technical.has_tables,
        "hasDefinedNames": technical.has_defined_names,
        "hasSharedFormulas": technical.has_shared_formulas,
        "hasArrayFormulas": technical.has_array_formulas,
        "hasDynamicArrayFormulas": technical.has_dynamic_array_formulas,
        "hasDataTableFormulas": technical.has_data_table_formulas,
        "hasNonWorksheetSheets": technical.has_non_worksheet_sheets,
        "hasHiddenSheets": technical.has_hidden_sheets,
    });
    if let (Some(info), Some(object)) = (&workbook.info, value.as_object_mut()) {
        let caps = info.capabilities();
        let ooxml = json!({
            "partCount": caps.part_count,
            "relationshipPartCount": caps.relationship_part_count,
            "worksheetCount": caps.worksheet_count,
            "hasVbaProject": caps.has_vba_project,
            "hasExternalLinks": caps.has_external_links,
            "hasTables": caps.has_tables,
            "hasCharts": caps.has_charts,
            "hasDrawings": caps.has_drawings,
            "hasPivotTables": caps.has_pivot_tables,
            "hasPivotCaches": caps.has_pivot_caches,
            "hasSlicers": caps.has_slicers,
            "hasConnections": caps.has_connections,
            "hasQueryTables": caps.has_query_tables,
            "hasComments": caps.has_comments,
            "hasThreadedComments": caps.has_threaded_comments,
            "hasSignatures": caps.has_signatures,
            "hasCustomXml": caps.has_custom_xml,
            "hasActiveX": caps.has_active_x,
            "hasWebExtensions": caps.has_web_extensions,
            "opaqueParts": caps.opaque_parts.iter().map(teburu::teburu_core::PartName::as_str).collect::<Vec<_>>(),
            "opaquePartCount": caps.opaque_part_count(),
            "hasOpaqueParts": caps.has_opaque_parts(),
        });
        object.insert("ooxml".to_owned(), ooxml);
    }
    Ok(value)
}

fn fidelity_json(workbook: &WorkbookHandle) -> Result<JsonValue, WasmError> {
    let fidelity = workbook.document.fidelity();
    Ok(json!({
        "opaqueFeatures": fidelity.opaque_features(),
        "editBlockers": fidelity.edit_blockers(),
        "notes": fidelity.notes(),
        "blocksEdits": fidelity.blocks_edits(),
    }))
}

fn emission_report_json(emitted: &teburu::teburu_ooxml::EmittedWorkbook) -> JsonValue {
    let report = emitted.report();
    json!({
        "bytes": emitted.len(),
        "f0ByteIdentical": report.f0_byte_identical,
        "outputEqualsOriginal": report.output_equals_original,
        "passThrough": report.pass_through,
        "originalArchiveSha256": report.original_archive_sha256,
        "outputSha256": report.output_sha256,
        "modifiedParts": report.modified_parts.iter().map(|part| json!({
            "part": part.part,
            "kind": part.kind.as_str(),
            "beforeSha256": part.before_sha256,
            "afterSha256": part.after_sha256,
        })).collect::<Vec<_>>(),
        "removedParts": report.removed_parts,
        "changedCells": report.changed_cells.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "preservedOpaqueFeatures": report.preserved_opaque_features,
        "notes": report.notes,
        "warnings": report.warnings,
        "vbaProjectPreserved": report.vba_project_preserved,
        "vbaProjectSha256": report.vba_project_sha256,
        "calcMetadataUpdated": report.calc_metadata_updated,
        "calcChainRemoved": report.calc_chain_removed,
        "recalcMarked": report.recalc_marked,
        "excelAcceptanceVerified": report.excel_acceptance_verified,
    })
}

pub(crate) fn node_json(node: &Node) -> JsonValue {
    json!({
        "id": node.id.to_string(),
        "kind": node.kind.as_str(),
        "label": node.label,
        "properties": properties_json(&node.properties),
    })
}

pub(crate) fn edge_json(edge: &Edge) -> JsonValue {
    json!({
        "id": edge.id.to_string(),
        "from": edge.from.to_string(),
        "to": edge.to.to_string(),
        "kind": edge.kind.as_str(),
        "ordinal": edge.ordinal,
        "properties": properties_json(&edge.properties),
    })
}

pub(crate) fn properties_json(properties: &BTreeMap<String, GraphValue>) -> JsonValue {
    let mut map = serde_json::Map::new();
    for (key, value) in properties {
        map.insert(key.clone(), graph_value_json(value));
    }
    JsonValue::Object(map)
}

pub(crate) fn graph_value_json(value: &GraphValue) -> JsonValue {
    match value {
        GraphValue::Null => JsonValue::Null,
        GraphValue::Bool(flag) => JsonValue::Bool(*flag),
        GraphValue::Int(integer) => json!(*integer),
        GraphValue::Number(number) => {
            serde_json::Number::from_f64(*number).map_or(JsonValue::Null, JsonValue::Number)
        }
        GraphValue::String(text) => JsonValue::String(text.clone()),
        GraphValue::Array(items) => JsonValue::Array(items.iter().map(graph_value_json).collect()),
        GraphValue::Map(entries) => {
            let mut map = serde_json::Map::new();
            for (key, value) in entries {
                map.insert(key.clone(), graph_value_json(value));
            }
            JsonValue::Object(map)
        }
    }
}

fn ooxml_kind(kind: OoxmlWorkbookKind) -> &'static str {
    match kind {
        OoxmlWorkbookKind::Xlsx => "xlsx",
        OoxmlWorkbookKind::Xlsm => "xlsm",
        OoxmlWorkbookKind::Xltx => "xltx",
        OoxmlWorkbookKind::Xltm => "xltm",
    }
}

fn namespace_name(flavor: NamespaceFlavor) -> &'static str {
    match flavor {
        NamespaceFlavor::Transitional => "transitional",
        NamespaceFlavor::Strict => "strict",
        NamespaceFlavor::Unknown => "unknown",
    }
}

/// Converts a JS object `{path: Uint8Array}` to a `BTreeMap`.
pub(crate) fn js_byte_map_to_btree(
    value: &JsValue,
) -> Result<BTreeMap<String, Vec<u8>>, WasmError> {
    if !value.is_object() || js_sys::Array::is_array(value) {
        return Err(WasmError::invalid_argument(
            "expected an object mapping entry paths to Uint8Array values",
        ));
    }
    let keys = js_sys::Object::keys(&js_sys::Object::from(value.clone()));
    let mut map = BTreeMap::new();
    for index in 0..keys.length() {
        let key_value = keys.get(index);
        let Some(key) = key_value.as_string() else {
            continue;
        };
        let entry = js_sys::Reflect::get(value, &key_value).map_err(|error| {
            WasmError::invalid_argument(crate::util::js_value_to_string(&error))
        })?;
        if entry.is_string() {
            let Some(text) = entry.as_string() else {
                return Err(WasmError::invalid_argument(
                    "entry path value must be a string or Uint8Array",
                ));
            };
            map.insert(key, text.into_bytes());
        } else if js_sys::ArrayBuffer::is_view(&entry)
            || entry.is_instance_of::<js_sys::ArrayBuffer>()
        {
            let bytes = js_sys::Uint8Array::new(&entry).to_vec();
            map.insert(key, bytes);
        } else if js_sys::Array::is_array(&entry) {
            let array = js_sys::Array::from(&entry);
            let mut bytes = Vec::with_capacity(array.length() as usize);
            for item in array.iter() {
                let number = item.as_f64().ok_or_else(|| {
                    WasmError::invalid_argument("byte array entries must be numbers")
                })?;
                bytes.push(number as u8);
            }
            map.insert(key, bytes);
        } else {
            return Err(WasmError::invalid_argument(format!(
                "entry {key:?} must be a Uint8Array, byte array, or string"
            )));
        }
    }
    Ok(map)
}

/// Converts a `BTreeMap<String, Vec<u8>>` to a JS object `{path: Uint8Array}`.
pub(crate) fn btree_byte_map_to_js(map: &BTreeMap<String, Vec<u8>>) -> Result<JsValue, WasmError> {
    let object = js_sys::Object::new();
    for (key, bytes) in map {
        let array = js_sys::Uint8Array::from(bytes.as_slice());
        js_sys::Reflect::set(&object, &JsValue::from_str(key), &array).map_err(|error| {
            WasmError::invalid_argument(crate::util::js_value_to_string(&error))
        })?;
    }
    Ok(object.into())
}
