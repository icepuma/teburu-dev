use super::{
    BTreeMap, FormDefinition, ModuleKind, PassMode, ProcedureKind, Program, SymbolDiagnostic,
    SymbolSeverity, VbaProject, Visibility,
};

/// Procedure/function parameter inventory record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaParameterInfo {
    /// Parameter name.
    pub name: String,
    /// Declared pass mode (`None` = default `ByRef`).
    pub pass_mode: Option<PassMode>,
    /// Whether `Optional`.
    pub optional: bool,
    /// Whether `ParamArray`.
    pub param_array: bool,
    /// Whether array parameter.
    pub is_array: bool,
    /// Declared type name.
    pub type_name: Option<String>,
}

/// Procedure inventory record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaProcedureInfo {
    /// Module name.
    pub module: String,
    /// Procedure name.
    pub name: String,
    /// Module-qualified name (`Module.Procedure`).
    pub qualified_name: String,
    /// Procedure kind.
    pub kind: ProcedureKind,
    /// Declared visibility.
    pub visibility: Visibility,
    /// Whether callable as a public macro.
    pub is_macro: bool,
    /// Whether a public UDF candidate.
    pub is_udf: bool,
    /// Whether this looks like an event handler procedure.
    pub is_event_procedure: bool,
    /// Parameters in order.
    pub parameters: Vec<VbaParameterInfo>,
    /// Declared return type name.
    pub return_type: Option<String>,
    /// One-based start line of the declaration.
    pub start_line: Option<u32>,
}

/// Event procedure inventory record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaEventProcedureInfo {
    /// Module name.
    pub module: String,
    /// Module kind.
    pub module_kind: ModuleKind,
    /// Procedure name.
    pub name: String,
    /// Object prefix before `_`.
    pub object_name: String,
    /// Event suffix after `_`.
    pub event_name: String,
    /// Parameters in order.
    pub parameters: Vec<VbaParameterInfo>,
}

/// Module inventory record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaModuleInfo {
    /// Module name.
    pub name: String,
    /// Module kind.
    pub kind: ModuleKind,
    /// Declared procedure/event count.
    pub procedure_count: usize,
    /// Module-level variable names.
    pub variables: Vec<String>,
    /// Module-level constant names.
    pub constants: Vec<String>,
    /// User-defined type names.
    pub types: Vec<String>,
    /// Enum names.
    pub enums: Vec<String>,
}

/// UserForm design inventory record.
#[derive(Debug, Clone, PartialEq)]
pub struct VbaFormInfo {
    /// Form/module name.
    pub name: String,
    /// Structured form specification.
    pub spec: crate::capability::FormSpec,
}

/// Project parse warning record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaWarningInfo {
    /// Stable warning code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// Optional byte offset in the affected stream.
    pub offset: Option<u32>,
}

/// Symbol/compile diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VbaDiagnosticSeverity {
    /// Error.
    Error,
    /// Warning.
    Warning,
    /// Information.
    Info,
}

impl VbaDiagnosticSeverity {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

/// Compile/static symbol diagnostic record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaDiagnosticInfo {
    /// Stable code.
    pub code: String,
    /// Severity.
    pub severity: VbaDiagnosticSeverity,
    /// Human-readable message.
    pub message: String,
    /// Module name.
    pub module: String,
    /// Procedure name, if any.
    pub procedure: Option<String>,
    /// One-based source line, if available.
    pub line: Option<u32>,
    /// One-based source column, if available.
    pub column: Option<u32>,
}

/// Deterministic read-only inventory of a VBA project/program/forms.
#[derive(Debug, Clone, PartialEq)]
pub struct VbaInventory {
    /// Project name from `PROJECT` metadata.
    pub project_name: Option<String>,
    /// Project code page.
    pub codepage: u16,
    /// Whether the project is protected/locked.
    pub protected: bool,
    /// Whether execution is permitted (unprotected or verified password).
    pub executable: bool,
    /// Modules in module order.
    pub modules: Vec<VbaModuleInfo>,
    /// All procedures.
    pub procedures: Vec<VbaProcedureInfo>,
    /// Public macro candidates.
    pub macros: Vec<VbaProcedureInfo>,
    /// Public UDF candidates.
    pub udfs: Vec<VbaProcedureInfo>,
    /// Event handler procedures.
    pub event_procedures: Vec<VbaEventProcedureInfo>,
    /// Parsed UserForms.
    pub forms: Vec<VbaFormInfo>,
    /// Project parse warnings.
    pub warnings: Vec<VbaWarningInfo>,
    /// Program/compile/static diagnostics.
    pub diagnostics: Vec<VbaDiagnosticInfo>,
}

impl VbaInventory {
    /// Builds a deterministic inventory from a parsed project, compiled
    /// program, and parsed forms. `executable` indicates password/protection
    /// permission for execution.
    #[must_use]
    pub fn from_project(
        project: &VbaProject,
        program: &Program,
        forms: &[FormDefinition],
        executable: bool,
    ) -> Self {
        Self::build(project, program, forms, executable)
    }

