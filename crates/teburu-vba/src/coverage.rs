//! Documentation-derived VBA coverage inventories, validation, and dashboards.
//!
//! The checked-in JSON inventories under `crates/teburu-vba/data/` are embedded with
//! `include_str!` and validated deterministically without external crates:
//!
//! - [`language_inventory`] / [`LANGUAGE_SCHEMA`] — VBA language features,
//!   statements, operators, types, errors, and options.
//! - [`runtime_inventory`] / [`RUNTIME_SCHEMA`] — VBA runtime-library
//!   functions and byte-string variants.
//! - [`object_model_inventory`] / [`OBJECT_MODEL_SCHEMA`] — in-scope Excel
//!   workbook-automation object model members plus representability matrix.
//!
//! Every entry has a canonical name, kind, category, one of the five coverage
//! statuses, volatility/host-dependency notes, optional capability/ADR
//! references, a reason for non-supported states, and notes. Validation rejects
//! duplicate names, unknown statuses/reasons/ADRs, unattributed supported
//! builtins, and inventory/builtin drift. Dashboards are rendered
//! deterministically from the JSON so CI can check freshness.

mod dashboard;
mod inventory;
mod validation;

pub use dashboard::{
    check_checked_in_dashboards, expected_language_dashboard, expected_object_model_dashboard,
    expected_runtime_dashboard, render_dashboard,
};
pub use inventory::{language_inventory, parse_inventory_json, validate_document};
use validation::md_cell;
pub use validation::{
    audit_embedded_inventories, object_model_inventory, runtime_builtin_names, runtime_inventory,
    validate_embedded_inventories, validate_runtime_inventory,
};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Schema identifier for the language inventory document.
pub const LANGUAGE_SCHEMA: &str = "teburu.vba.language-inventory.v1";
/// Schema identifier for the runtime-library inventory document.
pub const RUNTIME_SCHEMA: &str = "teburu.vba.runtime-library-inventory.v1";
/// Schema identifier for the object-model inventory document.
pub const OBJECT_MODEL_SCHEMA: &str = "teburu.vba.object-model-inventory.v1";

/// Allowed coverage status values (exact strings used in JSON/dashboards).
pub const ALLOWED_STATUSES: &[&str] = &[
    "supported",
    "input_or_capability_request",
    "sandbox_blocked_by_adr",
    "not_started",
    "conformance_pending",
];

/// Allowed reason codes for non-supported inventory entries.
pub const ALLOWED_REASONS: &[&str] = &[
    "capability",
    "host_platform",
    "os_sandbox",
    "ui_automation",
    "com_activex",
    "structural_f3",
    "partial",
    "not_implemented",
    "parity_unverified",
    "bridge_unsupported",
];

/// Allowed ADR identifiers referenced by VBA inventory entries.
pub const ALLOWED_ADRS: &[&str] = &[
    "ADR-0007", "ADR-0009", "ADR-0014", "ADR-0016", "ADR-0018", "ADR-0022",
];

/// Object-model inventory categories required to be non-empty.
pub const OBJECT_MODEL_REQUIRED_CATEGORIES: &[&str] = &[
    "application",
    "workbook",
    "worksheet",
    "range",
    "names",
    "tables",
    "validation",
    "conditional_formatting",
    "formatting",
    "sort_filter",
    "protection",
    "shapes_charts",
    "windows",
    "comments",
    "forms_events",
    "host_objects",
    "representability_matrix",
];

