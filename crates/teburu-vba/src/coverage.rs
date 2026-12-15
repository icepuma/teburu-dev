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
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Host effect metadata only; OOXML styles emission not yet wired.",
        fail_closed: "Typed vba.object.unrepresentable; no partial mutation.",
    },
    RepresentabilityRow {
        family: "Validation rules",
        memory_host: "Rule metadata per range stored; effect log.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Host effect metadata only; OOXML dataValidations not emitted.",
        fail_closed: "Typed vba.object.unrepresentable; invalid rules VBA error 5.",
    },
    RepresentabilityRow {
        family: "Conditional formatting",
        memory_host: "Cell-value/expression rules with visual metadata stored; effect log.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Host effect metadata only; OOXML conditionalFormatting not emitted.",
        fail_closed: "Unsupported CF types fail with vba.object.format_condition_type_unsupported.",
    },
    RepresentabilityRow {
        family: "Comments/Notes",
        memory_host: "Note text/author/visible metadata stored per cell; effect log.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Host effect metadata only; OOXML comments/VML not emitted.",
        fail_closed: "Typed vba.object.unrepresentable; text limits VBA error 5.",
    },
    RepresentabilityRow {
        family: "Protection",
        memory_host: "Sheet/workbook protection flags plus password hash token; effect log.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Host effect metadata only; OOXML protection not emitted.",
        fail_closed: "Wrong password VBA error 1004; never stores plaintext password.",
    },
    RepresentabilityRow {
        family: "Workbook document properties",
        memory_host: "Built-in property map stored; effect log.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Host effect metadata only; OOXML docProps/core.xml not emitted.",
        fail_closed: "Typed vba.object.unrepresentable; invalid names rejected.",
    },
    RepresentabilityRow {
        family: "Sort/AutoFilter",
        memory_host: "Sort mutates cells deterministically; AutoFilter stores criteria metadata.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Sort round-trips through cell values; AutoFilter metadata not emitted to OOXML.",
        fail_closed: "Invalid keys/fields VBA error 5; AdvancedFilter fail-closed unsupported.",
    },
    RepresentabilityRow {
        family: "Tables/Names/sheets/views/windows/panes",
        memory_host: "Table add/update/delete/resize, scoped/hidden names, sheet visibility/tab color/RTL, window/pane metadata stored.",
        core_document_host: "Fail closed with vba.object.unrepresentable (existing cell edits still flow through document API).",
        round_trip: "Host effect metadata only; structural sheet edits remain fail-closed until F3.",
        fail_closed: "Typed vba.object.unrepresentable; structural sheet edits typed unsupported.",
    },
    RepresentabilityRow {
        family: "Shapes/Charts/Drawings metadata",
        memory_host: "Shape/chart geometry, visibility, title/text, type metadata stored; add/update/delete supported.",
        core_document_host: "Fail closed with vba.object.unrepresentable.",
        round_trip: "Metadata only; OOXML drawing/chart XML not emitted/round-tripped.",
        fail_closed: "Typed unsupported for unrepresented chart/shape operations.",
    },
    RepresentabilityRow {
        family: "UserForms/controls",
        memory_host: "FormSpec from synthetic designer; runtime state in memory.",
        core_document_host: "Same capability path (no document mutation).",
        round_trip: "Host renders via capability and returns validated InputResponse; project bytes never rewritten.",
        fail_closed: "Binary VB6 designer streams rejected with vba.forms.binary_designer_unsupported.",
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

// ---------------------------------------------------------------------------
// Minimal deterministic JSON parser (no serde dependency in teburu-vba)
// ---------------------------------------------------------------------------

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

fn parse_json(input: &str) -> Result<JsonValue, CoverageError> {
    if input.len() > MAX_INVENTORY_JSON_BYTES {
        return Err(CoverageError::InvalidJson(format!(
            "inventory JSON exceeds {MAX_INVENTORY_JSON_BYTES} bytes"
        )));
    }
    JsonParser::new(input).parse_root()
}

fn require_field<'a>(
    object: &'a BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<&'a JsonValue, CoverageError> {
    object.get(key).ok_or_else(|| CoverageError::InvalidField {
        field: format!("{context}.{key}"),
        detail: "required field is missing".to_string(),
    })
}

fn field_string(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<String, CoverageError> {
    match require_field(object, key, context)? {
        JsonValue::String(text) => Ok(text.clone()),
        _ => Err(CoverageError::InvalidField {
            field: format!("{context}.{key}"),
            detail: "expected a string".to_string(),
        }),
    }
}

fn optional_string(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<String, CoverageError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(String::new()),
        Some(JsonValue::String(text)) => Ok(text.clone()),
        Some(_) => Err(CoverageError::InvalidField {
            field: format!("{context}.{key}"),
            detail: "expected a string".to_string(),
        }),
    }
}

fn string_array(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<Vec<String>, CoverageError> {
    match require_field(object, key, context)? {
        JsonValue::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                match item {
                    JsonValue::String(text) => out.push(text.clone()),
                    _ => {
                        return Err(CoverageError::InvalidField {
                            field: format!("{context}.{key}[{index}]"),
                            detail: "expected a string".to_string(),
                        });
                    }
                }
            }
            Ok(out)
        }
        _ => Err(CoverageError::InvalidField {
            field: format!("{context}.{key}"),
            detail: "expected an array".to_string(),
        }),
    }
}

