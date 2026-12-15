//! Module/procedure/event symbol index and semantic/sandbox diagnostics.
//!
//! Integrates parsed module ASTs with the read-only [`VbaProject`] metadata:
//! builds procedure/event/UDF tables, checks visibility and duplicate names,
//! runs `Option Explicit` checks, detects ambiguous unqualified calls, and
//! statically surfaces sandbox denials for OS-specific `Declare`, `Shell`,
//! arbitrary `CreateObject`/`GetObject`, registry helpers, and UI automation.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{
    CaseClause, CasePattern, Expr, ExprKind, ForEachStmt, ForStmt, IfStmt, Module, ModuleDecl,
    SelectCaseStmt, Stmt, StmtKind,
};
use crate::lexer::Span;
use crate::module::{
    ModuleKind, ModuleMetadata, ModuleOptions, PassMode, ProcedureKind, Visibility,
};
use crate::parser::{ParseError, ParserLimits, parse_module_named};
use crate::project::VbaProject;

/// Parsed module tied to project metadata (name/kind).
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedModule {
    /// Module name from project metadata (`VBA/dir` / `Attribute VB_Name`).
    pub name: String,
    /// Module kind.
    pub kind: ModuleKind,
    /// Parsed AST.
    pub module: Module,
}

pub(crate) fn project_module_results<'a>(
    project: &'a VbaProject,
    limits: &'a ParserLimits,
    structured_files: bool,
) -> impl Iterator<Item = (&'a ModuleMetadata, Result<ParsedModule, ParseError>)> {
    let constants =
        crate::parser::project_constants(project.metadata().constants.as_deref(), limits);
    project.modules().iter().map(move |metadata| {
        let result = constants
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|constants| {
                let mut module = crate::parser::parse_module_with_options(
                    &metadata.source,
                    limits,
                    structured_files,
                    Some(constants),
                )?;
                module.name.get_or_insert_with(|| metadata.name.clone());
                Ok(ParsedModule {
                    name: metadata.name.clone(),
                    kind: metadata.kind,
                    module,
                })
            });
        (metadata, result)
    })
}

/// Parse all modules of a [`VbaProject`] into ASTs, collecting per-module
/// parse failures as diagnostics instead of aborting.
#[must_use]
pub fn parse_project_modules(project: &VbaProject, limits: &ParserLimits) -> ProjectModules {
    let mut modules = Vec::new();
    let mut diagnostics = Vec::new();
    for (metadata, result) in project_module_results(project, limits, false) {
        match result {
            Ok(module) => modules.push(module),
            Err(error) => diagnostics.push(SymbolDiagnostic {
                code: error.code().to_string(),
                severity: SymbolSeverity::Error,
                message: error.message.clone(),
                module: metadata.name.clone(),
                procedure: None,
                span: Some(error.span),
            }),
        }
    }
    ProjectModules {
        modules,
        diagnostics,
    }
}

/// Result of parsing all modules in a project.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectModules {
    /// Successfully parsed modules in project order.
    pub modules: Vec<ParsedModule>,
    /// Parse diagnostics for modules that failed to parse.
    pub diagnostics: Vec<SymbolDiagnostic>,
}

/// Parses a single project module's metadata into a [`ParsedModule`].
///
/// # Errors
///
/// Returns the first [`ParseError`] in the module source.
pub fn parse_project_module(
    metadata: &ModuleMetadata,
    limits: &ParserLimits,
) -> Result<ParsedModule, ParseError> {
    let module = parse_module_named(&metadata.source, Some(&metadata.name), limits)?;
    Ok(ParsedModule {
        name: metadata.name.clone(),
        kind: metadata.kind,
        module,
    })
}

/// Severity of an index/semantic diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolSeverity {
    /// Static error (parse, duplicate, undeclared, sandbox denial).
    Error,
    /// Non-fatal warning.
    Warning,
    /// Informational note.
    Info,
}

/// Typed semantic/sandbox diagnostic produced by the symbol index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDiagnostic {
    /// Stable machine-readable code.
    pub code: String,
    /// Severity.
    pub severity: SymbolSeverity,
    /// Human-readable message.
    pub message: String,
    /// Module name where the issue occurred.
    pub module: String,
    /// Procedure name, when inside a procedure body.
    pub procedure: Option<String>,
    /// Source span when available.
    pub span: Option<Span>,
}

impl SymbolDiagnostic {
    fn new(
        code: impl Into<String>,
        severity: SymbolSeverity,
        message: impl Into<String>,
        module: &str,
        procedure: Option<&str>,
        span: Option<Span>,
    ) -> Self {
        Self {
            code: code.into(),
            severity,
            message: message.into(),
            module: module.to_string(),
            procedure: procedure.map(str::to_string),
            span,
        }
    }
}

/// Parameter summary in the symbol index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterSymbol {
    /// Parameter name.
    pub name: String,
    /// Declared passing mode; `None` means default `ByRef`.
    pub pass_mode: Option<PassMode>,
    /// `Optional` flag.
    pub optional: bool,
    /// `ParamArray` flag.
    pub param_array: bool,
    /// Array parameter flag.
    pub is_array: bool,
    /// Declared type name, if any.
    pub type_name: Option<String>,
}

/// Procedure symbol in the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureSymbol {
    /// Module name.
    pub module: String,
    /// Module kind.
    pub module_kind: ModuleKind,
    /// Procedure name (original spelling).
    pub name: String,
    /// Procedure kind.
    pub kind: ProcedureKind,
    /// Declared visibility.
    pub visibility: Visibility,
    /// Whether marked `Default`.
    pub is_default: bool,
    /// Whether marked `Static`.
    pub is_static: bool,
    /// Parameters.
    pub parameters: Vec<ParameterSymbol>,
    /// Return type name for functions/properties.
    pub return_type: Option<String>,
    /// Source span.
    pub span: Span,
    /// Whether this looks like an event procedure (document/form/class).
    pub is_event_procedure: bool,
    /// Whether this is a public UDF/macro candidate in a standard module.
    pub is_udf_candidate: bool,
    /// Whether this is a public macro candidate (Sub or Function in a
    /// standard/document/form module).
    pub is_macro_candidate: bool,
}

impl ProcedureSymbol {
    /// Returns the effective passing mode for a parameter (`ByRef` default).
    #[must_use]
    pub fn effective_pass_mode(&self, index: usize) -> Option<PassMode> {
        self.parameters
            .get(index)
            .map(|param| param.pass_mode.unwrap_or(PassMode::ByRef))
    }
}

/// UDF candidate entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdfCandidate {
    /// Module name.
    pub module: String,
    /// Procedure name.
    pub name: String,
    /// Procedure kind (`Function` for UDFs, `Sub` for macros).
    pub kind: ProcedureKind,
    /// Visibility.
    pub visibility: Visibility,
    /// Source span.
    pub span: Span,
}

