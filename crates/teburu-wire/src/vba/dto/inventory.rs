//! Project inventory and module diagnostics.

use super::{Deserialize, Serialize, VbaFormSpecDto};

/// Versioned VBA inventory document (`teburu.vba.inventory.v1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaInventoryDto {
    /// Must equal `"teburu.vba.inventory.v1"`.
    pub schema: String,
    /// Must equal `1`.
    pub schema_version: u32,
    /// Project name.
    pub project_name: Option<String>,
    /// Project code page.
    pub codepage: u16,
    /// Whether the project is protected.
    pub protected: bool,
    /// Whether execution is permitted.
    pub executable: bool,
    /// Counts summary.
    pub summary: VbaInventorySummaryDto,
    /// Module summaries.
    pub modules: Vec<VbaModuleInfoDto>,
    /// All procedures.
    pub procedures: Vec<VbaProcedureInfoDto>,
    /// Macro candidates.
    pub macros: Vec<VbaProcedureInfoDto>,
    /// UDF candidates.
    pub udfs: Vec<VbaProcedureInfoDto>,
    /// Event procedure entries.
    pub event_procedures: Vec<VbaEventProcedureInfoDto>,
    /// UserForm definitions.
    pub forms: Vec<VbaFormInfoDto>,
    /// Project parse warnings.
    pub warnings: Vec<VbaWarningInfoDto>,
    /// Compile/static diagnostics.
    pub diagnostics: Vec<VbaDiagnosticInfoDto>,
}

/// Inventory summary counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaInventorySummaryDto {
    /// Number of modules.
    pub module_count: u64,
    /// Number of procedures.
    pub procedure_count: u64,
    /// Number of macros.
    pub macro_count: u64,
    /// Number of UDFs.
    pub udf_count: u64,
    /// Number of event procedures.
    pub event_procedure_count: u64,
    /// Number of forms.
    pub form_count: u64,
    /// Number of warnings.
    pub warning_count: u64,
    /// Number of error diagnostics.
    pub error_diagnostic_count: u64,
    /// Number of warning diagnostics.
    pub warning_diagnostic_count: u64,
}

/// Module kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaModuleKindDto {
    /// Standard module.
    Standard,
    /// Class module.
    Class,
    /// Document module.
    Document,
    /// Form module.
    Form,
}

/// Module inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaModuleInfoDto {
    /// Module name.
    pub name: String,
    /// Module kind.
    pub kind: VbaModuleKindDto,
    /// Procedure/event count.
    pub procedure_count: u64,
    /// Variables.
    pub variables: Vec<String>,
    /// Constants.
    pub constants: Vec<String>,
    /// Types.
    pub types: Vec<String>,
    /// Enums.
    pub enums: Vec<String>,
}

/// Procedure kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaProcedureKindDto {
    /// Sub.
    Sub,
    /// Function.
    Function,
    /// Property Get.
    PropertyGet,
    /// Property Let.
    PropertyLet,
    /// Property Set.
    PropertySet,
    /// Event declaration.
    Event,
}

/// Procedure visibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaVisibilityDto {
    /// Public.
    Public,
    /// Private.
    Private,
    /// Friend.
    Friend,
}

/// Parameter passing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaPassModeDto {
    /// ByVal.
    ByVal,
    /// ByRef.
    ByRef,
}

/// Parameter inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaParameterInfoDto {
    /// Parameter name.
    pub name: String,
    /// Pass mode.
    pub pass_mode: Option<VbaPassModeDto>,
    /// Optional flag.
    pub optional: bool,
    /// ParamArray flag.
    pub param_array: bool,
    /// Array flag.
    pub is_array: bool,
    /// Type name.
    pub type_name: Option<String>,
}

/// Procedure inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaProcedureInfoDto {
    /// Module name.
    pub module: String,
    /// Procedure name.
    pub name: String,
    /// Qualified name.
    pub qualified_name: String,
    /// Procedure kind.
    pub kind: VbaProcedureKindDto,
    /// Visibility.
    pub visibility: VbaVisibilityDto,
    /// Macro candidate flag.
    pub is_macro: bool,
    /// UDF candidate flag.
    pub is_udf: bool,
    /// Event procedure flag.
    pub is_event_procedure: bool,
    /// Parameters.
    pub parameters: Vec<VbaParameterInfoDto>,
    /// Return type.
    pub return_type: Option<String>,
    /// Start line.
    pub start_line: Option<u32>,
}

/// Event procedure inventory record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaEventProcedureInfoDto {
    /// Module name.
    pub module: String,
    /// Module kind.
    pub module_kind: VbaModuleKindDto,
    /// Procedure name.
    pub name: String,
    /// Object prefix.
    pub object_name: String,
    /// Event suffix.
    pub event_name: String,
    /// Parameters.
    pub parameters: Vec<VbaParameterInfoDto>,
}

/// Form inventory record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaFormInfoDto {
    /// Form name.
    pub name: String,
    /// Form spec.
    pub spec: VbaFormSpecDto,
}

/// Parse warning record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaWarningInfoDto {
    /// Warning code.
    pub code: String,
    /// Warning message.
    pub message: String,
    /// Optional stream offset.
    pub offset: Option<u32>,
}

/// Diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VbaDiagnosticSeverityDto {
    /// Error.
    Error,
    /// Warning.
    Warning,
    /// Info.
    Info,
}

/// Compile/static diagnostic record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VbaDiagnosticInfoDto {
    /// Diagnostic code.
    pub code: String,
    /// Severity.
    pub severity: VbaDiagnosticSeverityDto,
    /// Message.
    pub message: String,
    /// Module name.
    pub module: String,
    /// Procedure name.
    pub procedure: Option<String>,
    /// Source line.
    pub line: Option<u32>,
    /// Source column.
    pub column: Option<u32>,
}