fn parse_source(value: &JsonValue) -> Result<InventorySource, CoverageError> {
    let JsonValue::Object(object) = value else {
        return Err(CoverageError::InvalidField {
            field: "source".to_string(),
            detail: "expected an object".to_string(),
        });
    };
    let source = InventorySource {
        title: field_string(object, "title", "source")?,
        urls: string_array(object, "urls", "source")?,
        retrieved: field_string(object, "retrieved", "source")?,
        baseline: field_string(object, "baseline", "source")?,
        retrieval_notes: field_string(object, "retrieval_notes", "source")?,
        source_set_sha256: field_string(object, "source_set_sha256", "source")?,
    };
    if source.title.trim().is_empty() {
        return Err(CoverageError::InvalidSource(
            "title must be non-empty".to_string(),
        ));
    }
    if source.urls.is_empty() {
        return Err(CoverageError::InvalidSource(
            "at least one source URL is required".to_string(),
        ));
    }
    for url in &source.urls {
        if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 2048 {
            return Err(CoverageError::InvalidSource(format!(
                "invalid source URL '{url}'"
            )));
        }
    }
    if source.retrieved.trim().is_empty() || source.retrieved.len() != 10 {
        return Err(CoverageError::InvalidSource(
            "retrieved date must be ISO YYYY-MM-DD".to_string(),
        ));
    }
    if source.baseline.trim().is_empty() {
        return Err(CoverageError::InvalidSource(
            "baseline/version description is required".to_string(),
        ));
    }
    if source.retrieval_notes.trim().is_empty() {
        return Err(CoverageError::InvalidSource(
            "retrieval notes/limitations are required".to_string(),
        ));
    }
    if source.source_set_sha256.len() != 64
        || !source
            .source_set_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(CoverageError::InvalidSource(
            "source_set_sha256 must be 64 lowercase hex characters".to_string(),
        ));
    }
    Ok(source)
}

fn parse_entry(value: &JsonValue, index: usize) -> Result<InventoryEntry, CoverageError> {
    let JsonValue::Object(object) = value else {
        return Err(CoverageError::InvalidField {
            field: format!("entries[{index}]"),
            detail: "expected an object".to_string(),
        });
    };
    let context = format!("entries[{index}]");
    let status_text = field_string(object, "status", &context)?;
    let status = CoverageStatus::parse(&status_text)
        .ok_or_else(|| CoverageError::UnknownStatus(status_text.clone()))?;
    Ok(InventoryEntry {
        name: field_string(object, "name", &context)?,
        kind: field_string(object, "kind", &context)?,
        category: field_string(object, "category", &context)?,
        status,
        volatility: optional_string(object, "volatility", &context)?,
        host_dependency: optional_string(object, "host_dependency", &context)?,
        capability: optional_string(object, "capability", &context)?,
        adr: match object.get("adr") {
            None | Some(JsonValue::Null) => Vec::new(),
            Some(_) => string_array(object, "adr", &context)?,
        },
        reason: optional_string(object, "reason", &context)?,
        notes: optional_string(object, "notes", &context)?,
        source_url: optional_string(object, "source_url", &context)?,
        representation: optional_string(object, "representation", &context)?,
        round_trip: optional_string(object, "round_trip", &context)?,
    })
}

