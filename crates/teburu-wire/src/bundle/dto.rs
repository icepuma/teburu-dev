//! Versioned wire DTOs for `teburu.bundle.v2`.
//!
//! These types are intentionally separate from domain types in `teburu-core`
//! and `teburu-graph`. They use `serde` derives for canonical JSON/NDJSON
//! encoding and decoding; conversions live in `convert.rs` and are explicit
//! and validated. All structs deny unknown fields so v1 decoding fails closed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::json::JsonValue;

/// Portable cell value encoding used in workbook/document DTOs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CellValueDto {
    /// Blank/empty value.
    Empty,
    /// Finite IEEE-754 number.
    Number {
        /// Numeric payload (must be finite).
        value: f64,
    },
    /// UTF-8 text value.
    Text {
        /// Text payload.
        value: String,
    },
    /// Boolean value.
    Bool {
        /// Boolean payload.
        value: bool,
    },
    /// Excel error literal encoded as its canonical display string.
    Error {
        /// Canonical Excel error literal (for example `#DIV/0!`).
        value: String,
    },
}

/// Formula-kind metadata for a formula cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FormulaKindDto {
    /// Ordinary per-cell formula.
    Normal,
    /// Shared-formula group member/master.
    Shared {
        /// Shared formula group index (`si`).
        index: u32,
        /// Optional master cell address (canonical A1).
        master: Option<String>,
        /// Optional shared range (`RangeRef` display).
        range: Option<String>,
    },
    /// Legacy array formula.
    Array {
        /// Optional array range (`RangeRef` display).
        range: Option<String>,
    },
    /// What-if data table formula.
    DataTable {
        /// Optional data-table range (`RangeRef` display).
        range: Option<String>,
        /// Whether this is a 2-D data table (`dt2D`).
        two_dimensional: bool,
        /// Whether the input cell is on the row axis (`dtr`).
        row_input: bool,
    },
    /// Dynamic-array formula/spill anchor.
    DynamicArray {
        /// Optional spill range (`RangeRef` display).
        range: Option<String>,
    },
}

/// Raw formula text, kind metadata, and optional cached value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormulaDto {
    /// Formula text exactly as stored (leading `=` preserved if present).
    pub raw_text: String,
    /// Structural formula kind.
    pub kind: FormulaKindDto,
    /// Cached formula result, if present.
    pub cached: Option<CellValueDto>,
}

/// Cell content DTO: scalar value or formula.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CellContentDto {
    /// Scalar value cell.
    Value {
        /// Scalar value.
        value: CellValueDto,
    },
    /// Formula cell.
    Formula {
        /// Formula payload.
        formula: FormulaDto,
    },
}

/// Stored cell state (content plus style/metadata indexes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellStateDto {
    /// Cell content.
    pub content: CellContentDto,
    /// Optional style index (`s` attribute).
    pub style_index: Option<u32>,
    /// Optional cell metadata index (`cm` attribute).
    pub metadata_cm: Option<u32>,
    /// Optional value metadata index (`vm` attribute).
    pub metadata_vm: Option<u32>,
}

/// One stored cell in a sheet, with its canonical A1 address.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetCellDto {
    /// Canonical A1 address (uppercase column, no `$`).
    pub address: String,
    /// Stored cell state.
    pub cell: CellStateDto,
}

/// Workbook document metadata DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkbookMetadataDto {
    /// Optional title.
    pub title: Option<String>,
    /// Optional creator/author.
    pub creator: Option<String>,
}

/// Calculation settings DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalcSettingsDto {
    /// `automatic` | `manual` | `automatic_except_tables`.
    pub mode: String,
    /// Whether iterative calculation is enabled.
    pub iterate: bool,
    /// Maximum iterative-calculation count.
    pub iterate_count: u32,
    /// Maximum iterative-calculation delta (finite, non-negative).
    pub iterate_delta: f64,
    /// Whether full recalculation is forced on load.
    pub full_calc_on_load: bool,
    /// Date system string: `1900` or `1904`.
    pub date_system: String,
}