/// Core object-model member names required in the inventory.
pub const OBJECT_MODEL_REQUIRED_ENTRIES: &[&str] = &[
    "Application",
    "Application.EnableEvents",
    "Workbook",
    "Workbook.BuiltinDocumentProperties",
    "Worksheets",
    "Worksheet",
    "Worksheet.Protect",
    "Worksheet.AutoFilterMode",
    "Range",
    "Range.Value",
    "Range.NumberFormat",
    "Range.Sort",
    "Range.AutoFilter",
    "Range.Validation",
    "Range.FormatConditions",
    "Range.Comment",
    "Range.AddComment",
    "Names",
    "ListObject",
    "ListObject.ListColumns",
    "ListObject.ListRows",
    "Validation",
    "FormatConditions",
    "Interior",
    "Font",
    "Borders",
    "Shapes",
    "Shapes.AddShape",
    "ChartObjects",
    "Chart",
    "Chart.ChartTitle",
    "Window",
    "Window.FreezePanes",
    "Panes",
    "Comment",
    "UserForm",
    "UserForm.Show",
    "CreateObject (allowlisted sandbox factories)",
    "GetObject",
];

/// Maximum embedded/parsed inventory JSON bytes accepted by the parser.
const MAX_INVENTORY_JSON_BYTES: usize = 16 * 1024 * 1024;
/// Maximum JSON nesting depth accepted by the parser.
const MAX_JSON_DEPTH: usize = 64;

/// Coverage status for one inventory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CoverageStatus {
    /// Implemented and covered by synthetic tests.
    Supported,
    /// Implemented through an explicit injected host capability or input request.
    InputOrCapabilityRequest,
    /// OS/COM/ActiveX/UI-automation member blocked by ADR-0007/0014/0016.
    SandboxBlockedByAdr,
    /// Baseline feature/function inventoried but not started.
    NotStarted,
    /// Implemented/documented with pending conformance or host-limited semantics.
    ConformancePending,
}

impl CoverageStatus {
    /// Returns the canonical JSON/dashboard string for the status.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::InputOrCapabilityRequest => "input_or_capability_request",
            Self::SandboxBlockedByAdr => "sandbox_blocked_by_adr",
            Self::NotStarted => "not_started",
            Self::ConformancePending => "conformance_pending",
        }
    }

    /// Parses a status string, returning `None` for unknown values.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "supported" => Some(Self::Supported),
            "input_or_capability_request" => Some(Self::InputOrCapabilityRequest),
            "sandbox_blocked_by_adr" => Some(Self::SandboxBlockedByAdr),
            "not_started" => Some(Self::NotStarted),
            "conformance_pending" => Some(Self::ConformancePending),
            _ => None,
        }
    }
}

impl fmt::Display for CoverageStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Validation/parse error for coverage inventories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverageError {
    /// Input is not valid deterministic JSON.
    InvalidJson(String),
    /// Required field or value is missing/invalid.
    InvalidField {
        /// Field path/name.
        field: String,
        /// Explanation.
        detail: String,
    },
    /// Unknown coverage status string.
    UnknownStatus(String),
    /// Invalid/unknown reason for a non-supported entry.
    InvalidReason {
        /// Entry name.
        name: String,
        /// Reason text.
        reason: String,
    },
    /// Duplicate entry name (case-insensitive) in one inventory.
    DuplicateName {
        /// Inventory schema/file name.
        inventory: String,
        /// Duplicated name.
        name: String,
    },
    /// Adr reference is malformed or unknown.
    UnknownAdr {
        /// Entry name.
        name: String,
        /// Invalid ADR text.
        adr: String,
    },
    /// Required source metadata field is missing/invalid.
    InvalidSource(String),
    /// Document schema does not match expected schema.
    SchemaMismatch {
        /// Expected schema.
        expected: String,
        /// Found schema.
        found: String,
    },
    /// A builtin function handled by the runtime is absent from inventory.
    UnaccountedBuiltin(String),
    /// A supported inventory function is not handled by the runtime.
    UnknownSupportedBuiltin(String),
    /// Duplicate builtin name in the runtime builtin list.
    DuplicateBuiltinName(String),
    /// Required object-model category/entry is absent.
    MissingRequired(String),
    /// Checked-in dashboard drifted from deterministic render.
    DashboardDrift(String),
    /// Embedded inventory still contains an unexplained `not_started` entry.
    UnexplainedNotStarted {
        /// Inventory schema/file label.
        inventory: String,
        /// Entry name.
        name: String,
    },
    /// Filesystem error when reading/writing through the CLI binary.
    Io(String),
}