/// Parses an inventory JSON document with deterministic structural validation.
///
/// # Errors
///
/// Returns [`CoverageError`] for malformed JSON, invalid/missing fields,
/// unknown statuses/reasons/ADRs, or duplicate entry names.
pub fn parse_inventory_json(json: &str) -> Result<InventoryDocument, CoverageError> {
    let root = parse_json(json)?;
    let JsonValue::Object(object) = root else {
        return Err(CoverageError::InvalidField {
            field: "$".to_string(),
            detail: "inventory root must be an object".to_string(),
        });
    };
    let schema = field_string(&object, "schema", "$")?;
    let source = parse_source(require_field(&object, "source", "$")?)?;
    let allowed_statuses = match object.get("allowed_statuses") {
        None => ALLOWED_STATUSES.iter().map(|s| (*s).to_string()).collect(),
        Some(_) => string_array(&object, "allowed_statuses", "$")?,
    };
    let allowed_reasons = match object.get("allowed_reasons") {
        None => ALLOWED_REASONS.iter().map(|s| (*s).to_string()).collect(),
        Some(_) => string_array(&object, "allowed_reasons", "$")?,
    };
    let allowed_adrs = match object.get("allowed_adrs") {
        None => ALLOWED_ADRS.iter().map(|s| (*s).to_string()).collect(),
        Some(_) => string_array(&object, "allowed_adrs", "$")?,
    };
    let entries_value = require_field(&object, "entries", "$")?;
    let JsonValue::Array(items) = entries_value else {
        return Err(CoverageError::InvalidField {
            field: "$.entries".to_string(),
            detail: "expected an array".to_string(),
        });
    };
    let mut entries = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        entries.push(parse_entry(item, index)?);
    }
    let document = InventoryDocument {
        schema,
        source,
        allowed_statuses,
        allowed_reasons,
        allowed_adrs,
        entries,
    };
    validate_document(&document, &document.schema)?;
    Ok(document)
}

fn is_valid_adr(text: &str) -> bool {
    ALLOWED_ADRS.contains(&text)
}