/// Sheet DTO with kind, visibility, and row-major stored cells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetDto {
    /// Canonical sheet identifier (`sh_...`).
    pub id: String,
    /// Raw sheet name.
    pub name: String,
    /// `worksheet` | `chart_sheet` | `dialog_sheet` | `macro_sheet`.
    pub kind: String,
    /// `visible` | `hidden` | `very_hidden`.
    pub visibility: String,
    /// Stored cells in strictly ascending row-major address order.
    pub cells: Vec<SheetCellDto>,
}

/// Defined-name DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefinedNameDto {
    /// Raw defined name.
    pub name: String,
    /// `workbook` or `sheet`.
    pub scope: String,
    /// Scoped sheet id (present only for sheet scope).
    pub scope_sheet_id: Option<String>,
    /// Whether the name is hidden.
    pub hidden: bool,
    /// Whether the name is built-in.
    pub builtin: bool,
    /// Raw `refers_to` formula/reference text.
    pub refers_to: String,
    /// Optional comment.
    pub comment: Option<String>,
}

/// Table column DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableColumnDto {
    /// Model column id (non-zero).
    pub id: u32,
    /// Column name.
    pub name: String,
    /// Optional calculated-column formula.
    pub calculated_column_formula: Option<FormulaDto>,
    /// Optional totals-row aggregation function.
    pub totals_row_function: Option<String>,
    /// Optional totals-row label.
    pub totals_row_label: Option<String>,
}

/// Table (`ListObject`) DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableDto {
    /// Model table id (non-zero).
    pub id: u32,
    /// Table name.
    pub name: String,
    /// Owning sheet id.
    pub sheet_id: String,
    /// Table reference (`RangeRef` display string).
    pub reference: String,
    /// Header-row count (0 or 1).
    pub header_row_count: u32,
    /// Totals-row count (0 or 1).
    pub totals_row_count: u32,
    /// Columns in order.
    pub columns: Vec<TableColumnDto>,
}

/// External workbook link DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalLinkDto {
    /// One-based external link index.
    pub index: u32,
    /// Target URI/path text.
    pub target: String,
    /// Optional relationship id.
    pub relationship_id: Option<String>,
    /// Optional target mode (`internal` or `external`).
    pub target_mode: Option<String>,
    /// Cached external sheet names.
    pub sheet_names: Vec<String>,
}

/// Canonical semantic workbook DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkbookDto {
    /// Canonical workbook identifier (`wb_...`).
    pub id: String,
    /// Workbook metadata.
    pub metadata: WorkbookMetadataDto,
    /// Calculation settings.
    pub calc_settings: CalcSettingsDto,
    /// Sheets in tab order.
    pub sheets: Vec<SheetDto>,
    /// Defined names in insertion order.
    pub defined_names: Vec<DefinedNameDto>,
    /// Tables in insertion order.
    pub tables: Vec<TableDto>,
    /// External links in insertion order.
    pub external_links: Vec<ExternalLinkDto>,
}

/// Resource limits captured from a [`teburu_core::Limits`] value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsDto {
    /// Maximum archive input size.
    pub max_archive_bytes: u64,
    /// Maximum archive entry count.
    pub max_archive_entries: u32,
    /// Maximum individual entry size.
    pub max_entry_bytes: u64,
    /// Maximum total uncompressed size.
    pub max_uncompressed_bytes: u64,
    /// Maximum XML nesting depth.
    pub max_xml_depth: u32,
    /// Maximum sparse cells.
    pub max_cells: u64,
    /// Maximum formula depth.
    pub max_formula_depth: u32,
    /// Maximum AST nodes per formula.
    pub max_formula_ast_nodes: u32,
    /// Maximum array/spill cells.
    pub max_array_cells: u64,
    /// Maximum evaluation steps.
    pub max_eval_steps: u64,
    /// Maximum VBA steps.
    pub max_vba_steps: u64,
    /// Maximum inputs.
    pub max_inputs: u32,
    /// Maximum input payload bytes.
    pub max_input_bytes: u64,
    /// Maximum network capability requests.
    pub max_network_requests: u32,
    /// Maximum network request bytes.
    pub max_network_request_bytes: u64,
    /// Maximum network response bytes.
    pub max_network_response_bytes: u64,
    /// Maximum single virtual file bytes.
    pub max_file_bytes: u64,
    /// Maximum total virtual filesystem bytes.
    pub max_vfs_total_bytes: u64,
    /// Maximum exported bundle bytes.
    pub max_export_bytes: u64,
}