impl fmt::Display for CoverageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(detail) => write!(formatter, "invalid inventory JSON: {detail}"),
            Self::InvalidField { field, detail } => {
                write!(formatter, "invalid inventory field '{field}': {detail}")
            }
            Self::UnknownStatus(status) => write!(formatter, "unknown coverage status '{status}'"),
            Self::InvalidReason { name, reason } => {
                write!(formatter, "entry '{name}' has invalid reason '{reason}'")
            }
            Self::DuplicateName { inventory, name } => {
                write!(formatter, "duplicate entry '{name}' in {inventory}")
            }
            Self::UnknownAdr { name, adr } => {
                write!(
                    formatter,
                    "entry '{name}' references unknown/invalid ADR '{adr}'"
                )
            }
            Self::InvalidSource(detail) => write!(formatter, "invalid inventory source: {detail}"),
            Self::SchemaMismatch { expected, found } => {
                write!(
                    formatter,
                    "schema mismatch: expected '{expected}', found '{found}'"
                )
            }
            Self::UnaccountedBuiltin(name) => {
                write!(
                    formatter,
                    "runtime builtin '{name}' is not accounted for in inventory"
                )
            }
            Self::UnknownSupportedBuiltin(name) => {
                write!(
                    formatter,
                    "inventory marks unknown builtin '{name}' as supported"
                )
            }
            Self::DuplicateBuiltinName(name) => {
                write!(formatter, "duplicate runtime builtin name '{name}'")
            }
            Self::MissingRequired(name) => {
                write!(
                    formatter,
                    "required object-model entry/category '{name}' is missing"
                )
            }
            Self::DashboardDrift(name) => {
                write!(
                    formatter,
                    "checked-in dashboard '{name}' is stale; regenerate it"
                )
            }
            Self::UnexplainedNotStarted { inventory, name } => {
                write!(
                    formatter,
                    "embedded inventory '{inventory}' contains unexplained not_started entry '{name}'"
                )
            }
            Self::Io(detail) => write!(formatter, "inventory I/O error: {detail}"),
        }
    }
}

impl std::error::Error for CoverageError {}

/// Source/provenance metadata recorded in an inventory document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventorySource {
    /// Human-readable source title.
    pub title: String,
    /// Source URLs retrieved/recorded.
    pub urls: Vec<String>,
    /// Retrieval date (ISO-8601 `YYYY-MM-DD`).
    pub retrieved: String,
    /// Documentation baseline/version description.
    pub baseline: String,
    /// Retrieval notes/limitations.
    pub retrieval_notes: String,
    /// SHA-256 of the canonical source manifest.
    pub source_set_sha256: String,
}

/// One inventory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryEntry {
    /// Canonical entry name.
    pub name: String,
    /// Entry kind (`function`, `statement`, `operator`, `object`, `property`, `method`, `member`, ...).
    pub kind: String,
    /// Coverage category/family.
    pub category: String,
    /// Coverage status.
    pub status: CoverageStatus,
    /// Volatility classification (`deterministic`, `injected_clock`, `injected_rng`, ...).
    pub volatility: String,
    /// Host dependency (`none`, `vfs`, `http`, `clock`, ...).
    pub host_dependency: String,
    /// Capability identifier when host-mediated.
    pub capability: String,
    /// Referenced ADR identifiers.
    pub adr: Vec<String>,
    /// Reason code (empty for supported entries).
    pub reason: String,
    /// Deterministic notes/limitations.
    pub notes: String,
    /// Optional source URL for the entry.
    pub source_url: String,
    /// Host/emission representability classification (object-model entries).
    pub representation: String,
    /// Round-trip/persistence notes (object-model entries).
    pub round_trip: String,
}