/// Validates an already-parsed inventory document and returns status counts.
///
/// # Errors
///
/// Returns [`CoverageError`] when schema/source/entries violate invariants or
/// contain unknown statuses/reasons/ADRs.
pub fn validate_document(
    document: &InventoryDocument,
    expected_schema: &str,
) -> Result<CoverageCounts, CoverageError> {
    if document.schema != expected_schema
        || !matches!(
            expected_schema,
            LANGUAGE_SCHEMA | RUNTIME_SCHEMA | OBJECT_MODEL_SCHEMA
        )
    {
        return Err(CoverageError::SchemaMismatch {
            expected: expected_schema.to_string(),
            found: document.schema.clone(),
        });
    }
    if document.source.title.trim().is_empty()
        || document.source.urls.is_empty()
        || document.source.retrieved.len() != 10
        || document.source.baseline.trim().is_empty()
        || document.source.retrieval_notes.trim().is_empty()
        || document.source.source_set_sha256.len() != 64
    {
        return Err(CoverageError::InvalidSource(
            "source metadata is incomplete".to_string(),
        ));
    }
    if document.entries.is_empty() {
        return Err(CoverageError::InvalidField {
            field: "entries".to_string(),
            detail: "inventory must contain at least one entry".to_string(),
        });
    }
    // Validate allowed metadata lists themselves (if present in document).
    for status in &document.allowed_statuses {
        if CoverageStatus::parse(status).is_none() {
            return Err(CoverageError::UnknownStatus(status.clone()));
        }
    }
    for reason in &document.allowed_reasons {
        if !ALLOWED_REASONS.contains(&reason.as_str()) {
            return Err(CoverageError::InvalidReason {
                name: "<allowed_reasons>".to_string(),
                reason: reason.clone(),
            });
        }
    }
    for adr in &document.allowed_adrs {
        if !is_valid_adr(adr) {
            return Err(CoverageError::UnknownAdr {
                name: "<allowed_adrs>".to_string(),
                adr: adr.clone(),
            });
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &document.entries {
        let name = entry.name.trim();
        if name.is_empty() || name.len() > 512 {
            return Err(CoverageError::InvalidField {
                field: "entries[].name".to_string(),
                detail: "entry name must be 1..=512 non-blank characters".to_string(),
            });
        }
        if entry.kind.trim().is_empty() || entry.category.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.kind/category", document.schema, name),
                detail: "kind and category must be non-empty".to_string(),
            });
        }
        if entry.notes.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.notes", document.schema, name),
                detail: "notes must be non-empty".to_string(),
            });
        }
        let key = name.to_lowercase();
        if !seen.insert(key) {
            return Err(CoverageError::DuplicateName {
                inventory: document.schema.clone(),
                name: entry.name.clone(),
            });
        }
        match entry.status {
            CoverageStatus::Supported => {
                if !entry.reason.is_empty() {
                    return Err(CoverageError::InvalidReason {
                        name: entry.name.clone(),
                        reason: entry.reason.clone(),
                    });
                }
            }
            _ => {
                if !ALLOWED_REASONS.contains(&entry.reason.as_str()) {
                    return Err(CoverageError::InvalidReason {
                        name: entry.name.clone(),
                        reason: entry.reason.clone(),
                    });
                }
            }
        }
        for adr in &entry.adr {
            if !is_valid_adr(adr) {
                return Err(CoverageError::UnknownAdr {
                    name: entry.name.clone(),
                    adr: adr.clone(),
                });
            }
        }
        if entry.status == CoverageStatus::SandboxBlockedByAdr
            && !entry.adr.iter().any(|adr| adr == "ADR-0007")
        {
            return Err(CoverageError::UnknownAdr {
                name: entry.name.clone(),
                adr: "missing ADR-0007 reference for sandbox_blocked_by_adr".to_string(),
            });
        }
        if entry.status == CoverageStatus::InputOrCapabilityRequest
            && entry.capability.trim().is_empty()
            && entry.host_dependency.trim().is_empty()
        {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.capability", document.schema, name),
                detail: "input_or_capability_request entries require capability/host notes"
                    .to_string(),
            });
        }
        if let Some(ch) = entry
            .notes
            .chars()
            .find(|ch| ch.is_control() && *ch != '\n' && *ch != '\t')
        {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.notes", document.schema, name),
                detail: format!("notes contain control character U+{:04X}", ch as u32),
            });
        }
    }
    Ok(CoverageCounts::from_entries(&document.entries))
}

/// Loads and validates the embedded language inventory.
///
/// # Errors
///
/// Returns [`CoverageError`] if embedded JSON or validation fails.
pub fn language_inventory() -> Result<InventoryDocument, CoverageError> {
    let document = parse_inventory_json(LANGUAGE_JSON)?;
    validate_document(&document, LANGUAGE_SCHEMA)?;
    for category in ["statements", "operators", "types", "errors", "options"] {
        let has_category = document.entries.iter().any(|entry| {
            entry.category == category
                || (category == "errors" && entry.kind == "feature" && entry.name.contains("Error"))
        });
        if !has_category {
            return Err(CoverageError::MissingRequired(format!(
                "language category '{category}'"
            )));
        }
    }
    Ok(document)
}

/// Loads and validates the embedded runtime-library inventory.
///
/// # Errors
///
/// Returns [`CoverageError`] if embedded JSON or validation fails.
pub fn runtime_inventory() -> Result<InventoryDocument, CoverageError> {
    let document = parse_inventory_json(RUNTIME_JSON)?;
    validate_document(&document, RUNTIME_SCHEMA)?;
    Ok(document)
}

