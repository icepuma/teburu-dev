//! `Workbook` facade: import, inspection, graph queries, edits, recalculation,
//! lossless bundle export/import, and emission.
//!
//! All behavior delegates to the `teburu` facade crates; this module only
//! adapts JavaScript values to the Rust API and converts results directly to
//! JS objects without unnecessary intermediate `serde_json::Value` trees.

mod calculation;
mod graph;
mod metadata;
#[cfg(test)]
mod tests;

use metadata::{
    CapabilitiesView, EmitReportView, FidelityView, WorkbookInfoView, btree_byte_map_to_js,
    js_byte_map_to_btree,
};
#[cfg(feature = "runtime")]
pub(crate) use metadata::{EdgeView, NodeView};

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::Serialize;
use teburu::bundle::{
    export_bundle_json, export_bundle_json_bytes, export_bundle_ndjson, export_bundle_zip_bytes,
    export_graph_only_json, import_bundle_json, import_bundle_zip_bytes,
};
use teburu::teburu_calc::{WorkbookEvaluation, WorkbookSession};
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::diagnostic::Diagnostic;
use teburu::teburu_core::document::{CellEdit, WorkbookDocument};
use teburu::teburu_core::ids::{NodeId, SheetId};
use teburu::teburu_core::sheet::{Formula, Sheet};
use teburu::teburu_core::value::CellValue;
use teburu::teburu_graph::WorkbookGraph;
use teburu::teburu_ooxml::OoxmlInfo;
use teburu::workbook::ImportedWorkbook;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::*;