/// Event procedure entry extracted from document/form/class modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventProcedureSymbol {
    /// Module name.
    pub module: String,
    /// Module kind.
    pub module_kind: ModuleKind,
    /// Procedure name (for example `Workbook_Open`).
    pub name: String,
    /// Object prefix before the first underscore (for example `Workbook`).
    pub object_name: String,
    /// Event suffix after the first underscore (for example `Open`).
    pub event_name: String,
    /// Parameter summary (signature).
    pub parameters: Vec<ParameterSymbol>,
    /// Source span.
    pub span: Span,
}

/// Event declaration (`Public Event Changed(...)`) entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventDeclarationSymbol {
    /// Module name.
    pub module: String,
    /// Event name.
    pub name: String,
    /// Visibility.
    pub visibility: Visibility,
    /// Parameters.
    pub parameters: Vec<ParameterSymbol>,
    /// Source span.
    pub span: Span,
}

/// Enum member entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumMemberSymbol {
    /// Module name.
    pub module: String,
    /// Enum name.
    pub enum_name: String,
    /// Member name.
    pub name: String,
    /// Source span.
    pub span: Span,
}

/// Module-level summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSummary {
    /// Module name.
    pub name: String,
    /// Module kind.
    pub kind: ModuleKind,
    /// Module options.
    pub options: ModuleOptions,
    /// Number of declared procedures/events.
    pub procedure_count: usize,
    /// Module-level variable names (original spelling).
    pub variables: Vec<String>,
    /// Module-level constant names.
    pub constants: Vec<String>,
    /// UDT type names.
    pub types: Vec<String>,
    /// Enum type names.
    pub enums: Vec<String>,
    /// `Implements` interface names.
    pub implements: Vec<String>,
    /// `WithEvents` variable names.
    pub with_events: Vec<String>,
}

/// Resolved visibility query outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Exactly one accessible procedure matched (index into `SymbolIndex::procedures`).
    Unique(usize),
    /// Multiple public/project-visible procedures matched across modules.
    Ambiguous(Vec<usize>),
    /// Matching procedure(s) exist but are private to another module.
    Inaccessible(Vec<usize>),
    /// No procedure with that name exists.
    NotFound,
}

/// Procedure/event/symbol index for parsed modules.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolIndex {
    /// Module summaries in source order.
    pub modules: Vec<ModuleSummary>,
    /// Procedure symbols in module/source order.
    pub procedures: Vec<ProcedureSymbol>,
    /// Detected event procedures.
    pub event_procedures: Vec<EventProcedureSymbol>,
    /// Declared custom events.
    pub event_declarations: Vec<EventDeclarationSymbol>,
    /// Public UDF candidates (public `Function` in standard modules).
    pub udfs: Vec<UdfCandidate>,
    /// Public macro candidates (public `Sub`/`Function` outside class modules).
    pub macros: Vec<UdfCandidate>,
    /// Enum members.
    pub enum_members: Vec<EnumMemberSymbol>,
    /// Module/global variable symbols: (module, name, visibility, is_with_events, type_name).
    pub variables: Vec<VariableSymbol>,
    /// Module constants: (module, name).
    pub constants: Vec<ConstSymbol>,
    /// UDT types: (module, name).
    pub udts: Vec<TypeSymbol>,
    /// Enums: (module, name).
    pub enums: Vec<TypeSymbol>,
    /// Diagnostics in deterministic order.
    pub diagnostics: Vec<SymbolDiagnostic>,
}

/// Module/global variable symbol summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableSymbol {
    /// Module name.
    pub module: String,
    /// Variable name.
    pub name: String,
    /// Effective visibility (module `Dim` defaults to Private).
    pub visibility: Visibility,
    /// Whether declared `WithEvents`.
    pub is_with_events: bool,
    /// Whether an array.
    pub is_array: bool,
    /// Declared type name, if any.
    pub type_name: Option<String>,
}

/// Module constant symbol summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstSymbol {
    /// Module name.
    pub module: String,
    /// Constant name.
    pub name: String,
    /// Effective visibility (module constants default to Private).
    pub visibility: Visibility,
}

/// UDT/Enum type symbol summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSymbol {
    /// Module name.
    pub module: String,
    /// Type/enum name.
    pub name: String,
    /// Visibility.
    pub visibility: Visibility,
}

impl SymbolIndex {
    /// Builds a symbol index for parsed modules.
    #[must_use]
    pub fn from_parsed(modules: &[ParsedModule]) -> Self {
        let mut index = Self {
            modules: Vec::new(),
            procedures: Vec::new(),
            event_procedures: Vec::new(),
            event_declarations: Vec::new(),
            udfs: Vec::new(),
            macros: Vec::new(),
            enum_members: Vec::new(),
            variables: Vec::new(),
            constants: Vec::new(),
            udts: Vec::new(),
            enums: Vec::new(),
            diagnostics: Vec::new(),
        };
        index.collect_symbols(modules);
        index.check_duplicates(modules);
        index.check_bodies(modules);
        index
    }