/// Loads and validates the embedded Excel object-model inventory.
///
/// # Errors
///
/// Returns [`CoverageError`] if embedded JSON, required scope, or matrix
/// validation fails.
pub fn object_model_inventory() -> Result<InventoryDocument, CoverageError> {
    let document = parse_inventory_json(OBJECT_MODEL_JSON)?;
    validate_document(&document, OBJECT_MODEL_SCHEMA)?;
    let categories: BTreeSet<&str> = document
        .entries
        .iter()
        .map(|entry| entry.category.as_str())
        .collect();
    for required in OBJECT_MODEL_REQUIRED_CATEGORIES {
        if !categories.contains(required) {
            return Err(CoverageError::MissingRequired((*required).to_string()));
        }
    }
    let names: BTreeSet<String> = document
        .entries
        .iter()
        .map(|entry| entry.name.to_lowercase())
        .collect();
    for required in OBJECT_MODEL_REQUIRED_ENTRIES {
        if !names.contains(&required.to_lowercase()) {
            return Err(CoverageError::MissingRequired((*required).to_string()));
        }
    }
    let matrix_rows: Vec<&InventoryEntry> = document
        .entries
        .iter()
        .filter(|entry| entry.kind == "matrix_row")
        .collect();
    if matrix_rows.len() != REPRESENTABILITY_MATRIX.len() {
        return Err(CoverageError::MissingRequired(format!(
            "representability matrix rows (expected {}, found {})",
            REPRESENTABILITY_MATRIX.len(),
            matrix_rows.len()
        )));
    }
    for row in &matrix_rows {
        if row.representation.trim().is_empty() || row.round_trip.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: format!("{}.representation/round_trip", row.name),
                detail: "representability matrix entries require representation and round_trip"
                    .to_string(),
            });
        }
    }
    for entry in &document.entries {
        if matches!(
            entry.reason.as_str(),
            "os_sandbox" | "ui_automation" | "com_activex"
        ) && entry.status != CoverageStatus::SandboxBlockedByAdr
        {
            return Err(CoverageError::InvalidReason {
                name: entry.name.clone(),
                reason: entry.reason.clone(),
            });
        }
    }
    Ok(document)
}

/// Returns the canonical sorted runtime builtin function names handled by this crate.
#[must_use]
pub const fn runtime_builtin_names() -> &'static [&'static str] {
    crate::stdlib::builtin_function_names()
}

/// Validates runtime inventory entry/builtin consistency.
///
/// Every builtin handled by the runtime must have an inventory entry, and every
/// inventory function marked `supported` must be a known runtime builtin.
///
/// # Errors
///
/// Returns [`CoverageError`] on drift, duplicates, or invalid entries.
pub fn validate_runtime_inventory(
    document: &InventoryDocument,
    builtins: &[&str],
) -> Result<CoverageCounts, CoverageError> {
    let counts = validate_document(document, RUNTIME_SCHEMA)?;
    let mut normalized_builtins = BTreeSet::new();
    for builtin in builtins {
        if builtin.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: "builtins".to_string(),
                detail: "empty builtin name".to_string(),
            });
        }
        let lower = builtin.to_lowercase();
        if !normalized_builtins.insert(lower.clone()) {
            return Err(CoverageError::DuplicateBuiltinName(builtin.to_string()));
        }
    }
    let inventory_names: BTreeSet<String> = document
        .entries
        .iter()
        .map(|entry| entry.name.to_lowercase())
        .collect();
    for builtin in &normalized_builtins {
        if !inventory_names.contains(builtin) {
            return Err(CoverageError::UnaccountedBuiltin(builtin.clone()));
        }
    }
    for entry in &document.entries {
        let lower = entry.name.to_lowercase();
        if entry.kind == "function"
            && entry.status == CoverageStatus::Supported
            && !normalized_builtins.contains(&lower)
        {
            return Err(CoverageError::UnknownSupportedBuiltin(entry.name.clone()));
        }
    }
    Ok(counts)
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