/// A committed cell change relative to the imported baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellChangeDto {
    /// Sheet id.
    pub sheet_id: String,
    /// Canonical A1 address.
    pub address: String,
    /// Baseline cell state, if present at import.
    pub baseline: Option<CellStateDto>,
    /// Current committed cell state, if present.
    pub current: Option<CellStateDto>,
}

/// A runtime input or calculation-result overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayDto {
    /// Sheet id.
    pub sheet_id: String,
    /// Canonical A1 address.
    pub address: String,
    /// `runtime_input` or `calculation_result`.
    pub kind: String,
    /// Overlay scalar value.
    pub value: CellValueDto,
}

/// Scalar computation-state value encoded with the same tagged shape as
/// stored cell values.
pub type ComputationValueDto = CellValueDto;

/// Spill-anchor metadata persisted on a cell computation record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpillAnchorDto {
    /// Canonical spill rectangle display (for example `A1:B2`).
    pub bounds: String,
    /// Array row count.
    pub rows: u32,
    /// Array column count.
    pub cols: u32,
    /// `spilled` | `obstructed` | `limit_exceeded`.
    pub status: String,
    /// First obstructing canonical A1 cell, if known.
    pub obstructed_by: Option<String>,
    /// Number of owned child cells.
    pub child_count: u64,
}

/// Persisted/overlay computation state for one cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellComputationDto {
    /// Owning sheet id (`sh_...`).
    pub sheet_id: String,
    /// Canonical A1 address.
    pub address: String,
    /// Whether the cell has authored workbook content.
    pub authored: bool,
    /// Whether a computed result is associated with the cell.
    pub computed: bool,
    /// Whether the cell is dirty in the persisted calculation state.
    pub dirty: bool,
    /// Computed scalar value when persisted; `null` when omitted.
    pub computed_value: Option<ComputationValueDto>,
    /// Sorted dependency/computation flag tags.
    pub flags: Vec<String>,
    /// Dynamic function names.
    pub dynamic_functions: Vec<String>,
    /// Volatile function names.
    pub volatile_functions: Vec<String>,
    /// Capability-gated function names.
    pub capability_functions: Vec<String>,
    /// Host/custom/VBA UDF function names.
    pub host_functions: Vec<String>,
    /// Number of unresolved dependency targets.
    pub unresolved_references: u64,
    /// Owning spill anchor sheet id when this cell is a spill child.
    pub spill_owner_sheet_id: Option<String>,
    /// Owning spill anchor A1 address when this cell is a spill child.
    pub spill_owner_address: Option<String>,
    /// Spill anchor metadata when this cell is a spill anchor.
    pub spill_anchor: Option<SpillAnchorDto>,
}

/// Resolved dynamic dependency edge persisted in computation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicDependencyDto {
    /// Dependent formula sheet id.
    pub dependent_sheet_id: String,
    /// Dependent formula canonical A1 address.
    pub dependent_address: String,
    /// Dynamic function name (`INDIRECT`/`OFFSET`).
    pub function: String,
    /// Resolved target sheet id.
    pub target_sheet_id: String,
    /// Resolved target canonical sheet name.
    pub target_sheet_name: String,
    /// Resolved target canonical range display.
    pub bounds: String,
}