/// Parsed inventory document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryDocument {
    /// Schema identifier.
    pub schema: String,
    /// Source metadata.
    pub source: InventorySource,
    /// Allowed status list from the document.
    pub allowed_statuses: Vec<String>,
    /// Allowed reason list from the document.
    pub allowed_reasons: Vec<String>,
    /// Allowed ADR list from the document.
    pub allowed_adrs: Vec<String>,
    /// Inventory entries in document order.
    pub entries: Vec<InventoryEntry>,
}

/// Status totals for one inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CoverageCounts {
    /// Total entries.
    pub total: usize,
    /// Supported entries.
    pub supported: usize,
    /// Input/capability-request entries.
    pub input_or_capability_request: usize,
    /// Sandbox-blocked entries.
    pub sandbox_blocked_by_adr: usize,
    /// Not-started entries.
    pub not_started: usize,
    /// Conformance-pending entries.
    pub conformance_pending: usize,
}

impl CoverageCounts {
    /// Counts entries by status.
    #[must_use]
    pub fn from_entries(entries: &[InventoryEntry]) -> Self {
        let mut counts = Self {
            total: entries.len(),
            ..Self::default()
        };
        for entry in entries {
            match entry.status {
                CoverageStatus::Supported => counts.supported += 1,
                CoverageStatus::InputOrCapabilityRequest => {
                    counts.input_or_capability_request += 1;
                }
                CoverageStatus::SandboxBlockedByAdr => counts.sandbox_blocked_by_adr += 1,
                CoverageStatus::NotStarted => counts.not_started += 1,
                CoverageStatus::ConformancePending => counts.conformance_pending += 1,
            }
        }
        counts
    }

    /// Returns the count for a status.
    #[must_use]
    pub const fn get(&self, status: CoverageStatus) -> usize {
        match status {
            CoverageStatus::Supported => self.supported,
            CoverageStatus::InputOrCapabilityRequest => self.input_or_capability_request,
            CoverageStatus::SandboxBlockedByAdr => self.sandbox_blocked_by_adr,
            CoverageStatus::NotStarted => self.not_started,
            CoverageStatus::ConformancePending => self.conformance_pending,
        }
    }
}

/// Counts for all three embedded inventories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageSummary {
    /// Language inventory counts.
    pub language: CoverageCounts,
    /// Runtime-library inventory counts.
    pub runtime: CoverageCounts,
    /// Object-model inventory counts.
    pub object_model: CoverageCounts,
}

/// One row of the explicit object-model representability/round-trip matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepresentabilityRow {
    /// V3 feature family.
    pub family: &'static str,
    /// MemoryWorkbook behavior.
    pub memory_host: &'static str,
    /// Core/Document host behavior.
    pub core_document_host: &'static str,
    /// Emission/OOXML round-trip status.
    pub round_trip: &'static str,
    /// Fail-closed diagnostic behavior.
    pub fail_closed: &'static str,
}