fn audit_sample(
    inventory: &'static str,
    entries: &[InventoryEntry],
    seed: &mut u64,
    count: usize,
) -> Vec<CoverageAuditSample> {
    let mut sample = Vec::new();
    if entries.is_empty() {
        return sample;
    }
    for _ in 0..count {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let index = usize::try_from(*seed % entries.len() as u64).unwrap_or(0);
        if let Some(entry) = entries.get(index) {
            sample.push(CoverageAuditSample {
                inventory,
                name: entry.name.clone(),
                status: entry.status,
                reason: entry.reason.clone(),
                capability: entry.capability.clone(),
                adr: entry.adr.clone(),
                source_url: entry.source_url.clone(),
                notes: entry.notes.clone(),
            });
        }
    }
    sample
}

/// Runs the deterministic M10-46 completeness audit over all embedded
/// inventories without touching the filesystem.
///
/// # Errors
///
/// Returns [`CoverageError`] if any embedded inventory is invalid, stale, or
/// contains an unexplained `not_started` entry.
pub fn audit_embedded_inventories() -> Result<CoverageAudit, CoverageError> {
    let summary = validate_embedded_inventories()?;
    let language = language_inventory()?;
    let runtime = runtime_inventory()?;
    let object_model = object_model_inventory()?;
    let not_started = summary.language.not_started
        + summary.runtime.not_started
        + summary.object_model.not_started;
    let mut sandbox_blocked_audited = 0usize;
    let mut capability_audited = 0usize;
    for (inventory, doc) in [
        ("language", &language),
        ("runtime-library", &runtime),
        ("object-model", &object_model),
    ] {
        for entry in &doc.entries {
            if entry.status == CoverageStatus::NotStarted {
                return Err(CoverageError::UnexplainedNotStarted {
                    inventory: inventory.to_owned(),
                    name: entry.name.clone(),
                });
            }
            if entry.notes.trim().is_empty() {
                return Err(CoverageError::InvalidField {
                    field: format!("{inventory}.{}.notes", entry.name),
                    detail: "audit requires non-empty notes/limitations".to_string(),
                });
            }
            if entry.status == CoverageStatus::SandboxBlockedByAdr {
                if !entry.adr.iter().any(|adr| adr == "ADR-0007") {
                    return Err(CoverageError::UnknownAdr {
                        name: entry.name.clone(),
                        adr: "missing ADR-0007 reference for sandbox_blocked_by_adr".to_string(),
                    });
                }
                sandbox_blocked_audited += 1;
            }
            if entry.status == CoverageStatus::InputOrCapabilityRequest
                && (entry.capability.trim().is_empty() || entry.notes.trim().is_empty())
            {
                return Err(CoverageError::InvalidField {
                    field: format!("{inventory}.{}.capability", entry.name),
                    detail: "capability entries require capability and note metadata".to_string(),
                });
            }
            if entry.status == CoverageStatus::InputOrCapabilityRequest {
                capability_audited += 1;
            }
        }
    }
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut sample = audit_sample("language", &language.entries, &mut seed, 6);
    sample.extend(audit_sample(
        "runtime-library",
        &runtime.entries,
        &mut seed,
        6,
    ));
    sample.extend(audit_sample(
        "object-model",
        &object_model.entries,
        &mut seed,
        8,
    ));
    let total_entries = summary.language.total + summary.runtime.total + summary.object_model.total;
    Ok(CoverageAudit {
        summary,
        total_entries,
        not_started,
        sandbox_blocked_audited,
        capability_audited,
        sample,
    })
}

fn check_no_embedded_not_started(
    inventory: &'static str,
    doc: &InventoryDocument,
) -> Result<(), CoverageError> {
    if let Some(entry) = doc
        .entries
        .iter()
        .find(|entry| entry.status == CoverageStatus::NotStarted)
    {
        return Err(CoverageError::UnexplainedNotStarted {
            inventory: inventory.to_owned(),
            name: entry.name.clone(),
        });
    }
    Ok(())
}