    pub(super) fn build(
        project: &VbaProject,
        program: &Program,
        forms: &[FormDefinition],
        executable: bool,
    ) -> Self {
        let index = program.index();
        let module_kind_by_name: BTreeMap<&str, ModuleKind> = index
            .modules
            .iter()
            .map(|module| (module.name.as_str(), module.kind))
            .collect();
        let modules = index
            .modules
            .iter()
            .map(|module| VbaModuleInfo {
                name: module.name.clone(),
                kind: module.kind,
                procedure_count: module.procedure_count,
                variables: module.variables.clone(),
                constants: module.constants.clone(),
                types: module.types.clone(),
                enums: module.enums.clone(),
            })
            .collect();
        let procedures: Vec<VbaProcedureInfo> =
            index.procedures.iter().map(procedure_info).collect();
        let macros = index
            .macros
            .iter()
            .filter_map(|candidate| {
                procedures.iter().find(|info| {
                    info.module.eq_ignore_ascii_case(&candidate.module)
                        && info.name.eq_ignore_ascii_case(&candidate.name)
                        && info.is_macro
                })
            })
            .cloned()
            .collect();
        let udfs = index
            .udfs
            .iter()
            .filter_map(|candidate| {
                procedures.iter().find(|info| {
                    info.module.eq_ignore_ascii_case(&candidate.module)
                        && info.name.eq_ignore_ascii_case(&candidate.name)
                        && info.is_udf
                })
            })
            .cloned()
            .collect();
        let event_procedures = index
            .event_procedures
            .iter()
            .map(|event| VbaEventProcedureInfo {
                module: event.module.clone(),
                module_kind: module_kind_by_name
                    .get(event.module.as_str())
                    .copied()
                    .unwrap_or(event.module_kind),
                name: event.name.clone(),
                object_name: event.object_name.clone(),
                event_name: event.event_name.clone(),
                parameters: event.parameters.iter().map(parameter_info).collect(),
            })
            .collect();
        let forms = forms
            .iter()
            .map(|form| VbaFormInfo {
                name: form.name.clone(),
                spec: form.spec.clone(),
            })
            .collect();
        let warnings = project
            .warnings()
            .iter()
            .map(|warning| VbaWarningInfo {
                code: warning.code.to_string(),
                message: warning.message.clone(),
                offset: warning.offset,
            })
            .collect();
        let diagnostics = program.diagnostics().iter().map(diagnostic_info).collect();
        Self {
            project_name: project.metadata().name.clone(),
            codepage: project.metadata().codepage,
            protected: project.is_protected(),
            executable,
            modules,
            procedures,
            macros,
            udfs,
            event_procedures,
            forms,
            warnings,
            diagnostics,
        }
    }

    /// Lists macro candidates as `Module.Procedure` strings.
    #[must_use]
    pub fn macro_names(&self) -> Vec<String> {
        self.macros
            .iter()
            .map(|info| info.qualified_name.clone())
            .collect()
    }

    /// Lists UDF candidates as `Module.Procedure` strings.
    #[must_use]
    pub fn udf_names(&self) -> Vec<String> {
        self.udfs
            .iter()
            .map(|info| info.qualified_name.clone())
            .collect()
    }

    /// Lists procedure names as `Module.Procedure` strings.
    #[must_use]
    pub fn procedure_names(&self) -> Vec<String> {
        self.procedures
            .iter()
            .map(|info| info.qualified_name.clone())
            .collect()
    }

    /// Lists form names.
    #[must_use]
    pub fn form_names(&self) -> Vec<String> {
        self.forms.iter().map(|form| form.name.clone()).collect()
    }
}

fn parameter_info(parameter: &crate::symbols::ParameterSymbol) -> VbaParameterInfo {
    VbaParameterInfo {
        name: parameter.name.clone(),
        pass_mode: parameter.pass_mode,
        optional: parameter.optional,
        param_array: parameter.param_array,
        is_array: parameter.is_array,
        type_name: parameter.type_name.clone(),
    }
}

fn procedure_info(symbol: &crate::symbols::ProcedureSymbol) -> VbaProcedureInfo {
    VbaProcedureInfo {
        module: symbol.module.clone(),
        name: symbol.name.clone(),
        qualified_name: format!("{}.{}", symbol.module, symbol.name),
        kind: symbol.kind,
        visibility: symbol.visibility,
        is_macro: symbol.is_macro_candidate,
        is_udf: symbol.is_udf_candidate,
        is_event_procedure: symbol.is_event_procedure,
        parameters: symbol.parameters.iter().map(parameter_info).collect(),
        return_type: symbol.return_type.clone(),
        start_line: Some(symbol.span.start_line),
    }
}

fn diagnostic_info(diagnostic: &SymbolDiagnostic) -> VbaDiagnosticInfo {
    VbaDiagnosticInfo {
        code: diagnostic.code.clone(),
        severity: match diagnostic.severity {
            SymbolSeverity::Error => VbaDiagnosticSeverity::Error,
            SymbolSeverity::Warning => VbaDiagnosticSeverity::Warning,
            SymbolSeverity::Info => VbaDiagnosticSeverity::Info,
        },
        message: diagnostic.message.clone(),
        module: diagnostic.module.clone(),
        procedure: diagnostic.procedure.clone(),
        line: diagnostic.span.map(|span| span.start_line),
        column: diagnostic.span.map(|span| span.start_column),
    }
}