/// Explicit representability/round-trip matrix for V3 object-model families.
pub const REPRESENTABILITY_MATRIX: &[RepresentabilityRow] = &[
    RepresentabilityRow {
        family: "Formatting (Interior/Font/Borders/NumberFormat)",
        memory_host: "Per-cell metadata stored; deterministic effect log.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "Direct solid fills, fonts, outer borders and custom number formats in styles.xml.",
        fail_closed: "Typed vba.object.unrepresentable; no partial mutation.",
    },
    RepresentabilityRow {
        family: "Validation rules",
        memory_host: "Rule metadata per range stored; effect log.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "New dataValidations with formulas, input prompts and error messages.",
        fail_closed: "Typed vba.object.unrepresentable; invalid rules VBA error 5.",
    },
    RepresentabilityRow {
        family: "Conditional formatting",
        memory_host: "Cell-value/expression rules with visual metadata stored; effect log.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "New conditionalFormatting rules for values, expressions, scales, bars and icon sets.",
        fail_closed: "Unsupported CF types fail with vba.object.format_condition_type_unsupported.",
    },
    RepresentabilityRow {
        family: "Comments/Notes",
        memory_host: "Note text/author/visible metadata stored per cell; effect log.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "New legacy notes with authors, visibility and VML shapes.",
        fail_closed: "Typed vba.object.unrepresentable; text limits VBA error 5.",
    },
    RepresentabilityRow {
        family: "Protection",
        memory_host: "Sheet/workbook protection flags plus password hash token; effect log.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "Password-free sheet and workbook protection. Host password tokens cannot be exported.",
        fail_closed: "Wrong password VBA error 1004; never stores plaintext password.",
    },
    RepresentabilityRow {
        family: "Workbook document properties",
        memory_host: "Built-in property map stored; effect log.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "New core and extended document property parts.",
        fail_closed: "Typed vba.object.unrepresentable; invalid names rejected.",
    },
    RepresentabilityRow {
        family: "Sort/AutoFilter",
        memory_host: "Sort mutates cells deterministically; AutoFilter stores criteria metadata.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "Sort literal cell values and emit filter criteria. Formula sorting is rejected.",
        fail_closed: "Invalid keys/fields VBA error 5; formula sorting rejected on file hosts.",
    },
    RepresentabilityRow {
        family: "Tables/Names/sheets/views/windows/panes",
        memory_host: "Table add/update/delete/resize, scoped/hidden names, sheet visibility/tab color/RTL, window/pane metadata stored.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "New simple header tables, existing name references, sheet visibility, tab colors, zoom and pane settings. Window captions stay local.",
        fail_closed: "Typed vba.object.unrepresentable; structural sheet edits typed unsupported.",
    },
    RepresentabilityRow {
        family: "Shapes/Charts/Drawings metadata",
        memory_host: "Shape/chart geometry, visibility, title/text, type metadata stored; add/update/delete supported.",
        core_document_host: "Opt in with stage_presentation. Default hosts reject unsupported edits.",
        round_trip: "New DrawingML rectangles, text boxes and basic column, line and pie charts.",
        fail_closed: "Typed unsupported for unrepresented chart/shape operations.",
    },
    RepresentabilityRow {
        family: "UserForms/controls",
        memory_host: "FormSpec from text or flat binary sites; runtime state in memory.",
        core_document_host: "Same capability path (no document mutation).",
        round_trip: "Host renders via capability and returns validated InputResponse; project bytes never rewritten.",
        fail_closed: "Unsupported binary designer layouts return vba.forms.binary_designer_unsupported.",
    },
];

/// Returns the explicit V3 representability/round-trip matrix.
#[must_use]
pub const fn object_model_representability_matrix() -> &'static [RepresentabilityRow] {
    REPRESENTABILITY_MATRIX
}

const LANGUAGE_JSON: &str = include_str!("../data/language-inventory.json");
const RUNTIME_JSON: &str = include_str!("../data/runtime-library-inventory.json");
const OBJECT_MODEL_JSON: &str = include_str!("../data/object-model-inventory.json");

const LANGUAGE_DASHBOARD: &str = include_str!("../data/language-dashboard.md");
const RUNTIME_DASHBOARD: &str = include_str!("../data/runtime-library-dashboard.md");
const OBJECT_MODEL_DASHBOARD: &str = include_str!("../data/object-model-dashboard.md");

#[derive(Debug, Clone)]
enum JsonValue {
    Null,
    Bool,
    Number,
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

struct JsonParser {
    chars: Vec<char>,
    position: usize,
    depth: usize,
}

impl JsonParser {
    fn new(input: &str) -> Self {
        Self {
            chars: input.chars().collect(),
            position: 0,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.position += 1;
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.position += 1;
        }
    }

    fn parse_root(mut self) -> Result<JsonValue, CoverageError> {
        self.skip_ws();
        let value = self.parse_value()?;
        self.skip_ws();
        if self.position != self.chars.len() {
            return Err(CoverageError::InvalidJson(
                "trailing characters after JSON value".to_string(),
            ));
        }
        Ok(value)
    }