/// Validates all embedded inventories and runtime builtin consistency.
///
/// # Errors
///
/// Returns [`CoverageError`] on any inventory or consistency failure.
pub fn validate_embedded_inventories() -> Result<CoverageSummary, CoverageError> {
    let language_doc = language_inventory()?;
    check_no_embedded_not_started("language-inventory.json", &language_doc)?;
    let language = validate_document(&language_doc, LANGUAGE_SCHEMA)?;
    let runtime_doc = runtime_inventory()?;
    check_no_embedded_not_started("runtime-library-inventory.json", &runtime_doc)?;
    let runtime =
        validate_runtime_inventory(&runtime_doc, crate::stdlib::builtin_function_names())?;
    let object_doc = object_model_inventory()?;
    check_no_embedded_not_started("object-model-inventory.json", &object_doc)?;
    let object_model = validate_document(&object_doc, OBJECT_MODEL_SCHEMA)?;
    Ok(CoverageSummary {
        language,
        runtime,
        object_model,
    })
}

fn md_cell(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .replace('|', "\\|")
        .trim()
        .to_string()
}

fn md_link(label: &str, url: &str) -> String {
    format!("[{label}]({url})")
}

/// Renders a deterministic Markdown dashboard for an inventory document.
///
/// # Errors
///
/// Returns [`CoverageError`] when the document is invalid.
pub fn render_dashboard(
    document: &InventoryDocument,
    title: &str,
    inventory_file: &str,
    detail_doc: &str,
) -> Result<String, CoverageError> {
    let counts = validate_document(document, &document.schema)?;
    let mut out = String::new();
    out.push_str(&format!("# {title}\n\n"));
    out.push_str(&format!(
        "> Generated deterministically from `crates/teburu-vba/data/{inventory_file}` (schema `{}`). Do not edit by hand; regenerate with `cargo run -p teburu-vba --bin vba-inventory -- render`.\n",
        document.schema
    ));
    let detail_url = format!("../../../docs/vba/{detail_doc}");
    out.push_str(&format!(
        "> Detailed coverage notes: [{detail_doc}]({detail_url}). JSON inventory: [{inventory_file}]({inventory_file}).\n\n",
    ));
    out.push_str("## Source baseline\n\n");
    out.push_str(&format!(
        "- **Title:** {}\n",
        md_cell(&document.source.title)
    ));
    out.push_str(&format!(
        "- **Retrieved:** {}\n",
        md_cell(&document.source.retrieved)
    ));
    out.push_str(&format!(
        "- **Baseline:** {}\n",
        md_cell(&document.source.baseline)
    ));
    out.push_str(&format!(
        "- **Source set SHA-256:** `{}`\n",
        document.source.source_set_sha256
    ));
    out.push_str("- **Source URLs:**\n");
    for url in &document.source.urls {
        out.push_str(&format!("  - <{url}>\n"));
    }
    out.push_str(&format!(
        "- **Retrieval notes:** {}\n\n",
        md_cell(&document.source.retrieval_notes)
    ));
    out.push_str("## Status totals\n\n");
    out.push_str("| Status | Count |\n|---|---:|\n");
    for status in [
        CoverageStatus::Supported,
        CoverageStatus::InputOrCapabilityRequest,
        CoverageStatus::SandboxBlockedByAdr,
        CoverageStatus::NotStarted,
        CoverageStatus::ConformancePending,
    ] {
        out.push_str(&format!(
            "| `{}` | {} |\n",
            status.as_str(),
            counts.get(status)
        ));
    }
    out.push_str(&format!("| **total** | **{}** |\n\n", counts.total));
    out.push_str("## Family / category counts\n\n");
    out.push_str("| Category | Total | supported | input_or_capability_request | sandbox_blocked_by_adr | not_started | conformance_pending | Detail |\n|---|---:|---:|---:|---:|---:|---:|---|\n");
    let mut by_category: BTreeMap<&str, Vec<&InventoryEntry>> = BTreeMap::new();
    for entry in &document.entries {
        by_category
            .entry(entry.category.as_str())
            .or_default()
            .push(entry);
    }
    for (category, entries) in &by_category {
        let category_counts = CoverageCounts::from_entries(
            &entries
                .iter()
                .map(|entry| (*entry).clone())
                .collect::<Vec<_>>(),
        );
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} | {} | {} |\n",
            md_cell(category),
            category_counts.total,
            category_counts.supported,
            category_counts.input_or_capability_request,
            category_counts.sandbox_blocked_by_adr,
            category_counts.not_started,
            category_counts.conformance_pending,
            md_link("detail", &detail_url),
        ));
    }
    out.push_str("\n## Entries by family\n\n");
    for (category, entries) in &by_category {
        out.push_str(&format!("### Family `{category}`\n\n"));
        out.push_str(&format!(
            "Entries: {} · [family detail notes]({detail_url}) · [JSON inventory]({inventory_file})\n\n",
            entries.len()
        ));
        out.push_str("| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |\n|---|---|---|---|---|---|---|---|---|---|\n");
        for entry in entries {
            let host = if entry.host_dependency.is_empty() || entry.host_dependency == "none" {
                md_cell(&entry.volatility)
            } else {
                format!(
                    "{} / {}",
                    md_cell(&entry.volatility),
                    md_cell(&entry.host_dependency)
                )
            };
            let adr = if entry.adr.is_empty() {
                "-".to_string()
            } else {
                md_cell(&entry.adr.join(", "))
            };
            let rep = if entry.representation.is_empty() && entry.round_trip.is_empty() {
                "-".to_string()
            } else {
                format!(
                    "{} / {}",
                    md_cell(&entry.representation),
                    md_cell(&entry.round_trip)
                )
            };
            let mut links = vec![
                md_link("json", inventory_file),
                md_link("detail", &detail_url),
            ];
            if !entry.source_url.is_empty() {
                links.push(md_link("source", &entry.source_url));
            }
            out.push_str(&format!(
                "| {} | {} | `{}` | {} | {} | {} | {} | {} | {} | {} |\n",
                md_cell(&entry.name),
                md_cell(&entry.kind),
                entry.status.as_str(),
                if entry.reason.is_empty() {
                    "-".to_string()
                } else {
                    md_cell(&entry.reason)
                },
                host,
                if entry.capability.is_empty() {
                    "-".to_string()
                } else {
                    md_cell(&entry.capability)
                },
                adr,
                rep,
                md_cell(&entry.notes),
                links.join(" "),
            ));
        }
        out.push('\n');
    }
    Ok(out)
}