use crate::error::{WasmError, map_bundle, map_document, map_facade, map_ooxml};
use crate::util::{
    WireOutputValue, diagnostics_to_js, parse_import_limits, scalar_cell_value_from_js,
    to_js_serializable,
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
    /// Results from before an edit or a failed calculation, without edited cells.
    previous: Option<WorkbookEvaluation>,
    session: Option<Box<WorkbookSession<'static>>>,
    import_profile: Option<teburu::teburu_ooxml::ImportProfile>,
    /// Per-sheet cached shared-formula master lookup tables, cleared on edits.
    shared_formulas: RefCell<BTreeMap<SheetId, calculation::SharedFormulaCache>>,
    #[cfg(feature = "full-functions")]
    styles: Option<teburu::teburu_ooxml::styles::CellStyles>,
    last_emit_report: Option<EmitReportView>,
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportProfileView<'a> {
    zip_ms: f64,
    shared_strings_ms: f64,
    worksheets_ms: &'a [f64],
    total_ms: f64,
    direct_cells: u64,
    compact_ms: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotView<'a> {
    revision: u64,
    workbook_id: &'a str,
    sheet_names: Vec<&'a str>,
    sheet_count: usize,
    cell_count: u64,
    f0_eligible: bool,
    dirty: bool,
    readiness: &'a str,
    has_vba_project: bool,
    evaluated: bool,
    evaluated_cells: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CellEditOutcomeView {
    applied: bool,
    unchanged: bool,
    revision: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CellSnapshotView<'a> {
    sheet: &'a str,
    cell: String,
    content: &'static str,
    style_index: Option<u32>,
    value: WireOutputValue,
    formula: Option<String>,
    formula_kind: Option<&'static str>,
    cached: Option<WireOutputValue>,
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
                .map_err(|e| map_ooxml(e).to_js())?;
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
        to_js_serializable(&ImportProfileView {
            zip_ms: p.zip_ms,
            shared_strings_ms: p.shared_strings_ms,
            worksheets_ms: &p.worksheets_ms,
            total_ms: p.total_ms,
            direct_cells: p.direct_cells,
            compact_ms: p.compact_ms,
        })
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
            let document = restored.into_document().map_err(map_bundle)?;
            Ok(Self::from_document(document, None))
        })();
        result.map_err(|error| error.to_js())
    }

    /// Returns the format/capability/fidelity/diagnostics snapshot.
    #[wasm_bindgen(js_name = "info")]
    pub fn info_js(&self) -> Result<JsValue, JsValue> {
        to_js_serializable(&WorkbookInfoView::from_handle(self)).map_err(|error| error.to_js())
    }

    /// Returns the OOXML capability report.
    #[wasm_bindgen(js_name = "capabilities")]
    pub fn capabilities(&self) -> Result<JsValue, JsValue> {
        to_js_serializable(&CapabilitiesView::from_handle(self)).map_err(|error| error.to_js())
    }

    /// Returns the fidelity report (opaque features, edit blockers, notes).
    #[wasm_bindgen(js_name = "fidelity")]
    pub fn fidelity(&self) -> Result<JsValue, JsValue> {
        to_js_serializable(&FidelityView::from_handle(self)).map_err(|error| error.to_js())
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
        diagnostics_to_js(&diagnostics).map_err(|error| error.to_js())
    }

    /// Returns import diagnostics as `DiagnosticDto` objects.
    #[wasm_bindgen(js_name = "diagnostics")]
    pub fn diagnostics(&self) -> Result<JsValue, JsValue> {
        diagnostics_to_js(self.document.diagnostics()).map_err(|error| error.to_js())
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
        .map_err(|error| map_ooxml(error).to_js())?;
        metadata::style_tables(&styles)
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
                .map_err(|e| map_ooxml(e).to_js())?,
            )
        };
        metadata::style_tables(&styles.select(indices))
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
        to_js_serializable(&names).map_err(|error| error.to_js())
    }

    /// Returns a compact snapshot summary of the workbook handle.
    #[wasm_bindgen(js_name = "snapshot")]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        let workbook = self.document.workbook();
        let workbook_id = workbook.id().to_text();
        let view = SnapshotView {
            revision: self.document.revision().get(),
            workbook_id: workbook_id.as_str(),
            sheet_names: workbook
                .sheets()
                .iter()
                .map(|sheet| sheet.name().as_str())
                .collect(),
            sheet_count: workbook.sheets().len(),
            cell_count: workbook.cell_count(),
            f0_eligible: self.document.is_f0_eligible(),
            dirty: self.document.is_dirty(),
            readiness: self.document.emission_readiness().as_str(),
            has_vba_project: self.document.package().vba_project_bytes().is_some(),
            evaluated: self.current_evaluation().is_some(),
            evaluated_cells: self
                .current_evaluation()
                .map_or(0, teburu::teburu_calc::WorkbookEvaluation::len),
        };
        to_js_serializable(&view).map_err(|error| error.to_js())
    }

    /// Returns a cell descriptor (`value`, `formula`, `formulaKind`, `cached`).
    #[wasm_bindgen(js_name = "cell")]
    pub fn cell(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        cell_view(self, sheet, cell)
            .and_then(|view| to_js_serializable(&view))
            .map_err(|error| error.to_js())
    }

    /// Reads up to 1024 stored or spilled cells in row order, strictly after the optional cursor.
    /// Each row contains address, effective value, raw formula and style index.
    #[wasm_bindgen(js_name = "readCells")]
    pub fn read_cells(
        &self,
        sheet: &str,
        range: &str,
        after: Option<String>,
    ) -> Result<JsValue, JsValue> {
        self.read_cells_rows(sheet, range, after)
            .and_then(|rows| to_js_serializable(&rows))
            .map_err(|error| error.to_js())
    }

    /// Returns the effective value of a cell as an `OutputValueDto` object.
    ///
    /// Uses the last recalculation result when available, otherwise the cell
    /// value / cached formula value. After an edit or a failed calculation, other
    /// cells keep their last results. `snapshot().evaluated` is then false.
    #[wasm_bindgen(js_name = "getValue")]
    pub fn get_value(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        effective_cell_value(self, sheet, cell)
            .and_then(|value| to_js_serializable(&value))
            .map_err(|error| error.to_js())
    }

    /// Returns the raw (or translated shared-follower) formula text for a cell, or `undefined`.
    #[wasm_bindgen(js_name = "getFormula")]
    pub fn get_formula(&self, sheet: &str, cell: &str) -> Result<Option<String>, JsValue> {
        let addr = parse_cell_addr(cell).map_err(|error| error.to_js())?;
        let worksheet = find_sheet(self, sheet).map_err(|error| error.to_js())?;
        Ok(worksheet
            .cell(addr)
            .and_then(|cell| cell.formula())
            .map(|formula| self.display_formula_text(worksheet, addr, formula)))
    }

    /// Sets a scalar cell value (committed edit, advances revision).
    #[wasm_bindgen(js_name = "setValue")]
    pub fn set_value(
        &mut self,
        sheet: &str,
        cell: &str,
        value: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<CellEditOutcomeView, WasmError> {
            let date_system = self.document.workbook().calc_settings().date_system();
            let cell_value = scalar_cell_value_from_js(value, date_system)?;
            self.set_cell_value_internal(sheet, cell, cell_value)
        })();
        result
            .and_then(|outcome| to_js_serializable(&outcome))
            .map_err(|error| error.to_js())
    }

    /// Sets a normal formula on a cell (committed edit, advances revision).
    #[wasm_bindgen(js_name = "setFormula")]
    pub fn set_formula(
        &mut self,
        sheet: &str,
        cell: &str,
        formula: &str,
    ) -> Result<JsValue, JsValue> {
        self.set_formula_internal(sheet, cell, formula)
            .and_then(|outcome| to_js_serializable(&outcome))
            .map_err(|error| error.to_js())
    }

    /// Clears a cell (committed edit, advances revision).
    #[wasm_bindgen(js_name = "clearCell")]
    pub fn clear_cell(&mut self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        self.clear_cell_internal(sheet, cell)
            .and_then(|outcome| to_js_serializable(&outcome))
            .map_err(|error| error.to_js())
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

    /// Collect anonymous timings. Set `incremental` to reuse a session after scalar edits.
    #[wasm_bindgen(js_name=recalculateProfiled)]
    pub fn recalculate_profiled(&mut self, options: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.calculate(options, true)
    }

    /// Returns a computed/cached cell value as `OutputValueDto` (or `empty`).
    #[wasm_bindgen(js_name = "computedValue")]
    pub fn computed_value(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        effective_cell_value(self, sheet, cell)
            .and_then(|value| to_js_serializable(&value))
            .map_err(|error| error.to_js())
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
        let report = EmitReportView::from_emitted(&emitted);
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
        match &self.last_emit_report {
            Some(report) => to_js_serializable(report).map_err(|error| error.to_js()),
            None => Ok(JsValue::NULL),
        }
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

    /// Parses the workbook's read-only `vbaProject.bin`, or returns `undefined`.
    #[cfg(feature = "vba")]
    #[wasm_bindgen(js_name = "vbaProject")]
    pub fn vba_project(&self) -> Result<Option<crate::vba::VbaProjectHandle>, JsValue> {
        match self.document.package().vba_project_bytes() {
            Some(bytes) => crate::vba::VbaProjectHandle::parse_internal_with_limits(
                bytes,
                self.document.limits(),
            )
            .map(Some)
            .map_err(|error| error.to_js()),
            None => Ok(None),
        }
    }
}

impl WorkbookHandle {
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
        let document = restored.into_document().map_err(map_bundle)?;
        Ok(Self::from_document(document, None))
    }

    fn from_bundle_zip_internal(bytes: &[u8]) -> Result<Self, WasmError> {
        let restored = import_bundle_zip_bytes(bytes).map_err(map_facade)?;
        let document = restored.into_document().map_err(map_bundle)?;
        Ok(Self::from_document(document, None))
    }

    fn from_document(document: WorkbookDocument, info: Option<OoxmlInfo>) -> Self {
        Self {
            document,
            info,
            graph: None,
            graph_diagnostics: Vec::new(),
            evaluation: None,
            previous: None,
            session: None,
            import_profile: None,
            shared_formulas: RefCell::new(BTreeMap::new()),
            #[cfg(feature = "full-functions")]
            styles: None,
            last_emit_report: None,
        }
    }

    fn invalidate_caches(&mut self) {
        self.graph = None;
        self.graph_diagnostics.clear();
        self.evaluation = None;
        self.previous = None;
        self.session = None;
        self.shared_formulas.get_mut().clear();
        self.last_emit_report = None;
    }

    fn display_formula_text(&self, sheet: &Sheet, addr: CellAddr, formula: &Formula) -> String {
        if !formula.is_empty_text() {
            return formula.raw_text().to_owned();
        }
        let mut caches = self.shared_formulas.borrow_mut();
        let cache = caches.entry(sheet.id().clone()).or_default();
        cache.display_formula_text(sheet, addr, formula, self.document.limits())
    }

    /// Drops derived state after a committed edit. Keeps the session if the
    /// edit does not touch a formula and the session accepts the same change.
    fn mirror_edit(
        &mut self,
        sheet: &SheetId,
        cell: &str,
        apply: impl FnOnce(&mut WorkbookSession<'static>, CellAddr) -> bool,
    ) {
        let mut session = self.session.take();
        let previous = self.evaluation.take().or_else(|| self.previous.take());
        self.invalidate_caches();
        let Ok(addr) = CellAddr::parse_a1(cell) else {
            return;
        };
        if let Some(active) = &mut session
            && active.graph().node_id(sheet, addr).is_none()
            && apply(active, addr)
        {
            self.session = session;
            return;
        }
        self.previous = session.map(|s| s.into_evaluation()).or(previous);
        self.forget_result(&(sheet.clone(), addr));
    }

    fn set_cell_value_internal(
        &mut self,
        sheet: &str,
        cell: &str,
        cell_value: CellValue,
    ) -> Result<CellEditOutcomeView, WasmError> {
        let sheet_id = find_sheet(self, sheet)?.id().clone();
        let outcome = self
            .document
            .apply_a1_edit(&sheet_id, cell, CellEdit::SetValue(cell_value.clone()))
            .map_err(map_document)?;
        if outcome.is_applied() {
            self.mirror_edit(&sheet_id, cell, |session, addr| {
                session.set_cell_value(&sheet_id, addr, cell_value).is_ok()
            });
        }
        Ok(CellEditOutcomeView {
            applied: outcome.is_applied(),
            unchanged: outcome.is_unchanged(),
            revision: self.document.revision().get(),
        })
    }

    fn set_formula_internal(
        &mut self,
        sheet: &str,
        cell: &str,
        formula: &str,
    ) -> Result<CellEditOutcomeView, WasmError> {
        if formula.trim().is_empty() {
            return Err(WasmError::invalid_argument("formula text cannot be empty"));
        }
        let text = if formula.starts_with('=') {
            formula.to_owned()
        } else {
            format!("={formula}")
        };
        let sheet_id = find_sheet(self, sheet)?.id().clone();
        let outcome = self
            .document
            .apply_a1_edit(&sheet_id, cell, CellEdit::SetFormula(Formula::normal(text)))
            .map_err(map_document)?;
        if outcome.is_applied() {
            self.mirror_edit(&sheet_id, cell, |_, _| false);
        }
        Ok(CellEditOutcomeView {
            applied: outcome.is_applied(),
            unchanged: outcome.is_unchanged(),
            revision: self.document.revision().get(),
        })
    }

    fn clear_cell_internal(
        &mut self,
        sheet: &str,
        cell: &str,
    ) -> Result<CellEditOutcomeView, WasmError> {
        let sheet_id = find_sheet(self, sheet)?.id().clone();
        let outcome = self
            .document
            .apply_a1_edit(&sheet_id, cell, CellEdit::Clear)
            .map_err(map_document)?;
        if outcome.is_applied() {
            self.mirror_edit(&sheet_id, cell, |session, addr| {
                session.clear_cell(&sheet_id, addr).is_ok()
            });
        }
        Ok(CellEditOutcomeView {
            applied: outcome.is_applied(),
            unchanged: outcome.is_unchanged(),
            revision: self.document.revision().get(),
        })
    }

    fn ensure_graph(&mut self) -> Vec<Diagnostic> {
        if self.graph.is_none() {
            let result = WorkbookGraph::from_document(&self.document);
            self.graph_diagnostics = result.diagnostics;
            self.graph = Some(result.graph);
        }
        self.graph_diagnostics.clone()
    }

    fn node_traversal_js<F>(&mut self, id: &str, query: F) -> Result<JsValue, JsValue>
    where
        F: FnOnce(&WorkbookGraph, &NodeId) -> Vec<NodeId>,
    {
        let result = (|| -> Result<Vec<String>, WasmError> {
            let node_id = NodeId::parse(id).map_err(|error| {
                WasmError::invalid_argument(format!("invalid node id: {error}"))
            })?;
            let _ = self.ensure_graph();
            let graph = self
                .graph
                .as_ref()
                .ok_or_else(|| WasmError::invalid_state("graph is unavailable"))?;
            let nodes = query(graph, &node_id);
            Ok(nodes.iter().map(ToString::to_string).collect())
        })();
        result
            .and_then(|nodes| to_js_serializable(&nodes))
            .map_err(|error| error.to_js())
    }
}

fn parse_cell_addr(cell: &str) -> Result<CellAddr, WasmError> {
    CellAddr::parse_a1(cell).map_err(|error| {
        WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
    })
}

fn find_sheet<'a>(workbook: &'a WorkbookHandle, sheet: &str) -> Result<&'a Sheet, WasmError> {
    workbook
        .document
        .workbook()
        .sheet_by_name(sheet)
        .ok_or_else(|| WasmError::not_found(format!("unknown sheet {sheet:?}")))
}