    fn parse_value(&mut self) -> Result<JsonValue, CoverageError> {
        self.skip_ws();
        if let Some(ch) = self.peek() {
            match ch {
                '{' => self.parse_object(),
                '[' => self.parse_array(),
                '"' => self.parse_string().map(JsonValue::String),
                't' => {
                    self.expect_word("true")?;
                    Ok(JsonValue::Bool)
                }
                'f' => {
                    self.expect_word("false")?;
                    Ok(JsonValue::Bool)
                }
                'n' => {
                    self.expect_word("null")?;
                    Ok(JsonValue::Null)
                }
                '-' | '0'..='9' => self.parse_number(),
                other => Err(CoverageError::InvalidJson(format!(
                    "unexpected character '{other}' at position {}",
                    self.position
                ))),
            }
        } else {
            Err(CoverageError::InvalidJson(
                "unexpected end of JSON input".to_string(),
            ))
        }
    }

    fn expect_word(&mut self, word: &str) -> Result<(), CoverageError> {
        for expected in word.chars() {
            if self.bump() != Some(expected) {
                return Err(CoverageError::InvalidJson(format!(
                    "expected literal '{word}'"
                )));
            }
        }
        Ok(())
    }

    fn parse_number(&mut self) -> Result<JsonValue, CoverageError> {
        let mut token = String::new();
        if self.peek() == Some('-') {
            token.push('-');
            self.position += 1;
        }
        let start = self.position;
        while self
            .peek()
            .is_some_and(|ch| ch.is_ascii_digit() || matches!(ch, '.' | 'e' | 'E' | '+' | '-'))
        {
            token.push(self.bump().unwrap_or('\0'));
        }
        if self.position == start || token.is_empty() {
            return Err(CoverageError::InvalidJson("invalid number".to_string()));
        }
        self.skip_ws();
        let _ = start;
        Ok(JsonValue::Number)
    }