    fn collect_symbols(&mut self, modules: &[ParsedModule]) {
        for parsed in modules {
            let module_name = parsed.name.clone();
            let mut summary = ModuleSummary {
                name: parsed.name.clone(),
                kind: parsed.kind,
                options: parsed.module.options,
                procedure_count: 0,
                variables: Vec::new(),
                constants: Vec::new(),
                types: Vec::new(),
                enums: Vec::new(),
                implements: Vec::new(),
                with_events: Vec::new(),
            };
            for decl in &parsed.module.declarations {
                match decl {
                    ModuleDecl::Variable(var) => {
                        let visibility = var.visibility.unwrap_or(Visibility::Private);
                        for spec in &var.decls {
                            summary.variables.push(spec.name.clone());
                            if var.is_with_events {
                                summary.with_events.push(spec.name.clone());
                            }
                            self.variables.push(VariableSymbol {
                                module: module_name.clone(),
                                name: spec.name.clone(),
                                visibility,
                                is_with_events: var.is_with_events,
                                is_array: spec.is_array,
                                type_name: spec.type_name.as_ref().map(|ty| ty.name.clone()),
                            });
                        }
                    }
                    ModuleDecl::Const(decl) => {
                        let visibility = decl.visibility.unwrap_or(Visibility::Private);
                        for spec in &decl.decls {
                            summary.constants.push(spec.name.clone());
                            self.constants.push(ConstSymbol {
                                module: module_name.clone(),
                                name: spec.name.clone(),
                                visibility,
                            });
                        }
                    }
                    ModuleDecl::Type(decl) => {
                        let visibility = decl.visibility.unwrap_or(Visibility::Private);
                        summary.types.push(decl.name.clone());
                        self.udts.push(TypeSymbol {
                            module: module_name.clone(),
                            name: decl.name.clone(),
                            visibility,
                        });
                    }
                    ModuleDecl::Enum(decl) => {
                        let visibility = decl.visibility.unwrap_or(Visibility::Private);
                        summary.enums.push(decl.name.clone());
                        self.enums.push(TypeSymbol {
                            module: module_name.clone(),
                            name: decl.name.clone(),
                            visibility,
                        });
                        for member in &decl.members {
                            self.enum_members.push(EnumMemberSymbol {
                                module: module_name.clone(),
                                enum_name: decl.name.clone(),
                                name: member.name.clone(),
                                span: member.span,
                            });
                        }
                    }
                    ModuleDecl::Procedure(proc) => {
                        summary.procedure_count += 1;
                        let parameters = summarize_parameters(&proc.params);
                        let is_event_procedure = is_event_procedure_name(parsed.kind, &proc.name);
                        let standard_like = matches!(
                            parsed.kind,
                            ModuleKind::Standard | ModuleKind::Document | ModuleKind::Form
                        );
                        let is_udf_candidate = parsed.kind == ModuleKind::Standard
                            && proc.kind == ProcedureKind::Function
                            && proc.visibility == Visibility::Public;
                        let is_macro_candidate = standard_like
                            && matches!(proc.kind, ProcedureKind::Sub | ProcedureKind::Function)
                            && proc.visibility == Visibility::Public;
                        self.procedures.push(ProcedureSymbol {
                            module: module_name.clone(),
                            module_kind: parsed.kind,
                            name: proc.name.clone(),
                            kind: proc.kind,
                            visibility: proc.visibility,
                            is_default: proc.is_default,
                            is_static: proc.is_static,
                            parameters,
                            return_type: proc.return_type.as_ref().map(|ty| ty.name.clone()),
                            span: proc.span,
                            is_event_procedure,
                            is_udf_candidate,
                            is_macro_candidate,
                        });
                        if is_udf_candidate || is_macro_candidate {
                            let candidate = UdfCandidate {
                                module: module_name.clone(),
                                name: proc.name.clone(),
                                kind: proc.kind,
                                visibility: proc.visibility,
                                span: proc.span,
                            };
                            if is_udf_candidate {
                                self.udfs.push(candidate.clone());
                            }
                            if is_macro_candidate {
                                self.macros.push(candidate);
                            }
                        }
                        if is_event_procedure {
                            let (object_name, event_name) = split_event_name(&proc.name);
                            self.event_procedures.push(EventProcedureSymbol {
                                module: module_name.clone(),
                                module_kind: parsed.kind,
                                name: proc.name.clone(),
                                object_name,
                                event_name,
                                parameters: summarize_parameters(&proc.params),
                                span: proc.span,
                            });
                        }
                    }
                    ModuleDecl::Event(event) => {
                        summary.procedure_count += 1;
                        self.event_declarations.push(EventDeclarationSymbol {
                            module: module_name.clone(),
                            name: event.name.clone(),
                            visibility: event.visibility,
                            parameters: summarize_parameters(&event.params),
                            span: event.span,
                        });
                    }
                    ModuleDecl::Declare(decl) => {
                        self.diagnostics.push(SymbolDiagnostic::new(
                            "vba.sandbox.declare_blocked",
                            SymbolSeverity::Error,
                            format!(
                                "external Declare '{}' (Lib \"{}\") is blocked in the sandbox",
                                decl.name, decl.lib
                            ),
                            &module_name,
                            None,
                            Some(decl.span),
                        ));
                    }
                    ModuleDecl::Implements { name, .. } => {
                        summary.implements.push(name.clone());
                    }
                }
            }
            self.modules.push(summary);
        }
    }