/// Renders the expected language dashboard Markdown.
///
/// # Errors
///
/// Returns [`CoverageError`] if the embedded inventory is invalid.
pub fn expected_language_dashboard() -> Result<String, CoverageError> {
    let document = language_inventory()?;
    render_dashboard(
        &document,
        "VBA language coverage dashboard",
        "language-inventory.json",
        "language-coverage.md",
    )
}

/// Renders the expected runtime-library dashboard Markdown.
///
/// # Errors
///
/// Returns [`CoverageError`] if the embedded inventory is invalid.
pub fn expected_runtime_dashboard() -> Result<String, CoverageError> {
    let document = runtime_inventory()?;
    render_dashboard(
        &document,
        "VBA runtime-library coverage dashboard",
        "runtime-library-inventory.json",
        "runtime-library-coverage.md",
    )
}

/// Renders the expected object-model dashboard Markdown.
///
/// # Errors
///
/// Returns [`CoverageError`] if the embedded inventory is invalid.
pub fn expected_object_model_dashboard() -> Result<String, CoverageError> {
    let document = object_model_inventory()?;
    render_dashboard(
        &document,
        "VBA Excel object-model coverage dashboard",
        "object-model-inventory.json",
        "object-model-matrix.md",
    )
}

/// Checks that checked-in dashboards match deterministic render output.
///
/// # Errors
///
/// Returns [`CoverageError::DashboardDrift`] if a dashboard is stale.
pub fn check_checked_in_dashboards() -> Result<(), CoverageError> {
    if expected_language_dashboard()? != LANGUAGE_DASHBOARD {
        return Err(CoverageError::DashboardDrift(
            "language-dashboard.md".to_string(),
        ));
    }
    if expected_runtime_dashboard()? != RUNTIME_DASHBOARD {
        return Err(CoverageError::DashboardDrift(
            "runtime-library-dashboard.md".to_string(),
        ));
    }
    if expected_object_model_dashboard()? != OBJECT_MODEL_DASHBOARD {
        return Err(CoverageError::DashboardDrift(
            "object-model-dashboard.md".to_string(),
        ));
    }
    Ok(())
}