/// One owned spill child cell persisted in computation state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpillChildDto {
    /// Canonical child A1 address.
    pub address: String,
    /// Persisted child value when values are persisted.
    pub value: Option<ComputationValueDto>,
}

/// Persisted spill layout for one anchor cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpillStateDto {
    /// Owning sheet id.
    pub sheet_id: String,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Anchor canonical A1 address.
    pub anchor: String,
    /// Canonical spill range display.
    pub bounds: String,
    /// Array row count.
    pub rows: u32,
    /// Array column count.
    pub cols: u32,
    /// `spilled` | `obstructed` | `limit_exceeded`.
    pub status: String,
    /// First obstructing canonical A1 cell, if known.
    pub obstructed_by: Option<String>,
    /// Owned spill children in ascending address order.
    pub children: Vec<SpillChildDto>,
}

/// Optional calculation-state persistence section (M7-02) embedded in
/// `document.computation` for full bundles. Absent in legacy v1 bundles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputationStateDto {
    /// Session/document revision associated with the calculation state.
    pub calculation_revision: u64,
    /// Monotonic calculation epoch/generation.
    pub calculation_epoch: u64,
    /// Whether the state is dirty/stale.
    pub dirty: bool,
    /// Whether `computed_value` fields carry persisted computed values.
    pub computed_values_persisted: bool,
    /// Per-cell computation state in strictly ascending `(sheet_id, address)`
    /// order.
    pub cells: Vec<CellComputationDto>,
    /// Resolved dynamic dependency edges in deterministic order.
    pub dynamic_edges: Vec<DynamicDependencyDto>,
    /// Spill layouts in deterministic anchor order.
    pub spills: Vec<SpillStateDto>,
}

/// Lossless workbook + document state stored in a full bundle manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentStateDto {
    /// Inferred baseline revision used to replay edits.
    pub baseline_revision: u64,
    /// Document limits captured from the source document.
    pub limits: LimitsDto,
    /// Canonical semantic workbook model.
    pub workbook: WorkbookDto,
    /// Committed cell changes relative to baseline, sorted by
    /// `(sheet_id, address)`.
    pub changes: Vec<CellChangeDto>,
    /// Runtime/calculation overlays, sorted by `(sheet_id, address)`.
    pub overlays: Vec<OverlayDto>,
    /// Optional persisted calculation/provenance state (M7-02); absent in
    /// legacy v1 bundles and when no computation state was attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computation: Option<ComputationStateDto>,
}

/// Capability flags DTO.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkbookCapabilitiesDto {
    /// A `vbaProject.bin` part is present.
    pub has_vba_project: bool,
    /// The workbook has external-link references.
    pub has_external_links: bool,
    /// The workbook defines tables.
    pub has_tables: bool,
    /// The workbook defines defined names.
    pub has_defined_names: bool,
    /// At least one shared formula exists.
    pub has_shared_formulas: bool,
    /// At least one legacy array formula exists.
    pub has_array_formulas: bool,
    /// At least one dynamic-array formula exists.
    pub has_dynamic_array_formulas: bool,
    /// At least one data-table formula exists.
    pub has_data_table_formulas: bool,
    /// Non-worksheet sheets are present.
    pub has_non_worksheet_sheets: bool,
    /// Hidden/very-hidden sheets are present.
    pub has_hidden_sheets: bool,
}

/// Fidelity report DTO.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FidelityReportDto {
    /// Preserved-only opaque feature tags.
    pub opaque_features: Vec<String>,
    /// Edit-blocker reasons.
    pub edit_blockers: Vec<String>,
    /// Free-form fidelity notes.
    pub notes: Vec<String>,
}