    fn check_duplicates(&mut self, modules: &[ParsedModule]) {
        for (parsed, summary) in modules.iter().zip(&self.modules) {
            let module_name = &parsed.name;
            let mut proc_names: BTreeMap<String, Vec<ProcedureKind>> = BTreeMap::new();
            let mut all_top_level: BTreeMap<String, (String, Span)> = BTreeMap::new();
            let mut report = Vec::new();
            for decl in &parsed.module.declarations {
                match decl {
                    ModuleDecl::Procedure(proc) => {
                        let key = proc.name.to_ascii_lowercase();
                        let kinds = proc_names.entry(key.clone()).or_default();
                        let is_property = |kind: ProcedureKind| {
                            matches!(
                                kind,
                                ProcedureKind::PropertyGet
                                    | ProcedureKind::PropertyLet
                                    | ProcedureKind::PropertySet
                            )
                        };
                        let property_kind = is_property(proc.kind);
                        let conflict = if property_kind {
                            kinds
                                .iter()
                                .any(|kind| *kind == proc.kind || !is_property(*kind))
                        } else {
                            !kinds.is_empty()
                        };
                        if conflict {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_procedure",
                                SymbolSeverity::Error,
                                format!(
                                    "duplicate procedure '{}' in module '{module_name}'",
                                    proc.name
                                ),
                                module_name,
                                Some(&proc.name),
                                Some(proc.span),
                            ));
                        }
                        kinds.push(proc.kind);
                        if let Some((previous, _)) = all_top_level.get(&key) {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_name",
                                SymbolSeverity::Error,
                                format!(
                                    "procedure '{}' conflicts with {previous} '{}'",
                                    proc.name, proc.name
                                ),
                                module_name,
                                Some(&proc.name),
                                Some(proc.span),
                            ));
                        } else {
                            all_top_level.insert(key, ("procedure".to_string(), proc.span));
                        }
                    }
                    ModuleDecl::Variable(var) => {
                        for spec in &var.decls {
                            let key = spec.name.to_ascii_lowercase();
                            if let Some((previous, _)) = all_top_level.get(&key) {
                                report.push(SymbolDiagnostic::new(
                                    "vba.semantic.duplicate_variable",
                                    SymbolSeverity::Error,
                                    format!(
                                        "variable '{}' conflicts with {previous} of the same name",
                                        spec.name
                                    ),
                                    module_name,
                                    None,
                                    Some(spec.span),
                                ));
                            } else {
                                all_top_level.insert(key, ("variable".to_string(), spec.span));
                            }
                        }
                    }
                    ModuleDecl::Const(decl) => {
                        for spec in &decl.decls {
                            let key = spec.name.to_ascii_lowercase();
                            if let Some((previous, _)) = all_top_level.get(&key) {
                                report.push(SymbolDiagnostic::new(
                                    "vba.semantic.duplicate_variable",
                                    SymbolSeverity::Error,
                                    format!(
                                        "constant '{}' conflicts with {previous} of the same name",
                                        spec.name
                                    ),
                                    module_name,
                                    None,
                                    Some(spec.span),
                                ));
                            } else {
                                all_top_level.insert(key, ("constant".to_string(), spec.span));
                            }
                        }
                    }
                    ModuleDecl::Type(decl) => {
                        let key = decl.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("type".to_string(), decl.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_type",
                                SymbolSeverity::Error,
                                format!("duplicate type name '{}'", decl.name),
                                module_name,
                                None,
                                Some(decl.span),
                            ));
                        }
                    }
                    ModuleDecl::Enum(decl) => {
                        let key = decl.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("enum".to_string(), decl.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_type",
                                SymbolSeverity::Error,
                                format!("duplicate enum name '{}'", decl.name),
                                module_name,
                                None,
                                Some(decl.span),
                            ));
                        }
                        let mut members = BTreeSet::new();
                        for member in &decl.members {
                            if !members.insert(member.name.to_ascii_lowercase()) {
                                report.push(SymbolDiagnostic::new(
                                    "vba.semantic.duplicate_enum_member",
                                    SymbolSeverity::Error,
                                    format!(
                                        "duplicate enum member '{}' in '{}'",
                                        member.name, decl.name
                                    ),
                                    module_name,
                                    None,
                                    Some(member.span),
                                ));
                            }
                        }
                    }
                    ModuleDecl::Event(event) => {
                        let key = event.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("event".to_string(), event.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_name",
                                SymbolSeverity::Error,
                                format!("duplicate event name '{}'", event.name),
                                module_name,
                                None,
                                Some(event.span),
                            ));
                        }
                    }
                    ModuleDecl::Declare(decl) => {
                        let key = decl.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("declare".to_string(), decl.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_name",
                                SymbolSeverity::Error,
                                format!("duplicate declare name '{}'", decl.name),
                                module_name,
                                None,
                                Some(decl.span),
                            ));
                        }
                    }
                    ModuleDecl::Implements { .. } => {}
                }
            }
            let _ = summary;
            self.diagnostics.extend(report);
        }
    }

    fn check_bodies(&mut self, modules: &[ParsedModule]) {
        let module_map: BTreeMap<String, &ParsedModule> = modules
            .iter()
            .map(|parsed| (parsed.name.to_ascii_lowercase(), parsed))
            .collect();
        let all_variables: BTreeSet<String> = self
            .variables
            .iter()
            .map(|var| var.name.to_ascii_lowercase())
            .collect();
        let all_constants: BTreeSet<String> = self
            .constants
            .iter()
            .map(|constant| constant.name.to_ascii_lowercase())
            .collect();
        let all_enum_members: BTreeSet<String> = self
            .enum_members
            .iter()
            .map(|member| member.name.to_ascii_lowercase())
            .collect();
        let all_types: BTreeMap<String, (String, Visibility)> = self
            .udts
            .iter()
            .map(|ty| {
                (
                    ty.name.to_ascii_lowercase(),
                    (ty.module.clone(), ty.visibility),
                )
            })
            .collect();

        for parsed in modules {
            let index = self
                .modules
                .iter()
                .position(|summary| summary.name == parsed.name)
                .unwrap_or(0);
            let module_options = self
                .modules
                .get(index)
                .map_or(parsed.module.options, |s| s.options);
            let module_vars: BTreeSet<String> = self
                .variables
                .iter()
                .filter(|var| var.module == parsed.name)
                .map(|var| var.name.to_ascii_lowercase())
                .collect();
            let module_consts: BTreeSet<String> = self
                .constants
                .iter()
                .filter(|constant| constant.module == parsed.name)
                .map(|constant| constant.name.to_ascii_lowercase())
                .collect();
            let module_enum_members: BTreeSet<String> = self
                .enum_members
                .iter()
                .filter(|member| member.module == parsed.name)
                .map(|member| member.name.to_ascii_lowercase())
                .collect();
            let module_procs: BTreeSet<String> = self
                .procedures
                .iter()
                .filter(|proc| proc.module == parsed.name)
                .map(|proc| proc.name.to_ascii_lowercase())
                .collect();
            let declares: BTreeSet<String> = parsed
                .module
                .declares()
                .map(|decl| decl.name.to_ascii_lowercase())
                .collect();
            let local_udts: BTreeSet<String> = self
                .udts
                .iter()
                .filter(|ty| ty.module == parsed.name)
                .map(|ty| ty.name.to_ascii_lowercase())
                .collect();

            for decl in &parsed.module.declarations {
                match decl {
                    ModuleDecl::Procedure(proc) => {
                        let mut locals = LocalScope::default();
                        locals.names.insert(proc.name.to_ascii_lowercase());
                        for param in &proc.params {
                            locals.names.insert(param.name.to_ascii_lowercase());
                        }
                        collect_body_locals(&proc.body, &mut locals);
                        let ctx = BodyContext {
                            module: &parsed.name,
                            module_kind: parsed.kind,
                            procedure: Some(&proc.name),
                            explicit: module_options.explicit,
                            locals: &locals,
                            module_vars: &module_vars,
                            module_consts: &module_consts,
                            module_enum_members: &module_enum_members,
                            module_procs: &module_procs,
                            local_udts: &local_udts,
                            declares: &declares,
                            all_variables: &all_variables,
                            all_constants: &all_constants,
                            all_enum_members: &all_enum_members,
                            all_types: &all_types,
                            module_map: &module_map,
                        };
                        let mut diagnostics = Vec::new();
                        self.walk_body(&proc.body, &ctx, &mut diagnostics);
                        self.diagnostics.extend(diagnostics);
                    }
                    ModuleDecl::Variable(var) => {
                        // Denied WithEvents/host references are not statically
                        // rejected; WithEvents is parsed and indexed.
                        let _ = var;
                    }
                    _ => {}
                }
            }
        }
    }

    fn walk_body(
        &self,
        body: &[Stmt],
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        for stmt in body {
            self.walk_stmt(stmt, ctx, diagnostics);
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn walk_stmt(
        &self,
        stmt: &Stmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        match &stmt.kind {
            StmtKind::Assign { target, value, .. } => {
                self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
                self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
            }
            StmtKind::Call(expr) => {
                if let ExprKind::Name { name, .. } = &expr.kind {
                    let lower = name.to_ascii_lowercase();
                    if !ctx.locals.names.contains(&lower) && !ctx.module_vars.contains(&lower) {
                        self.walk_call_callee(expr, stmt.span, ctx, diagnostics);
                    } else {
                        self.walk_expr(expr, ctx, diagnostics, ExprRole::CallStatement);
                    }
                } else {
                    self.walk_expr(expr, ctx, diagnostics, ExprRole::CallStatement);
                }
            }
            StmtKind::Dim { decls, .. } => {
                for spec in decls {
                    if let Some(type_ref) = &spec.type_name {
                        self.check_type_ref(type_ref, ctx, diagnostics);
                    }
                    if let Some(bounds) = &spec.bounds {
                        for bound in bounds {
                            if let Some(lower) = &bound.lower {
                                self.walk_expr(lower, ctx, diagnostics, ExprRole::Value);
                            }
                            self.walk_expr(&bound.upper, ctx, diagnostics, ExprRole::Value);
                        }
                    }
                }
            }
            StmtKind::Const(decl) => {
                for spec in &decl.decls {
                    if let Some(type_ref) = &spec.type_name {
                        self.check_type_ref(type_ref, ctx, diagnostics);
                    }
                    self.walk_expr(&spec.value, ctx, diagnostics, ExprRole::Value);
                }
            }
            StmtKind::ReDim { decls, .. } => {
                for decl in decls {
                    if ctx.explicit && !ctx.is_declared(&decl.name) {
                        diagnostics.push(SymbolDiagnostic::new(
                            "vba.semantic.undeclared_identifier",
                            SymbolSeverity::Error,
                            format!("variable '{}' is not declared (Option Explicit)", decl.name),
                            ctx.module,
                            ctx.procedure,
                            Some(decl.span),
                        ));
                    }
                    for bound in &decl.bounds {
                        if let Some(lower) = &bound.lower {
                            self.walk_expr(lower, ctx, diagnostics, ExprRole::Value);
                        }
                        self.walk_expr(&bound.upper, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            StmtKind::Erase { targets } => {
                for target in targets {
                    self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
                }
            }
            StmtKind::If(if_stmt) => self.walk_if(if_stmt, ctx, diagnostics),
            StmtKind::SelectCase(select) => self.walk_select(select, ctx, diagnostics),
            StmtKind::For(for_stmt) => self.walk_for(for_stmt, ctx, diagnostics),
            StmtKind::ForEach(for_each) => self.walk_for_each(for_each, ctx, diagnostics),
            StmtKind::DoLoop(loop_stmt) => {
                if let Some((_, condition)) = &loop_stmt.pre_condition {
                    self.walk_expr(condition, ctx, diagnostics, ExprRole::Value);
                }
                self.walk_body(&loop_stmt.body, ctx, diagnostics);
                if let Some((_, condition)) = &loop_stmt.post_condition {
                    self.walk_expr(condition, ctx, diagnostics, ExprRole::Value);
                }
            }
            StmtKind::While(while_stmt) => {
                self.walk_expr(&while_stmt.condition, ctx, diagnostics, ExprRole::Value);
                self.walk_body(&while_stmt.body, ctx, diagnostics);
            }
            StmtKind::With(with_stmt) => {
                self.walk_expr(&with_stmt.expr, ctx, diagnostics, ExprRole::Value);
                self.walk_body(&with_stmt.body, ctx, diagnostics);
            }
            StmtKind::Exit(_)
            | StmtKind::GoTo(_)
            | StmtKind::GoSub(_)
            | StmtKind::Return
            | StmtKind::Label(_)
            | StmtKind::OnError(_)
            | StmtKind::Resume(_)
            | StmtKind::End => {}
            StmtKind::Error(expr) => self.walk_expr(expr, ctx, diagnostics, ExprRole::Value),
            StmtKind::File(file_stmt) => self.walk_file_stmt(file_stmt, ctx, diagnostics),
            StmtKind::RaiseEvent { args, .. } => {
                for arg in args {
                    if let Some(value) = &arg.value {
                        self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            StmtKind::Unsupported { operation, .. } => {
                if matches!(
                    operation.as_str(),
                    "open"
                        | "close"
                        | "print"
                        | "write"
                        | "input"
                        | "line"
                        | "kill"
                        | "mkdir"
                        | "rmdir"
                        | "chdir"
                        | "filecopy"
                        | "name"
                        | "seek"
                        | "reset"
                        | "lock"
                        | "unlock"
                ) {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.capability.file_statement_gated",
                        SymbolSeverity::Warning,
                        format!(
                            "file statement '{operation}' requires the VFS capability bridge and is unavailable in this slice"
                        ),
                        ctx.module,
                        ctx.procedure,
                        Some(stmt.span),
                    ));
                } else if operation == "raiseevent" {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.semantic.unsupported_raise_event",
                        SymbolSeverity::Warning,
                        "RaiseEvent is not implemented in this slice",
                        ctx.module,
                        ctx.procedure,
                        Some(stmt.span),
                    ));
                }
            }
        }
    }

    fn walk_file_stmt(
        &self,
        file_stmt: &crate::ast::FileStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        use crate::ast::FileStmt;
        match file_stmt {
            FileStmt::Open {
                path,
                number,
                record_len,
                ..
            } => {
                self.walk_expr(path, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                if let Some(record_len) = record_len {
                    self.walk_expr(record_len, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Close { numbers } => {
                for number in numbers {
                    self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Print { number, items } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                for item in items {
                    if let Some(expr) = &item.expr {
                        self.walk_expr(expr, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            FileStmt::Write { number, items } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                for item in items {
                    self.walk_expr(item, ctx, diagnostics, ExprRole::Value);
                }
            }
            FileStmt::Input { number, targets } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                for target in targets {
                    self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
                }
            }
            FileStmt::LineInput { number, target } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
            }
            FileStmt::Get {
                number,
                record,
                target,
            } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                if let Some(record) = record {
                    self.walk_expr(record, ctx, diagnostics, ExprRole::Value);
                }
                self.walk_expr(target, ctx, diagnostics, ExprRole::AssignmentTarget);
            }
            FileStmt::Put {
                number,
                record,
                value,
            } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                if let Some(record) = record {
                    self.walk_expr(record, ctx, diagnostics, ExprRole::Value);
                }
                self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Seek { number, position } => {
                self.walk_expr(number, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(position, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Kill { path }
            | FileStmt::MkDir { path }
            | FileStmt::RmDir { path }
            | FileStmt::ChDir { path } => {
                self.walk_expr(path, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::ChDrive { drive } => {
                self.walk_expr(drive, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::FileCopy {
                source,
                destination,
            } => {
                self.walk_expr(source, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(destination, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Name { old_path, new_path } => {
                self.walk_expr(old_path, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(new_path, ctx, diagnostics, ExprRole::Value);
            }
            FileStmt::Reset => {}
            FileStmt::Unsupported { operation, .. } => {
                diagnostics.push(SymbolDiagnostic::new(
                    "vba.capability.file_statement_unsupported",
                    SymbolSeverity::Warning,
                    format!("file statement '{operation}' is not supported by the VFS"),
                    ctx.module,
                    ctx.procedure,
                    None,
                ));
            }
        }
    }

    fn walk_if(
        &self,
        if_stmt: &IfStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        self.walk_expr(&if_stmt.condition, ctx, diagnostics, ExprRole::Value);
        self.walk_body(&if_stmt.then_branch, ctx, diagnostics);
        for branch in &if_stmt.else_ifs {
            self.walk_expr(&branch.condition, ctx, diagnostics, ExprRole::Value);
            self.walk_body(&branch.body, ctx, diagnostics);
        }
        self.walk_body(&if_stmt.else_branch, ctx, diagnostics);
    }

    fn walk_select(
        &self,
        select: &SelectCaseStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        self.walk_expr(&select.expr, ctx, diagnostics, ExprRole::Value);
        for clause in &select.cases {
            self.walk_case_clause(clause, ctx, diagnostics);
        }
    }

    fn walk_case_clause(
        &self,
        clause: &CaseClause,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        for pattern in &clause.patterns {
            match pattern {
                CasePattern::Value(expr) => {
                    self.walk_expr(expr, ctx, diagnostics, ExprRole::Value);
                }
                CasePattern::Range { lower, upper } => {
                    self.walk_expr(lower, ctx, diagnostics, ExprRole::Value);
                    self.walk_expr(upper, ctx, diagnostics, ExprRole::Value);
                }
                CasePattern::Is { operand, .. } => {
                    self.walk_expr(operand, ctx, diagnostics, ExprRole::Value);
                }
            }
        }
        self.walk_body(&clause.body, ctx, diagnostics);
    }

    fn walk_for(
        &self,
        for_stmt: &ForStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        if ctx.explicit && !ctx.is_declared(&for_stmt.variable) {
            diagnostics.push(SymbolDiagnostic::new(
                "vba.semantic.undeclared_identifier",
                SymbolSeverity::Error,
                format!(
                    "loop variable '{}' is not declared (Option Explicit)",
                    for_stmt.variable
                ),
                ctx.module,
                ctx.procedure,
                Some(for_stmt.span),
            ));
        }
        self.walk_expr(&for_stmt.start, ctx, diagnostics, ExprRole::Value);
        self.walk_expr(&for_stmt.end, ctx, diagnostics, ExprRole::Value);
        if let Some(step) = &for_stmt.step {
            self.walk_expr(step, ctx, diagnostics, ExprRole::Value);
        }
        self.walk_body(&for_stmt.body, ctx, diagnostics);
    }

    fn walk_for_each(
        &self,
        for_each: &ForEachStmt,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        if ctx.explicit && !ctx.is_declared(&for_each.variable) {
            diagnostics.push(SymbolDiagnostic::new(
                "vba.semantic.undeclared_identifier",
                SymbolSeverity::Error,
                format!(
                    "loop variable '{}' is not declared (Option Explicit)",
                    for_each.variable
                ),
                ctx.module,
                ctx.procedure,
                Some(for_each.span),
            ));
        }
        self.walk_expr(&for_each.collection, ctx, diagnostics, ExprRole::Value);
        self.walk_body(&for_each.body, ctx, diagnostics);
    }

    fn walk_expr(
        &self,
        expr: &Expr,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
        role: ExprRole,
    ) {
        match &expr.kind {
            ExprKind::Literal(_)
            | ExprKind::Me
            | ExprKind::Missing
            | ExprKind::Temp(_)
            | ExprKind::WithMember { .. } => {}
            ExprKind::Name { name, .. } => {
                self.check_name(name, expr.span, ctx, diagnostics, role);
            }
            ExprKind::Member { object, .. } => {
                self.walk_expr(object, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::Call { callee, args } => {
                self.walk_call_callee(callee, expr.span, ctx, diagnostics);
                for arg in args {
                    if let Some(value) = &arg.value {
                        self.walk_expr(value, ctx, diagnostics, ExprRole::Value);
                    }
                }
            }
            ExprKind::New { class_name } => {
                if !class_name.eq_ignore_ascii_case("collection")
                    && !ctx
                        .module_map
                        .values()
                        .any(|parsed| parsed.name.eq_ignore_ascii_case(class_name))
                {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.semantic.unknown_class",
                        SymbolSeverity::Error,
                        format!("class '{class_name}' is not defined in this project"),
                        ctx.module,
                        ctx.procedure,
                        Some(expr.span),
                    ));
                }
            }
            ExprKind::Paren(inner) | ExprKind::TypeOfIs { expr: inner, .. } => {
                self.walk_expr(inner, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::Unary { operand, .. } => {
                self.walk_expr(operand, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::Binary { left, right, .. } => {
                self.walk_expr(left, ctx, diagnostics, ExprRole::Value);
                self.walk_expr(right, ctx, diagnostics, ExprRole::Value);
            }
        }
    }

    fn walk_call_callee(
        &self,
        callee: &Expr,
        call_span: Span,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        match &callee.kind {
            ExprKind::Name { name, .. } => {
                let lower = name.to_ascii_lowercase();
                if let Some((code, description)) = denied_builtin(&lower) {
                    diagnostics.push(SymbolDiagnostic::new(
                        code,
                        SymbolSeverity::Error,
                        format!("{description} ('{name}') is blocked by the VBA sandbox"),
                        ctx.module,
                        ctx.procedure,
                        Some(callee.span),
                    ));
                    return;
                }
                if ctx.declares.contains(&lower) {
                    diagnostics.push(SymbolDiagnostic::new(
                        "vba.sandbox.declare_blocked",
                        SymbolSeverity::Error,
                        format!("call to external Declare '{name}' is blocked in the sandbox"),
                        ctx.module,
                        ctx.procedure,
                        Some(callee.span),
                    ));
                    return;
                }
                if ctx.explicit
                    && !ctx.locals.names.contains(&lower)
                    && !ctx.module_vars.contains(&lower)
                    && !ctx.module_consts.contains(&lower)
                    && !ctx.module_procs.contains(&lower)
                    && !crate::stdlib::is_builtin_function(&lower)
                    && !is_host_placeholder(&lower)
                {
                    let resolved = self.resolve_global_procedure(ctx.module, &lower);
                    if matches!(resolved, Resolution::NotFound | Resolution::Inaccessible(_)) {
                        diagnostics.push(SymbolDiagnostic::new(
                            "vba.semantic.undeclared_identifier",
                            SymbolSeverity::Error,
                            format!(
                                "procedure or variable '{name}' is not declared (Option Explicit)"
                            ),
                            ctx.module,
                            ctx.procedure,
                            Some(callee.span),
                        ));
                    }
                }
                // Ambiguity check for public procedures across modules.
                if !ctx.locals.names.contains(&lower)
                    && !ctx.module_vars.contains(&lower)
                    && !ctx.module_procs.contains(&lower)
                {
                    match self.resolve_global_procedure(ctx.module, &lower) {
                        Resolution::Ambiguous(indices) => {
                            let names: Vec<String> = indices
                                .iter()
                                .filter_map(|index| self.procedures.get(*index))
                                .map(|proc| format!("{}.{}", proc.module, proc.name))
                                .collect();
                            diagnostics.push(SymbolDiagnostic::new(
                                "vba.semantic.ambiguous_procedure",
                                SymbolSeverity::Error,
                                format!("call to '{name}' is ambiguous: {}", names.join(", ")),
                                ctx.module,
                                ctx.procedure,
                                Some(callee.span),
                            ));
                        }
                        Resolution::Inaccessible(indices) => {
                            let first = indices.first().copied().unwrap_or(0);
                            let detail = self.procedures.get(first).map_or_else(
                                || format!("sub or function '{name}' not defined"),
                                |proc| {
                                    format!(
                                        "sub '{}' in module '{}' is private",
                                        proc.name, proc.module
                                    )
                                },
                            );
                            diagnostics.push(SymbolDiagnostic::new(
                                "vba.semantic.inaccessible_procedure",
                                SymbolSeverity::Error,
                                detail,
                                ctx.module,
                                ctx.procedure,
                                Some(callee.span),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            ExprKind::Member { object, name, .. } => {
                if let ExprKind::Name {
                    name: object_name, ..
                } = &object.kind
                    && (object_name.eq_ignore_ascii_case("vba")
                        || object_name.eq_ignore_ascii_case("interaction")
                        || object_name.eq_ignore_ascii_case("excel")
                        || object_name.eq_ignore_ascii_case("application"))
                    && let Some((code, description)) = denied_builtin(&name.to_ascii_lowercase())
                {
                    diagnostics.push(SymbolDiagnostic::new(
                        code,
                        SymbolSeverity::Error,
                        format!(
                            "{description} ('{object_name}.{name}') is blocked by the VBA sandbox"
                        ),
                        ctx.module,
                        ctx.procedure,
                        Some(callee.span),
                    ));
                    return;
                }
                self.walk_expr(object, ctx, diagnostics, ExprRole::Value);
            }
            ExprKind::WithMember { .. } => {}
            _ => {
                let _ = call_span;
                self.walk_expr(callee, ctx, diagnostics, ExprRole::Value);
            }
        }
    }

    fn check_name(
        &self,
        name: &str,
        span: Span,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
        _role: ExprRole,
    ) {
        let lower = name.to_ascii_lowercase();
        if let Some((code, description)) = denied_builtin(&lower) {
            diagnostics.push(SymbolDiagnostic::new(
                code,
                SymbolSeverity::Error,
                format!("{description} ('{name}') is blocked by the VBA sandbox"),
                ctx.module,
                ctx.procedure,
                Some(span),
            ));
            return;
        }
        if !ctx.explicit {
            return;
        }
        if ctx.is_declared(name)
            || crate::stdlib::is_builtin_name(&lower)
            || is_host_placeholder(&lower)
            || is_intrinsic_name(&lower)
        {
            return;
        }
        // Type names (for `New`/TypeOf) and enum members.
        if ctx.local_udts.contains(&lower) {
            return;
        }
        if let Some((owner, visibility)) = ctx.all_types.get(&lower)
            && (owner.eq_ignore_ascii_case(ctx.module) || *visibility != Visibility::Private)
        {
            return;
        }
        if ctx.module_procs.contains(&lower) {
            return;
        }
        if self.resolve_global_procedure(ctx.module, &lower) != Resolution::NotFound
            && !matches!(
                self.resolve_global_procedure(ctx.module, &lower),
                Resolution::Inaccessible(_)
            )
        {
            return;
        }
        if ctx.explicit {
            diagnostics.push(SymbolDiagnostic::new(
                "vba.semantic.undeclared_identifier",
                SymbolSeverity::Error,
                format!("variable '{name}' is not declared (Option Explicit)"),
                ctx.module,
                ctx.procedure,
                Some(span),
            ));
        }
    }

    fn check_type_ref(
        &self,
        type_ref: &crate::ast::TypeRef,
        ctx: &BodyContext<'_>,
        diagnostics: &mut Vec<SymbolDiagnostic>,
    ) {
        let lower = type_ref.name.to_ascii_lowercase();
        if crate::stdlib::is_builtin_type(&lower) || ctx.local_udts.contains(&lower) {
            return;
        }
        if let Some((owner, visibility)) = ctx.all_types.get(&lower)
            && (owner.eq_ignore_ascii_case(ctx.module) || *visibility != Visibility::Private)
        {
            return;
        }
        diagnostics.push(SymbolDiagnostic::new(
            "vba.semantic.unknown_type",
            SymbolSeverity::Error,
            format!("type '{}' is not defined", type_ref.name),
            ctx.module,
            ctx.procedure,
            Some(type_ref.span),
        ));
    }

    /// Resolves an unqualified procedure name from a module.
    #[must_use]
    pub fn resolve_procedure(&self, from_module: &str, name: &str) -> Resolution {
        self.resolve_global_procedure(from_module, &name.to_ascii_lowercase())
    }

    fn resolve_global_procedure(&self, from_module: &str, lower_name: &str) -> Resolution {
        let mut same_module = Vec::new();
        let mut others_accessible = Vec::new();
        let mut others_private = Vec::new();
        for (index, proc) in self.procedures.iter().enumerate() {
            if proc.name.to_ascii_lowercase() != lower_name {
                continue;
            }
            if proc.module.eq_ignore_ascii_case(from_module) {
                same_module.push(index);
            } else if proc.module_kind == ModuleKind::Class {
                // Class module members require an object qualifier; ignore
                // for unqualified lookup unless the caller is in that class.
                continue;
            } else if proc.visibility == Visibility::Private {
                others_private.push(index);
            } else {
                others_accessible.push(index);
            }
        }
        if !same_module.is_empty() {
            return Resolution::Unique(same_module[0]);
        }
        if others_accessible.len() == 1 {
            return Resolution::Unique(others_accessible[0]);
        }
        if others_accessible.len() > 1 {
            return Resolution::Ambiguous(others_accessible);
        }
        if !others_private.is_empty() {
            return Resolution::Inaccessible(others_private);
        }
        Resolution::NotFound
    }

    /// Returns procedure symbols matching a name (case-insensitive), optionally
    /// restricted to a module qualifier.
    #[must_use]
    pub fn procedures_named(&self, module: Option<&str>, name: &str) -> Vec<&ProcedureSymbol> {
        self.procedures
            .iter()
            .filter(|proc| {
                proc.name.eq_ignore_ascii_case(name)
                    && module.is_none_or(|module| proc.module.eq_ignore_ascii_case(module))
            })
            .collect()
    }

    /// Whether a procedure is accessible from `from_module` under VBA
    /// visibility rules (`Private` only within the same module; `Public` and
    /// `Friend` project-wide).
    #[must_use]
    pub fn is_accessible(symbol: &ProcedureSymbol, from_module: &str) -> bool {
        symbol.visibility != Visibility::Private || symbol.module.eq_ignore_ascii_case(from_module)
    }

    /// Returns diagnostics with error severity.
    pub fn errors(&self) -> impl Iterator<Item = &SymbolDiagnostic> {
        self.diagnostics
            .iter()
            .filter(|diag| diag.severity == SymbolSeverity::Error)
    }

    /// Returns whether any diagnostic has error severity.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.errors().next().is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExprRole {
    Value,
    AssignmentTarget,
    CallStatement,
}

#[derive(Default)]
struct LocalScope {
    names: BTreeSet<String>,
}

struct BodyContext<'a> {
    module: &'a str,
    #[expect(
        dead_code,
        reason = "retained for runtime metadata, diagnostics, or host compatibility"
    )]
    module_kind: ModuleKind,
    procedure: Option<&'a str>,
    explicit: bool,
    locals: &'a LocalScope,
    module_vars: &'a BTreeSet<String>,
    module_consts: &'a BTreeSet<String>,
    module_enum_members: &'a BTreeSet<String>,
    module_procs: &'a BTreeSet<String>,
    local_udts: &'a BTreeSet<String>,
    declares: &'a BTreeSet<String>,
    all_variables: &'a BTreeSet<String>,
    all_constants: &'a BTreeSet<String>,
    all_enum_members: &'a BTreeSet<String>,
    all_types: &'a BTreeMap<String, (String, Visibility)>,
    module_map: &'a BTreeMap<String, &'a ParsedModule>,
}

impl BodyContext<'_> {
    fn is_declared(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        self.locals.names.contains(&lower)
            || self.module_vars.contains(&lower)
            || self.module_consts.contains(&lower)
            || self.module_enum_members.contains(&lower)
            || self.all_variables.contains(&lower)
            || self.all_constants.contains(&lower)
            || self.all_enum_members.contains(&lower)
    }
}

fn collect_body_locals(body: &[Stmt], scope: &mut LocalScope) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Dim { decls, .. } => {
                for spec in decls {
                    scope.names.insert(spec.name.to_ascii_lowercase());
                }
            }
            StmtKind::Const(decl) => {
                for spec in &decl.decls {
                    scope.names.insert(spec.name.to_ascii_lowercase());
                }
            }
            StmtKind::If(if_stmt) => {
                collect_body_locals(&if_stmt.then_branch, scope);
                for branch in &if_stmt.else_ifs {
                    collect_body_locals(&branch.body, scope);
                }
                collect_body_locals(&if_stmt.else_branch, scope);
            }
            StmtKind::SelectCase(select) => {
                for clause in &select.cases {
                    collect_body_locals(&clause.body, scope);
                }
            }
            StmtKind::For(for_stmt) => collect_body_locals(&for_stmt.body, scope),
            StmtKind::ForEach(for_each) => collect_body_locals(&for_each.body, scope),
            StmtKind::DoLoop(loop_stmt) => collect_body_locals(&loop_stmt.body, scope),
            StmtKind::While(while_stmt) => collect_body_locals(&while_stmt.body, scope),
            StmtKind::With(with_stmt) => collect_body_locals(&with_stmt.body, scope),
            _ => {}
        }
    }
}

fn summarize_parameters(params: &[crate::ast::Parameter]) -> Vec<ParameterSymbol> {
    params
        .iter()
        .map(|param| ParameterSymbol {
            name: param.name.clone(),
            pass_mode: param.pass_mode,
            optional: param.optional,
            param_array: param.param_array,
            is_array: param.is_array,
            type_name: param.type_name.as_ref().map(|ty| ty.name.clone()),
        })
        .collect()
}

fn is_event_procedure_name(kind: ModuleKind, name: &str) -> bool {
    if !matches!(
        kind,
        ModuleKind::Document | ModuleKind::Form | ModuleKind::Class
    ) {
        return false;
    }
    let Some((prefix, suffix)) = name.split_once('_') else {
        return false;
    };
    !prefix.is_empty() && !suffix.is_empty() && !prefix.eq_ignore_ascii_case("Class")
}

fn split_event_name(name: &str) -> (String, String) {
    match name.split_once('_') {
        Some((object, event)) => (object.to_string(), event.to_string()),
        None => (String::new(), name.to_string()),
    }
}

/// Returns `(code, description)` for sandbox-blocked OS-specific builtins.
#[must_use]
pub fn denied_builtin(lower_name: &str) -> Option<(&'static str, &'static str)> {
    match lower_name {
        "shell" => Some(("vba.sandbox.shell_blocked", "process spawning via Shell")),
        "createobject" => Some((
            "vba.sandbox.createobject_blocked",
            "arbitrary COM object creation via CreateObject",
        )),
        "getobject" => Some((
            "vba.sandbox.getobject_blocked",
            "arbitrary COM object activation via GetObject",
        )),
        "savesetting" | "getsetting" | "deletesetting" | "getallsettings" => Some((
            "vba.sandbox.registry_blocked",
            "registry access via SaveSetting/GetSetting/DeleteSetting/GetAllSettings",
        )),
        "sendkeys" | "appactivate" => Some(("vba.sandbox.ui_automation_blocked", "UI automation")),
        "imestatus" | "macid" | "macscript" => Some((
            "vba.sandbox.os_platform_blocked",
            "OS/IME platform integration",
        )),
        _ => None,
    }
}

/// Returns whether a name is a placeholder for an out-of-slice host object.
#[must_use]
pub fn is_host_placeholder(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "application"
            | "activeworkbook"
            | "activesheet"
            | "activechart"
            | "activewindow"
            | "thisworkbook"
            | "workbooks"
            | "worksheets"
            | "sheets"
            | "range"
            | "cells"
            | "rows"
            | "columns"
            | "names"
            | "listobjects"
            | "userforms"
            | "selection"
            | "debug"
            | "screen"
            | "commandbars"
            | "excel"
            | "vba"
            | "interaction"
    )
}

fn is_intrinsic_name(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "err" | "me" | "nothing" | "empty" | "null" | "true" | "false" | "missing"
    )
}
