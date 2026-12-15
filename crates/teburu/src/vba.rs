//! Facade convenience wrappers for read-only VBA project inspection and
//! explicit macro invocation.
//!
//! `vbaProject.bin` bytes are parsed read-only and never modified. Macros are
//! never auto-run on import; callers explicitly invoke [`run_macro_in_project`]
//! or [`run_macro_bytes`]. The facade only composes `teburu-vba` APIs.

use teburu_vba::{ExecutionLimits, Interpreter, ParserLimits, Program, Value, VbaProject};

use crate::error::FacadeError;

/// Read-only summary of a parsed VBA project for diagnostics/CLI inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VbaProjectSummary {
    /// Project name from `PROJECT` metadata, if present.
    pub name: Option<String>,
    /// Whether the project is protected/locked.
    pub protected: bool,
    /// Whether [`VbaProject::ensure_executable`] succeeds without a password.
    pub executable: bool,
    /// Module names in `VBA/dir` order.
    pub modules: Vec<String>,
    /// Number of non-fatal parse warnings.
    pub warning_count: usize,
    /// Number of references recorded by the project.
    pub reference_count: usize,
}

/// Parses a `vbaProject.bin` payload read-only.
///
/// # Errors
///
/// Returns [`FacadeError::Vba`] when the CFB/MS-OVBA project is malformed or
/// exceeds default limits.
pub fn parse_project(bytes: &[u8]) -> Result<VbaProject, FacadeError> {
    Ok(VbaProject::parse(bytes)?)
}

/// Inspects a `vbaProject.bin` payload and returns a deterministic summary.
///
/// # Errors
///
/// Returns [`FacadeError::Vba`] for malformed projects.
pub fn inspect_project(bytes: &[u8]) -> Result<VbaProjectSummary, FacadeError> {
    let project = parse_project(bytes)?;
    Ok(summarize_project(&project))
}

/// Summarizes an already parsed VBA project.
#[must_use]
pub fn summarize_project(project: &VbaProject) -> VbaProjectSummary {
    VbaProjectSummary {
        name: project.metadata().name.clone(),
        protected: project.is_protected(),
        executable: project.ensure_executable().is_ok(),
        modules: project
            .modules()
            .iter()
            .map(|module| module.name.clone())
            .collect(),
        warning_count: project.warnings().len(),
        reference_count: project.metadata().references.len(),
    }
}

/// Compiles all modules of `project` into a deterministic [`Program`] with
/// default parser limits.
///
/// # Errors
///
/// Returns [`FacadeError::VbaParse`] when module source fails to parse.
pub fn compile_project(project: &VbaProject) -> Result<Program, FacadeError> {
    Ok(Program::from_project(project, &ParserLimits::default())?)
}

/// Returns callable procedure names discovered in `project` (requires parsing
/// module sources).
///
/// # Errors
///
/// Returns [`FacadeError::VbaParse`] when module source fails to parse.
pub fn project_procedures(project: &VbaProject) -> Result<Vec<String>, FacadeError> {
    Ok(compile_project(project)?.procedure_names())
}

/// Runs a macro procedure from an already parsed VBA project with explicit
/// execution limits.
///
/// Protected projects are rejected unless a host password verifier approved
/// execution through the lower-level API; callers must explicitly invoke a
/// procedure (never auto-run on import).
///
/// # Errors
///
/// Returns [`FacadeError::Vba`] for protected/unexecutable projects,
/// [`FacadeError::VbaParse`] for compilation errors, or
/// [`FacadeError::VbaRuntime`] for interpreter/runtime errors.
pub fn run_macro_in_project_with_limits(
    project: &VbaProject,
    procedure: &str,
    args: &[Value],
    limits: ExecutionLimits,
) -> Result<Value, FacadeError> {
    project.ensure_executable()?;
    let program = compile_project(project)?;
    let mut interpreter = Interpreter::with_limits(program, limits);
    Ok(interpreter.run(procedure, args)?)
}

/// Runs a macro procedure from an already parsed VBA project with default
/// execution limits.
///
/// # Errors
///
/// See [`run_macro_in_project_with_limits`].
pub fn run_macro_in_project(
    project: &VbaProject,
    procedure: &str,
    args: &[Value],
) -> Result<Value, FacadeError> {
    run_macro_in_project_with_limits(project, procedure, args, ExecutionLimits::default())
}

/// Parses `vbaProject.bin` bytes and runs one explicitly named procedure with
/// default execution limits.
///
/// # Errors
///
/// See [`run_macro_in_project_with_limits`] and [`parse_project`].
pub fn run_macro_bytes(
    project_bytes: &[u8],
    procedure: &str,
    args: &[Value],
) -> Result<Value, FacadeError> {
    let project = parse_project(project_bytes)?;
    run_macro_in_project(&project, procedure, args)
}

/// Compiles and runs a single VBA standard module source string with default
/// limits (convenience for tests/tools).
///
/// # Errors
///
/// Returns [`FacadeError::VbaParse`] for parse errors or
/// [`FacadeError::VbaRuntime`] for runtime errors.
pub fn run_vba_source(source: &str, procedure: &str, args: &[Value]) -> Result<Value, FacadeError> {
    let program = Program::from_source(source)?;
    let mut interpreter = Interpreter::new(program);
    Ok(interpreter.run(procedure, args)?)
}