/// Diagnostic location DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DiagnosticLocationDto {
    /// Location inside a package part.
    Part {
        /// Part name.
        part: String,
        /// Optional byte offset.
        offset: Option<u64>,
    },
    /// Sheet-wide location.
    Sheet {
        /// Sheet name.
        sheet: String,
    },
    /// Cell location.
    Cell {
        /// Optional sheet name.
        sheet: Option<String>,
        /// Canonical A1 address.
        cell: String,
    },
    /// Range location.
    Range {
        /// Optional sheet name.
        sheet: Option<String>,
        /// Canonical `RangeRef` display string.
        range: String,
    },
    /// Formula byte-span location.
    FormulaSpan {
        /// Optional sheet name.
        sheet: Option<String>,
        /// Optional canonical cell address.
        cell: Option<String>,
        /// Start byte offset (inclusive).
        start: u32,
        /// End byte offset (exclusive).
        end: u32,
    },
    /// Named input location.
    Input {
        /// Input name.
        name: String,
    },
    /// Capability location.
    Capability {
        /// Capability name.
        name: String,
    },
    /// VBA source location.
    Vba {
        /// Optional module name.
        module: Option<String>,
        /// Optional procedure name.
        procedure: Option<String>,
        /// Optional one-based source line.
        line: Option<u32>,
    },
}

/// Structured diagnostic DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticDto {
    /// Stable diagnostic code.
    pub code: String,
    /// `error` | `warning` | `info`.
    pub severity: String,
    /// Diagnostic category string.
    pub category: String,
    /// Human-readable message.
    pub message: String,
    /// Primary location.
    pub primary: DiagnosticLocationDto,
    /// Related locations.
    pub related: Vec<DiagnosticLocationDto>,
    /// Explanatory notes.
    pub notes: Vec<String>,
}

/// Package entry ZIP metadata DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZipEntryMetadataDto {
    /// Uncompressed payload CRC-32.
    pub crc32: u32,
    /// Compressed payload size in bytes.
    pub compressed_size: u64,
    /// Uncompressed payload size in bytes.
    pub uncompressed_size: u64,
    /// Raw ZIP compression method code.
    pub compression_method: u16,
    /// MS-DOS modification time word.
    pub dos_time: u16,
    /// MS-DOS modification date word.
    pub dos_date: u16,
    /// General-purpose bit flags.
    pub flags: u16,
    /// Optional raw entry comment bytes in canonical Base64.
    pub comment_base64: Option<String>,
    /// Optional raw extra-field bytes in canonical Base64.
    pub extra_base64: Option<String>,
}

/// One ordered OPC package part entry referencing a content-addressed blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageEntryDto {
    /// Zero-based position in package/archive order.
    pub order: u64,
    /// Canonical package-relative part name (no leading slash).
    pub name: String,
    /// Semantic role string (`workbook`, `other:<tag>`, ...) or null.
    pub role: Option<String>,
    /// Optional content type.
    pub content_type: Option<String>,
    /// Content-addressed payload blob digest (64 lowercase hex).
    pub blob: String,
    /// Whether the part was marked dirty.
    pub dirty: bool,
    /// Preserved ZIP entry metadata.
    pub metadata: ZipEntryMetadataDto,
}

/// Metadata descriptor for one content-addressed blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlobDescriptorDto {
    /// SHA-256 digest as 64 lowercase hexadecimal characters.
    pub sha256: String,
    /// Uncompressed byte length.
    pub size: u64,
    /// Media type hint.
    pub media_type: String,
}

/// Embedded blob record used by the canonical single-file JSON encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlobRecordDto {
    /// SHA-256 digest as 64 lowercase hexadecimal characters.
    pub sha256: String,
    /// Uncompressed byte length.
    pub size: u64,
    /// Media type hint.
    pub media_type: String,
    /// Raw blob bytes encoded as strict standard padded Base64.
    pub data_base64: String,
}

/// Graph node wire record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeRecordDto {
    /// Canonical node id (`nd_...`).
    pub id: String,
    /// Node kind tag (`workbook`, `sheet`, `cell`, ...).
    pub kind: String,
    /// Deterministic human-readable label.
    pub label: String,
    /// Typed properties as canonical JSON values keyed in sorted order.
    pub properties: BTreeMap<String, JsonValue>,
}