fn cell_view<'a>(
    workbook: &'a WorkbookHandle,
    sheet: &'a str,
    cell: &str,
) -> Result<CellSnapshotView<'a>, WasmError> {
    let addr = parse_cell_addr(cell)?;
    let worksheet = find_sheet(workbook, sheet)?;
    let Some(cell_ref) = worksheet.data().get_compact(addr) else {
        return Ok(CellSnapshotView {
            sheet,
            cell: addr.to_a1(),
            content: "empty",
            style_index: None,
            value: WireOutputValue::Empty,
            formula: None,
            formula_kind: None,
            cached: None,
        });
    };
    let (content, formula, formula_kind, cached) = match cell_ref.content() {
        teburu::teburu_core::sheet::CellContent::Value(value) => {
            ("value", None, None, Some(WireOutputValue::from_cell(value)))
        }
        teburu::teburu_core::sheet::CellContent::Formula(formula) => (
            "formula",
            Some(workbook.display_formula_text(worksheet, addr, formula)),
            Some(formula.kind().name()),
            formula.cached_value().map(WireOutputValue::from_cell),
        ),
    };
    let effective = cell_output(workbook, worksheet.id(), addr, cell_ref.cached_value())?;
    Ok(CellSnapshotView {
        sheet,
        cell: addr.to_a1(),
        content,
        style_index: cell_ref.style_index(),
        value: effective,
        formula,
        formula_kind,
        cached,
    })
}

fn cell_output(
    workbook: &WorkbookHandle,
    sheet_id: &SheetId,
    addr: CellAddr,
    cached: Option<&CellValue>,
) -> Result<WireOutputValue, WasmError> {
    // A value typed into a spilled cell replaces the last result there.
    let typed = cached.is_some_and(|value| !value.is_empty());
    if let Some(evaluation) = workbook.shown_evaluation()
        && !(typed
            && evaluation
                .spill_owners
                .contains_key(&(sheet_id.clone(), addr)))
        && let Some(value) = evaluation.cell_value(sheet_id, addr)
    {
        return WireOutputValue::from_calc(value);
    }
    Ok(cached.map_or(WireOutputValue::Empty, WireOutputValue::from_cell))
}

fn effective_cell_value(
    workbook: &WorkbookHandle,
    sheet: &str,
    cell: &str,
) -> Result<WireOutputValue, WasmError> {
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