    fn parse_string(&mut self) -> Result<String, CoverageError> {
        if self.bump() != Some('"') {
            return Err(CoverageError::InvalidJson("expected '\"'".to_string()));
        }
        let mut out = String::new();
        loop {
            let Some(ch) = self.bump() else {
                return Err(CoverageError::InvalidJson(
                    "unterminated JSON string".to_string(),
                ));
            };
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let Some(escape) = self.bump() else {
                        return Err(CoverageError::InvalidJson(
                            "unterminated string escape".to_string(),
                        ));
                    };
                    match escape {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000C}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let unit = self.parse_hex_u16()?;
                            if (0xD800..=0xDBFF).contains(&unit) {
                                if self.bump() != Some('\\') || self.bump() != Some('u') {
                                    return Err(CoverageError::InvalidJson(
                                        "unpaired high surrogate in JSON string".to_string(),
                                    ));
                                }
                                let low = self.parse_hex_u16()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(CoverageError::InvalidJson(
                                        "invalid low surrogate in JSON string".to_string(),
                                    ));
                                }
                                let combined = 0x1_0000
                                    + ((u32::from(unit) - 0xD800) << 10)
                                    + (u32::from(low) - 0xDC00);
                                let Some(decoded) = char::from_u32(combined) else {
                                    return Err(CoverageError::InvalidJson(
                                        "invalid unicode scalar in JSON string".to_string(),
                                    ));
                                };
                                out.push(decoded);
                            } else if (0xDC00..=0xDFFF).contains(&unit) {
                                return Err(CoverageError::InvalidJson(
                                    "unpaired low surrogate in JSON string".to_string(),
                                ));
                            } else {
                                let Some(decoded) = char::from_u32(u32::from(unit)) else {
                                    return Err(CoverageError::InvalidJson(
                                        "invalid unicode escape in JSON string".to_string(),
                                    ));
                                };
                                out.push(decoded);
                            }
                        }
                        other => {
                            return Err(CoverageError::InvalidJson(format!(
                                "invalid JSON escape '\\{other}'"
                            )));
                        }
                    }
                }
                ch if (ch as u32) < 0x20 => {
                    return Err(CoverageError::InvalidJson(
                        "unescaped control character in JSON string".to_string(),
                    ));
                }
                other => out.push(other),
            }
        }
    }

    fn parse_hex_u16(&mut self) -> Result<u16, CoverageError> {
        let mut value = 0u16;
        for _ in 0..4 {
            let Some(ch) = self.bump() else {
                return Err(CoverageError::InvalidJson(
                    "short \\u escape in JSON string".to_string(),
                ));
            };
            let digit = ch.to_digit(16).ok_or_else(|| {
                CoverageError::InvalidJson("invalid hex digit in \\u escape".to_string())
            })?;
            value = (value << 4) | digit as u16;
        }
        Ok(value)
    }

    fn parse_array(&mut self) -> Result<JsonValue, CoverageError> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(CoverageError::InvalidJson(
                "JSON nesting depth limit exceeded".to_string(),
            ));
        }
        self.bump();
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.bump();
            self.depth -= 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bump() {
                Some(',') => continue,
                Some(']') => break,
                _ => {
                    return Err(CoverageError::InvalidJson(
                        "expected ',' or ']' in JSON array".to_string(),
                    ));
                }
            }
        }
        self.depth -= 1;
        Ok(JsonValue::Array(items))
    }

    fn parse_object(&mut self) -> Result<JsonValue, CoverageError> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(CoverageError::InvalidJson(
                "JSON nesting depth limit exceeded".to_string(),
            ));
        }
        self.bump();
        let mut object = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.bump();
            self.depth -= 1;
            return Ok(JsonValue::Object(object));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bump() != Some(':') {
                return Err(CoverageError::InvalidJson(
                    "expected ':' after JSON object key".to_string(),
                ));
            }
            let value = self.parse_value()?;
            if object.insert(key.clone(), value).is_some() {
                return Err(CoverageError::InvalidJson(format!(
                    "duplicate JSON object key '{key}'"
                )));
            }
            self.skip_ws();
            match self.bump() {
                Some(',') => continue,
                Some('}') => break,
                _ => {
                    return Err(CoverageError::InvalidJson(
                        "expected ',' or '}' in JSON object".to_string(),
                    ));
                }
            }
        }
        self.depth -= 1;
        Ok(JsonValue::Object(object))
    }
}

/// One deterministically sampled inventory entry used by the coverage audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageAuditSample {
    /// Inventory label (`language`, `runtime-library`, `object-model`).
    pub inventory: &'static str,
    /// Entry name.
    pub name: String,
    /// Coverage status.
    pub status: CoverageStatus,
    /// Reason code (empty for supported).
    pub reason: String,
    /// Capability identifier (may be empty).
    pub capability: String,
    /// Referenced ADRs.
    pub adr: Vec<String>,
    /// Source URL recorded for the entry.
    pub source_url: String,
    /// Non-empty notes/limitations.
    pub notes: String,
}

/// Deterministic completeness-audit report for all three embedded inventories
/// (M10-46). It records status totals, verifies zero unexplained `not_started`
/// entries, checks capability/sandbox metadata, and samples entries across
/// inventories using a fixed LCG seed (no ambient randomness).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageAudit {
    /// Status totals from validation.
    pub summary: CoverageSummary,
    /// Total entries across all inventories.
    pub total_entries: usize,
    /// Number of `not_started` entries (must be zero at 1.0).
    pub not_started: usize,
    /// Sandbox-blocked entries carrying ADR-0007 and non-empty explanatory notes.
    pub sandbox_blocked_audited: usize,
    /// Capability-request entries carrying capability/host metadata.
    pub capability_audited: usize,
    /// Representative deterministic sample across all inventories.
    pub sample: Vec<CoverageAuditSample>,
}