/// Graph edge wire record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeRecordDto {
    /// Canonical edge id (`ed_...`).
    pub id: String,
    /// Source node id (`nd_...`).
    pub from: String,
    /// Target node id (`nd_...`).
    pub to: String,
    /// Edge kind tag (`contains`, `references`, ...).
    pub kind: String,
    /// Multi-edge/occurrence ordinal.
    pub ordinal: u32,
    /// Typed properties as canonical JSON values keyed in sorted order.
    pub properties: BTreeMap<String, JsonValue>,
}

/// Counts section of the bundle manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleCountsDto {
    /// Number of `package_entries` records.
    pub package_entries: u64,
    /// Number of graph node records.
    pub nodes: u64,
    /// Number of graph edge records.
    pub edges: u64,
    /// Number of unique blobs.
    pub blobs: u64,
}

/// Content hashes of canonical bundle sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleHashesDto {
    /// SHA-256 of canonical NDJSON `nodes` table bytes.
    pub nodes: String,
    /// SHA-256 of canonical NDJSON `edges` table bytes.
    pub edges: String,
    /// SHA-256 of canonical NDJSON `package_entries` table bytes.
    pub package_entries: String,
    /// SHA-256 of canonical JSON document state (null for graph-only).
    pub document: Option<String>,
    /// SHA-256 of canonical NDJSON blob-descriptor bytes.
    pub blobs: String,
}

/// Bundle kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleKindDto {
    /// Full lossless workbook bundle with package parts, blobs, and document
    /// state.
    Full,
    /// Read-only graph-only projection containing nodes/edges and minimal
    /// manifest metadata, with no blobs or workbook state.
    GraphOnly,
}

/// Canonical bundle manifest (`manifest.json` / single-file `manifest`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleManifestDto {
    /// Schema identifier, always [`super::SCHEMA_ID`].
    pub schema: String,
    /// Schema version number (currently `1`).
    pub schema_version: u32,
    /// Full or graph-only bundle kind.
    pub kind: BundleKindDto,
    /// Canonical workbook id (`wb_...`).
    pub workbook_id: String,
    /// Committed revision carried by the bundle.
    pub revision: u64,
    /// Optional source format tag (for example `xlsx`).
    pub source_format: Option<String>,
    /// SHA-256 of the original source archive when present.
    pub source_sha256: Option<String>,
    /// Blob digest of the original archive bytes for F0 pass-through.
    pub original_archive_blob: Option<String>,
    /// Section record counts.
    pub counts: BundleCountsDto,
    /// Section content hashes.
    pub hashes: BundleHashesDto,
    /// Blob descriptors sorted strictly ascending by `sha256`.
    pub blob_descriptors: Vec<BlobDescriptorDto>,
    /// Workbook capability flags.
    pub capabilities: WorkbookCapabilitiesDto,
    /// Fidelity report flags.
    pub fidelity: FidelityReportDto,
    /// Document diagnostics in deterministic order.
    pub diagnostics: Vec<DiagnosticDto>,
    /// Full bundle document/workbook state; null for graph-only projections.
    pub document: Option<DocumentStateDto>,
    /// Optional export option recording whether computed values were persisted
    /// (M7-02). Absent in legacy v1 bundles and default exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persist_computed_values: Option<bool>,
}

/// Single-file canonical JSON bundle shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleJsonDto {
    /// Manifest.
    pub manifest: BundleManifestDto,
    /// Ordered package entries.
    pub package_entries: Vec<PackageEntryDto>,
    /// Graph node records in strictly ascending node-ID order.
    pub nodes: Vec<NodeRecordDto>,
    /// Graph edge records in strictly ascending edge-ID order.
    pub edges: Vec<EdgeRecordDto>,
    /// Embedded blobs sorted strictly ascending by `sha256`.
    pub blobs: Vec<BlobRecordDto>,
}
