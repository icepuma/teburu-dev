//! Resumable-ready VBA interpreter core: program compiler, flat procedure IR,
//! expression/statement evaluator, scopes, classes, error handling, and limits.
//!
//! # Architecture
//!
//! - [`Program`] is immutable after compilation: parsed module ASTs, the
//!   [`crate::symbols::SymbolIndex`], module metadata, evaluated constants,
//!   UDT definitions, and compiled procedures.
//! - [`Interpreter`] is the single owner of all mutable execution state:
//!   module globals, `Static` locals, object heap (`Class` instances and
//!   `Collection` objects), the `Err` object state, deterministic RNG state,
//!   fuel/step counters, and the injected [`HostServices`].
//! - Each procedure body is compiled to a flat `Vec<Op>` with resolved label
//!   targets. Frames hold locals/parameter bindings, `With` and loop stacks,
//!   `GoSub` stack, error-handler state, and resume pc. All state is explicit
//!   data (no ambient globals); `PendingRequest`/`HostReply` define the
//!   suspension boundary for a future checkpoint/resume slice.
//!
//! # Documented limitations of this slice
//!
//! - The workbook object model requires an explicit host. Unsupported
//!   members and unrepresentable mutations return typed diagnostics.
//! - Module variables and class fields can receive custom events. Declared
//!   interfaces support TypeOf checks and prefixed method lookup.
//! - Native calls, shell execution and arbitrary COM activation are denied.
//!   CreateObject can use explicitly permitted sandbox factories.
//! - File statements/functions, `Environ` without a host map, `MsgBox`/
//!   `InputBox` without a host response return typed capability diagnostics;
//!   no ambient I/O, clock, RNG, or locale is read.
//! - Class `Class_Terminate` is invoked best-effort on explicit
//!   `Set x = Nothing`/reassignment when a scan of module/static/frame/object
//!   fields finds no remaining references (arrays/UDTs are not scanned).
//! - `ByRef` aliases direct variable/field cells for Variant/untyped
//!   parameters and uses copy-in/copy-out for typed scalar parameters and
//!   array elements/UDT fields.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use teburu_core::Limits;

use crate::ast::{
    ArrayBound, CasePattern, ConstSpec, Expr, ExprKind, JumpTarget, Literal, ModuleDecl,
    OnErrorAction, Procedure, ReDimDecl, ResumeKind, Stmt, StmtKind, TypeRef, UdtDecl,
    VariableSpec,
};
use crate::bridge::{DirIteration, InteractionState, OpenVbaFile};
use crate::datetime;
use crate::host::{DefaultHost, HostServices, PendingRequest, VbaRng};
use crate::lexer::{NumberBase, NumberLiteral, Span};
use crate::module::{
    ModuleKind, ModuleOptions, OptionCompare, PassMode, ProcedureKind, Visibility,
};
use crate::object_model::ObjectModelState;
use crate::parser::{ParseError, ParserLimits};
use crate::project::VbaProject;
use crate::symbols::{ParsedModule, SymbolDiagnostic, SymbolIndex, SymbolSeverity, denied_builtin};
use crate::value::{
    ArrayDim, Decimal, ObjectRef, UdtFieldValue, UdtValue, Value, ValueError, VbaArray, VbaType,
    error_number, vba_error_description,
};

/// Execution resource limits for one interpreter instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionLimits {
    /// Maximum fuel/step ticks per [`Interpreter::run`] invocation.
    pub max_steps: u64,
    /// Maximum nested procedure call depth.
    pub max_call_depth: usize,
    /// Maximum array cells per array allocation.
    pub max_array_cells: usize,
    /// Maximum byte length of a produced string.
    pub max_string_bytes: usize,
    /// Maximum entries in a `Collection`.
    pub max_collection_items: usize,
    /// Maximum heap objects (classes + collections) per interpreter instance.
    pub max_objects: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            max_steps: 10_000_000,
            max_call_depth: 256,
            max_array_cells: 1_000_000,
            max_string_bytes: 16 * 1024 * 1024,
            max_collection_items: 100_000,
            max_objects: 100_000,
        }
    }
}

impl From<&Limits> for ExecutionLimits {
    fn from(limits: &Limits) -> Self {
        let defaults = Self::default();
        Self {
            max_steps: limits.max_vba_steps,
            max_array_cells: usize::try_from(limits.max_array_cells).unwrap_or(usize::MAX),
            max_string_bytes: usize::try_from(limits.max_input_bytes).unwrap_or(usize::MAX),
            ..defaults
        }
    }
}

impl ExecutionLimits {
    /// Validates resource limits are non-zero.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::Unsupported`] with code
    /// `vba.runtime.invalid_limits` when a limit is zero.
    pub fn validate(&self) -> Result<(), RuntimeError> {
        for (field, value) in [
            ("max_steps", self.max_steps),
            ("max_call_depth", self.max_call_depth as u64),
            ("max_array_cells", self.max_array_cells as u64),
            ("max_string_bytes", self.max_string_bytes as u64),
            ("max_collection_items", self.max_collection_items as u64),
            ("max_objects", self.max_objects as u64),
        ] {
            if value == 0 {
                return Err(RuntimeError::Unsupported {
                    code: "vba.runtime.invalid_limits",
                    feature: field.to_string(),
                    detail: format!("execution limit '{field}' must be greater than zero"),
                });
            }
        }
        Ok(())
    }
}

/// Typed interpreter error/diagnostic.
#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeError {
    /// Catchable VBA runtime error (assignable to the `Err` object).
    Vba {
        /// VBA error number.
        number: i32,
        /// Description text.
        description: String,
        /// Optional `Err.Source` value.
        source: Option<String>,
    },
    /// OS/sandbox-denied construct (never catchable).
    Denied {
        /// Stable diagnostic code.
        code: &'static str,
        /// Blocked construct name.
        construct: String,
        /// Explanation.
        detail: String,
    },
    /// Unsupported or unavailable feature/capability (never catchable).
    Unsupported {
        /// Stable diagnostic code.
        code: &'static str,
        /// Feature/capability name.
        feature: String,
        /// Explanation.
        detail: String,
    },
    /// Undefined identifier under `Option Explicit` or unresolved lookup.
    UndefinedName {
        /// Identifier text.
        name: String,
    },
    /// Fuel/step limit exhausted.
    FuelExhausted {
        /// Configured step limit.
        limit: u64,
    },
    /// Procedure call depth limit exhausted.
    CallDepthExceeded {
        /// Configured depth limit.
        limit: usize,
    },
    /// Array allocation limit exceeded.
    ArrayLimitExceeded {
        /// Requested cells.
        cells: usize,
        /// Configured limit.
        limit: usize,
    },
    /// String size limit exceeded.
    StringLimitExceeded {
        /// Requested/observed byte length.
        bytes: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Object heap limit exceeded.
    ObjectLimitExceeded {
        /// Configured limit.
        limit: usize,
    },
    /// Execution suspended pending a host request (future resume bridge).
    Suspended(PendingRequest),
}

impl RuntimeError {
    /// Returns the stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Vba { .. } => "vba.runtime.vba_error",
            Self::Denied { code, .. } | Self::Unsupported { code, .. } => code,
            Self::UndefinedName { .. } => "vba.runtime.undefined_name",
            Self::FuelExhausted { .. } => "vba.runtime.fuel_exhausted",
            Self::CallDepthExceeded { .. } => "vba.runtime.call_depth_exceeded",
            Self::ArrayLimitExceeded { .. } => "vba.runtime.array_limit_exceeded",
            Self::StringLimitExceeded { .. } => "vba.runtime.string_limit_exceeded",
            Self::ObjectLimitExceeded { .. } => "vba.runtime.object_limit_exceeded",
            Self::Suspended(_) => "vba.runtime.suspended",
        }
    }

    /// Returns the VBA error number for catchable errors.
    #[must_use]
    pub const fn vba_number(&self) -> Option<i32> {
        match self {
            Self::Vba { number, .. } => Some(*number),
            _ => None,
        }
    }

    /// Constructs a catchable VBA error.
    #[must_use]
    pub fn vba(number: i32, description: impl Into<String>) -> Self {
        Self::Vba {
            number,
            description: description.into(),
            source: None,
        }
    }

    /// Constructs a catchable VBA error with explicit description.
    #[must_use]
    pub fn vba_error(number: i32) -> Self {
        Self::Vba {
            number,
            description: vba_error_description(number),
            source: None,
        }
    }

    /// Whether this error can be caught by `On Error`.
    #[must_use]
    pub const fn is_catchable(&self) -> bool {
        matches!(self, Self::Vba { .. })
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vba {
                number,
                description,
                source,
            } => {
                if let Some(source) = source {
                    write!(formatter, "error {number} ({source}): {description}")
                } else {
                    write!(formatter, "error {number}: {description}")
                }
            }
            Self::Denied {
                code,
                construct,
                detail,
            } => write!(formatter, "{code}: {construct}: {detail}"),
            Self::Unsupported {
                code,
                feature,
                detail,
            } => write!(formatter, "{code}: {feature}: {detail}"),
            Self::UndefinedName { name } => {
                write!(
                    formatter,
                    "vba.runtime.undefined_name: '{name}' is not defined"
                )
            }
            Self::FuelExhausted { limit } => {
                write!(formatter, "vba.runtime.fuel_exhausted: limit {limit}")
            }
            Self::CallDepthExceeded { limit } => {
                write!(formatter, "vba.runtime.call_depth_exceeded: limit {limit}")
            }
            Self::ArrayLimitExceeded { cells, limit } => {
                write!(
                    formatter,
                    "vba.runtime.array_limit_exceeded: {cells} > {limit}"
                )
            }
            Self::StringLimitExceeded { bytes, limit } => {
                write!(
                    formatter,
                    "vba.runtime.string_limit_exceeded: {bytes} > {limit}"
                )
            }
            Self::ObjectLimitExceeded { limit } => {
                write!(
                    formatter,
                    "vba.runtime.object_limit_exceeded: limit {limit}"
                )
            }
            Self::Suspended(request) => {
                write!(
                    formatter,
                    "vba.runtime.suspended: {} ({:?})",
                    request.prompt, request.kind
                )
            }
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<ValueError> for RuntimeError {
    fn from(error: ValueError) -> Self {
        Self::Vba {
            number: error.number,
            description: error.message,
            source: None,
        }
    }
}

impl From<std::cell::BorrowMutError> for RuntimeError {
    fn from(_: std::cell::BorrowMutError) -> Self {
        Self::Vba {
            number: error_number::INVALID_CALL,
            description: "recursive array/object mutation".to_string(),
            source: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Compiled program and IR
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct CompiledModule {
    pub name: String,
    pub name_lower: String,
    pub kind: ModuleKind,
    pub options: ModuleOptions,
    default_types: BTreeMap<char, VbaType>,
    pub globals: Vec<GlobalDef>,
    pub constants: BTreeMap<String, (Value, Visibility)>,
    pub enum_members: BTreeMap<String, i64>,
    pub udts: BTreeMap<String, Rc<UdtDef>>,
    pub methods: BTreeMap<String, MethodGroup>,
    interfaces: Vec<String>,
}

impl CompiledModule {
    fn new(parsed: &ParsedModule) -> Self {
        Self {
            name: parsed.name.clone(),
            name_lower: parsed.name.to_ascii_lowercase(),
            kind: parsed.kind,
            options: parsed.module.options,
            default_types: parsed
                .module
                .default_types
                .iter()
                .filter_map(|(&letter, ty)| Some((letter, VbaType::from_name(ty, None)?)))
                .collect(),
            interfaces: parsed
                .module
                .declarations
                .iter()
                .filter_map(|decl| match decl {
                    ModuleDecl::Implements { name, .. } => Some(name.to_ascii_lowercase()),
                    _ => None,
                })
                .collect(),
            globals: Vec::new(),
            constants: BTreeMap::new(),
            enum_members: BTreeMap::new(),
            udts: BTreeMap::new(),
            methods: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MethodGroup {
    pub sub_indices: Vec<usize>,
    pub function_indices: Vec<usize>,
    pub property_get_indices: Vec<usize>,
    pub property_let_indices: Vec<usize>,
    pub property_set_indices: Vec<usize>,
}

impl MethodGroup {
    fn new() -> Self {
        Self {
            sub_indices: Vec::new(),
            function_indices: Vec::new(),
            property_get_indices: Vec::new(),
            property_let_indices: Vec::new(),
            property_set_indices: Vec::new(),
        }
    }

    fn any(&self) -> Option<usize> {
        self.function_indices
            .first()
            .or_else(|| self.sub_indices.first())
            .or_else(|| self.property_get_indices.first())
            .or_else(|| self.property_let_indices.first())
            .or_else(|| self.property_set_indices.first())
            .copied()
    }

    fn getter(&self) -> Option<usize> {
        self.property_get_indices.first().copied()
    }

    fn letter(&self) -> Option<usize> {
        self.property_let_indices.first().copied()
    }

    fn setter(&self) -> Option<usize> {
        self.property_set_indices.first().copied()
    }

    fn function(&self) -> Option<usize> {
        self.function_indices.first().copied()
    }

    fn sub(&self) -> Option<usize> {
        self.sub_indices.first().copied()
    }
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
#[derive(Debug, Clone)]
pub(crate) struct GlobalDef {
    auto_new: Option<String>,
    pub name: String,
    pub name_lower: String,
    pub ty: VbaType,
    pub is_array: bool,
    pub fixed_bounds: Option<Vec<ArrayDim>>,
    pub visibility: Visibility,
    pub is_with_events: bool,
    pub span: Span,
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
#[derive(Debug, Clone)]
pub(crate) struct UdtDef {
    pub name: String,
    pub fields: Vec<UdtFieldDef>,
    pub visibility: Visibility,
}

#[derive(Debug, Clone)]
pub(crate) struct UdtFieldDef {
    pub name: String,
    pub name_lower: String,
    pub ty: VbaType,
    pub is_array: bool,
    pub fixed_bounds: Option<Vec<ArrayDim>>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParamDef {
    pub name: String,
    pub name_lower: String,
    pub ty: VbaType,
    pub is_array: bool,
    pub pass_mode: PassMode,
    pub optional: bool,
    pub param_array: bool,
    pub default: Option<Value>,
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
#[derive(Debug, Clone)]
pub(crate) struct LocalDef {
    auto_new: Option<String>,
    pub name: String,
    pub name_lower: String,
    pub ty: VbaType,
    pub is_array: bool,
    pub fixed_bounds: Option<Vec<ArrayDim>>,
    pub is_static: bool,
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
#[derive(Debug, Clone)]
pub(crate) struct CompiledProcedure {
    pub module_idx: usize,
    pub name: String,
    pub name_lower: String,
    pub kind: ProcedureKind,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_default: bool,
    pub params: Vec<ParamDef>,
    pub locals: Vec<LocalDef>,
    pub constants: Vec<(String, Value)>,
    pub return_type: VbaType,
    pub ops: Vec<Op>,
    pub op_lines: Vec<i64>,
    pub labels: BTreeMap<String, usize>,
    pub with_depths: Vec<u16>,
    pub for_depths: Vec<u16>,
    pub temp_count: usize,
    pub span: Span,
    pub source_module_name: String,
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
#[derive(Debug, Clone)]
pub(crate) enum Op {
    Assign {
        target: Expr,
        value: Expr,
        set: bool,
        span: Span,
    },
    CallStmt {
        expr: Expr,
        span: Span,
    },
    Jump {
        target: usize,
    },
    JumpIfFalse {
        cond: Expr,
        target: usize,
        span: Span,
    },
    JumpIfTrue {
        cond: Expr,
        target: usize,
        span: Span,
    },
    SetTemp {
        slot: usize,
        value: Expr,
    },
    ForInit {
        variable: String,
        start: Expr,
        end: Expr,
        step: Option<Expr>,
        span: Span,
    },
    ForTest {
        exit_target: usize,
        span: Span,
    },
    ForNext {
        test_target: usize,
        span: Span,
    },
    ForEachInit {
        variable: String,
        collection: Expr,
        span: Span,
    },
    ForEachTest {
        exit_target: usize,
        span: Span,
    },
    ForEachNext {
        test_target: usize,
        span: Span,
    },
    WithPush {
        expr: Expr,
        span: Span,
    },
    WithPop,
    GoSub {
        target: usize,
    },
    ReturnFromGoSub {
        span: Span,
    },
    ReDim {
        preserve: bool,
        decls: Vec<ReDimDecl>,
        base: u8,
        span: Span,
    },
    Erase {
        targets: Vec<Expr>,
        span: Span,
    },
    OnError {
        action: OnErrorAction,
        span: Span,
    },
    Resume {
        kind: ResumeKind,
        span: Span,
    },
    RaiseError {
        number: Expr,
        span: Span,
    },
    File {
        statement: crate::ast::FileStmt,
        span: Span,
    },
    RaiseEvent {
        name: String,
        args: Vec<crate::ast::Arg>,
        span: Span,
    },
    Unsupported {
        operation: String,
        detail: String,
        span: Span,
    },
    InvalidLabel {
        target: String,
        span: Span,
    },
    EndProgram,
    Nop,
}

enum FixupKind {
    Jump,
    GoSub,
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
struct Fixup {
    op_index: usize,
    kind: FixupKind,
    target: JumpTarget,
    span: Span,
    module: String,
    procedure: String,
}

enum ExitScope {
    For(Vec<usize>),
    Do(Vec<usize>),
}

struct CompileCtx<'a> {
    module: &'a CompiledModule,
    procedure: &'a str,
    ops: Vec<Op>,
    op_lines: Vec<i64>,
    line_numbers: BTreeMap<u32, i64>,
    current_line: i64,
    with_depth: u16,
    for_depth: u16,
    with_depths: Vec<u16>,
    for_depths: Vec<u16>,
    labels: BTreeMap<String, usize>,
    fixups: Vec<Fixup>,
    temp_count: usize,
    exit_scopes: Vec<ExitScope>,
    diagnostics: Vec<SymbolDiagnostic>,
}

impl CompileCtx<'_> {
    fn emit(&mut self, op: Op) {
        self.ops.push(op);
        self.op_lines.push(self.current_line);
        self.with_depths.push(self.with_depth);
        self.for_depths.push(self.for_depth);
    }

    fn patch_target(&mut self, op_index: usize) {
        let target = self.ops.len();
        if let Some(op) = self.ops.get_mut(op_index)
            && let Op::Jump { target: slot }
            | Op::JumpIfFalse { target: slot, .. }
            | Op::JumpIfTrue { target: slot, .. }
            | Op::GoSub { target: slot }
            | Op::ForTest {
                exit_target: slot, ..
            }
            | Op::ForEachTest {
                exit_target: slot, ..
            } = op
        {
            *slot = target;
        }
    }
}

/// Immutable compiled VBA program.
#[derive(Debug, Clone)]
pub struct Program {
    parsed: Vec<ParsedModule>,
    index: SymbolIndex,
    pub(crate) modules: Vec<CompiledModule>,
    procedures: Vec<Rc<CompiledProcedure>>,
    udt_defs: BTreeMap<String, Rc<UdtDef>>,
    diagnostics: Vec<SymbolDiagnostic>,
}

impl Program {
    /// Parses and compiles a single standard module named `Module1`.
    ///
    /// # Errors
    ///
    /// Returns the first [`ParseError`] in `source`.
    pub fn from_source(source: &str) -> Result<Self, ParseError> {
        let module = crate::parser::parse_module_named_structured(
            source,
            Some("Module1"),
            &ParserLimits::default(),
        )?;
        Ok(Self::from_parsed(vec![ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module,
        }]))
    }

    /// Parses and compiles all modules in a [`VbaProject`].
    ///
    /// # Errors
    ///
    /// Returns the first [`ParseError`] encountered across modules.
    pub fn from_project(project: &VbaProject, limits: &ParserLimits) -> Result<Self, ParseError> {
        let parsed = crate::symbols::project_module_results(project, limits, true)
            .map(|(_, result)| result)
            .collect::<Result<_, _>>()?;
        Ok(Self::from_parsed(parsed))
    }

    /// Compiles parsed modules into an immutable program.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    pub fn from_parsed(parsed: Vec<ParsedModule>) -> Self {
        let index = SymbolIndex::from_parsed(&parsed);
        let mut diagnostics: Vec<SymbolDiagnostic> = index
            .diagnostics
            .iter()
            .filter(|diag| diag.severity == SymbolSeverity::Error)
            .cloned()
            .collect();
        let mut modules: Vec<CompiledModule> = parsed.iter().map(CompiledModule::new).collect();
        let mut udt_defs: BTreeMap<String, Rc<UdtDef>> = BTreeMap::new();
        let mut env: BTreeMap<String, Value> = BTreeMap::new();

        // 1. Evaluate enum members (implicit incrementing values).
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Enum(enum_decl) = decl {
                    let mut next_value: i64 = 0;
                    for member in &enum_decl.members {
                        let value = match &member.value {
                            Some(expr) => match const_eval_expr(expr, &env) {
                                Ok(value) => {
                                    if let Ok(number) = value
                                        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                                    {
                                        number
                                    } else {
                                        diagnostics.push(compile_diag(
                                            "vba.compile.non_constant_expression",
                                            format!(
                                                "enum member '{}' value is not an integer",
                                                member.name
                                            ),
                                            &parsed_module.name,
                                            None,
                                            Some(member.span),
                                        ));
                                        next_value
                                    }
                                }
                                Err(detail) => {
                                    diagnostics.push(compile_diag(
                                        "vba.compile.non_constant_expression",
                                        format!("enum member '{}': {detail}", member.name),
                                        &parsed_module.name,
                                        None,
                                        Some(member.span),
                                    ));
                                    next_value
                                }
                            },
                            None => next_value,
                        };
                        next_value = value.saturating_add(1);
                        modules[module_idx]
                            .enum_members
                            .insert(member.name.to_ascii_lowercase(), value);
                        env.insert(member.name.to_ascii_lowercase(), Value::Long(value as i32));
                    }
                }
            }
        }

        // 2. Collect module-level constant specs and evaluate iteratively.
        let mut pending_consts: Vec<(usize, ConstSpec, Visibility)> = Vec::new();
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Const(const_decl) = decl {
                    let visibility = const_decl.visibility.unwrap_or(Visibility::Private);
                    for spec in &const_decl.decls {
                        pending_consts.push((module_idx, spec.clone(), visibility));
                    }
                }
            }
        }
        let mut progress = true;
        while progress {
            progress = false;
            let mut still_pending = Vec::new();
            for (module_idx, spec, visibility) in pending_consts {
                match const_eval_expr(&spec.value, &env) {
                    Ok(value) => {
                        let ty = resolve_const_type(&spec, &modules[module_idx]);
                        let value = match ty {
                            Some(ty) => match value.coerce_to(&ty) {
                                Ok(value) => value,
                                Err(error) => {
                                    diagnostics.push(compile_diag(
                                        "vba.compile.constant_conversion",
                                        format!("constant '{}': {error}", spec.name),
                                        &modules[module_idx].name,
                                        None,
                                        Some(spec.span),
                                    ));
                                    ty.default_value()
                                }
                            },
                            None => value,
                        };
                        let lower = spec.name.to_ascii_lowercase();
                        modules[module_idx]
                            .constants
                            .insert(lower.clone(), (value.clone(), visibility));
                        env.insert(lower, value);
                        progress = true;
                    }
                    Err(_) => still_pending.push((module_idx, spec, visibility)),
                }
            }
            pending_consts = still_pending;
        }
        for (module_idx, spec, _) in pending_consts {
            diagnostics.push(compile_diag(
                "vba.compile.non_constant_expression",
                format!("constant '{}' is not a constant expression", spec.name),
                &modules[module_idx].name,
                None,
                Some(spec.span),
            ));
            let lower = spec.name.to_ascii_lowercase();
            modules[module_idx]
                .constants
                .insert(lower.clone(), (Value::Empty, Visibility::Private));
            env.insert(lower, Value::Empty);
        }

        // 3. Build UDT definitions.
        let mut raw_udts: Vec<(usize, &UdtDecl)> = Vec::new();
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Type(udt) = decl {
                    raw_udts.push((module_idx, udt));
                }
            }
        }
        for (module_idx, udt) in &raw_udts {
            let fields: Vec<UdtFieldDef> = udt
                .fields
                .iter()
                .map(|field| {
                    let ty = resolve_type_from_parts(
                        field.type_name.as_ref(),
                        field.suffix,
                        &field.name,
                        &udt.name,
                        &parsed[*module_idx].name,
                        &modules[*module_idx],
                        &udt_defs,
                    )
                    .unwrap_or(VbaType::Variant);
                    let fixed_bounds = if field.is_array {
                        match &field.bounds {
                            Some(bounds) if !bounds.is_empty() => {
                                match eval_bounds_const(
                                    bounds,
                                    modules[*module_idx].options.base,
                                    &env,
                                ) {
                                    Ok(parsed_bounds) => Some(parsed_bounds),
                                    Err(detail) => {
                                        diagnostics.push(compile_diag(
                                            "vba.compile.constant_required",
                                            format!(
                                                "array field '{}.{}': {detail}",
                                                udt.name, field.name
                                            ),
                                            &modules[*module_idx].name,
                                            None,
                                            Some(field.span),
                                        ));
                                        None
                                    }
                                }
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    UdtFieldDef {
                        name: field.name.clone(),
                        name_lower: field.name.to_ascii_lowercase(),
                        ty,
                        is_array: field.is_array,
                        fixed_bounds,
                    }
                })
                .collect();
            let visibility = udt.visibility.unwrap_or(Visibility::Private);
            let total_cells: usize = fields
                .iter()
                .filter_map(|field| field.fixed_bounds.as_ref())
                .map(|bounds| fixed_bounds_cells(bounds))
                .fold(0usize, usize::saturating_add);
            let fields = if total_cells > COMPILE_MAX_ARRAY_CELLS {
                diagnostics.push(compile_diag(
                    "vba.compile.array_too_large",
                    format!(
                        "UDT '{}' fixed-array fields exceed compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}",
                        udt.name
                    ),
                    &modules[*module_idx].name,
                    None,
                    Some(udt.span),
                ));
                fields
                    .into_iter()
                    .map(|mut field| {
                        field.fixed_bounds = None;
                        field
                    })
                    .collect()
            } else {
                fields
            };
            let def = Rc::new(UdtDef {
                name: udt.name.clone(),
                fields,
                visibility,
            });
            let lower = udt.name.to_ascii_lowercase();
            udt_defs.insert(lower.clone(), Rc::clone(&def));
            modules[*module_idx].udts.insert(lower, def);
        }

        // 4. Build module-level variable definitions.
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            let mut globals = Vec::new();
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Variable(var) = decl {
                    let visibility = var.visibility.unwrap_or(Visibility::Private);
                    for spec in &var.decls {
                        let mut ty = resolve_variable_type(
                            spec,
                            &parsed_module.name,
                            &modules[module_idx],
                            &udt_defs,
                        );
                        if var.is_with_events {
                            ty = VbaType::Object;
                        }
                        let fixed_bounds = if spec.is_array {
                            match &spec.bounds {
                                Some(bounds) if !bounds.is_empty() => {
                                    match eval_bounds_const(
                                        bounds,
                                        modules[module_idx].options.base,
                                        &env,
                                    ) {
                                        Ok(bounds) => Some(bounds),
                                        Err(detail) => {
                                            diagnostics.push(compile_diag(
                                                "vba.compile.constant_required",
                                                format!("array '{}': {detail}", spec.name),
                                                &modules[module_idx].name,
                                                None,
                                                Some(spec.span),
                                            ));
                                            None
                                        }
                                    }
                                }
                                _ => None,
                            }
                        } else {
                            None
                        };
                        globals.push(GlobalDef {
                            auto_new: auto_new_class(spec),
                            name: spec.name.clone(),
                            name_lower: spec.name.to_ascii_lowercase(),
                            ty,
                            is_array: spec.is_array,
                            fixed_bounds,
                            visibility,
                            is_with_events: var.is_with_events,
                            span: spec.span,
                        });
                    }
                }
            }
            let total_global_cells: usize = globals
                .iter()
                .filter_map(|global| global.fixed_bounds.as_ref())
                .map(|bounds| fixed_bounds_cells(bounds))
                .fold(0usize, usize::saturating_add);
            let mut globals = if total_global_cells > COMPILE_MAX_ARRAY_CELLS {
                diagnostics.push(compile_diag(
                    "vba.compile.array_too_large",
                    format!(
                        "module '{}' fixed arrays exceed compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}",
                        parsed_module.name
                    ),
                    &parsed_module.name,
                    None,
                    None,
                ));
                for global in &mut globals {
                    global.fixed_bounds = None;
                }
                globals
            } else {
                globals
            };
            modules[module_idx].globals = std::mem::take(&mut globals);
        }

        // 5. Compile procedures.
        let mut procedures: Vec<Rc<CompiledProcedure>> = Vec::new();
        for (module_idx, parsed_module) in parsed.iter().enumerate() {
            for decl in &parsed_module.module.declarations {
                if let ModuleDecl::Procedure(proc) = decl {
                    let (compiled, compile_diags) = compile_procedure(
                        module_idx,
                        parsed_module,
                        proc,
                        &modules[module_idx],
                        &udt_defs,
                        &env,
                    );
                    diagnostics.extend(compile_diags);
                    let index = procedures.len();
                    procedures.push(Rc::new(compiled));
                    let group = modules[module_idx]
                        .methods
                        .entry(proc.name.to_ascii_lowercase())
                        .or_insert_with(MethodGroup::new);
                    match proc.kind {
                        ProcedureKind::Sub | ProcedureKind::Event => {
                            group.sub_indices.push(index);
                        }
                        ProcedureKind::Function => group.function_indices.push(index),
                        ProcedureKind::PropertyGet => group.property_get_indices.push(index),
                        ProcedureKind::PropertyLet => group.property_let_indices.push(index),
                        ProcedureKind::PropertySet => group.property_set_indices.push(index),
                    }
                }
            }
        }

        Self {
            parsed,
            index,
            modules,
            procedures,
            udt_defs,
            diagnostics,
        }
    }

    /// Returns the module/procedure/event symbol index.
    #[must_use]
    pub const fn index(&self) -> &SymbolIndex {
        &self.index
    }

    /// Returns all semantic, sandbox, and compile diagnostics.
    #[must_use]
    pub fn diagnostics(&self) -> &[SymbolDiagnostic] {
        &self.diagnostics
    }

    /// Returns parsed module ASTs in program order.
    #[must_use]
    pub fn parsed_modules(&self) -> &[ParsedModule] {
        &self.parsed
    }

    /// Lists callable procedure names as `Module.Procedure` strings.
    #[must_use]
    pub fn procedure_names(&self) -> Vec<String> {
        self.procedures
            .iter()
            .map(|proc| format!("{}.{}", proc.source_module_name, proc.name))
            .collect()
    }

    fn module_index(&self, name: &str) -> Option<usize> {
        self.modules
            .iter()
            .position(|module| module.name_lower == name.to_ascii_lowercase())
    }

    fn find_run_procedure(
        &self,
        module_qualifier: Option<&str>,
        name: &str,
    ) -> Result<usize, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if let Some(qualifier) = module_qualifier {
            let Some(module_idx) = self.module_index(qualifier) else {
                return Err(RuntimeError::vba_error(
                    error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                ));
            };
            let group = self.modules[module_idx].methods.get(&lower);
            let Some(group) = group else {
                return Err(RuntimeError::vba_error(
                    error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                ));
            };
            return pick_procedure(group, &self.procedures)
                .ok_or_else(|| RuntimeError::vba_error(error_number::SUB_OR_FUNCTION_NOT_DEFINED));
        }
        let mut same_module_matches = Vec::new();
        let mut other_matches = Vec::new();
        for (module_idx, module) in self.modules.iter().enumerate() {
            if let Some(group) = module.methods.get(&lower) {
                let Some(index) = pick_procedure(group, &self.procedures) else {
                    continue;
                };
                if module_idx == 0 {
                    same_module_matches.push(index);
                } else if self.procedures[index].visibility != Visibility::Private
                    && module.kind != ModuleKind::Class
                {
                    other_matches.push(index);
                } else if module.kind != ModuleKind::Class
                    && self.procedures[index].visibility == Visibility::Private
                {
                    // private procedures in other modules are not host-callable
                }
            }
        }
        if same_module_matches.len() == 1 && other_matches.is_empty() {
            return Ok(same_module_matches[0]);
        }
        if !same_module_matches.is_empty() && other_matches.is_empty() {
            return Ok(same_module_matches[0]);
        }
        if same_module_matches.is_empty() && other_matches.len() == 1 {
            return Ok(other_matches[0]);
        }
        if same_module_matches.is_empty() && other_matches.len() > 1 {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("procedure '{name}' is ambiguous across modules"),
            ));
        }
        if same_module_matches.is_empty() && other_matches.is_empty() {
            // Try any accessible standard/document/form procedure including module 0.
            let mut all = Vec::new();
            for module in &self.modules {
                if module.kind == ModuleKind::Class {
                    continue;
                }
                if let Some(group) = module.methods.get(&lower)
                    && let Some(index) = pick_procedure(group, &self.procedures)
                    && self.procedures[index].visibility != Visibility::Private
                {
                    all.push(index);
                }
            }
            if all.len() == 1 {
                return Ok(all[0]);
            }
            if all.len() > 1 {
                return Err(RuntimeError::vba(
                    error_number::INVALID_CALL,
                    format!("procedure '{name}' is ambiguous across modules"),
                ));
            }
        }
        if same_module_matches.is_empty() && other_matches.is_empty() {
            // Single private module-0 procedure is still callable by host.
            if let Some(group) = self.modules.first().and_then(|m| m.methods.get(&lower))
                && let Some(index) = pick_procedure(group, &self.procedures)
            {
                return Ok(index);
            }
        }
        Err(RuntimeError::vba_error(
            error_number::SUB_OR_FUNCTION_NOT_DEFINED,
        ))
    }
}

fn pick_procedure(group: &MethodGroup, procedures: &[Rc<CompiledProcedure>]) -> Option<usize> {
    if let Some(index) = group.function().or_else(|| group.sub()) {
        return Some(index);
    }
    if let Some(index) = group.getter() {
        return Some(index);
    }
    group
        .property_let_indices
        .first()
        .or_else(|| group.property_set_indices.first())
        .copied()
        .filter(|index| procedures.get(*index).is_some())
}

fn compile_diag(
    code: &str,
    message: impl Into<String>,
    module: &str,
    procedure: Option<&str>,
    span: Option<Span>,
) -> SymbolDiagnostic {
    SymbolDiagnostic {
        code: code.to_string(),
        severity: SymbolSeverity::Error,
        message: message.into(),
        module: module.to_string(),
        procedure: procedure.map(str::to_string),
        span,
    }
}

fn resolve_const_type(spec: &ConstSpec, _module: &CompiledModule) -> Option<VbaType> {
    if let Some(type_ref) = &spec.type_name {
        return Some(resolve_type_ref_simple(type_ref));
    }
    spec.suffix.and_then(VbaType::from_suffix)
}

fn resolve_type_ref_simple(type_ref: &TypeRef) -> VbaType {
    if let Some(suffix) = type_ref.suffix
        && let Some(ty) = VbaType::from_suffix(suffix)
    {
        return ty;
    }
    VbaType::from_name(&type_ref.name, None).unwrap_or(VbaType::Variant)
}

fn auto_new_class(spec: &VariableSpec) -> Option<String> {
    spec.type_name
        .as_ref()
        .filter(|ty| ty.is_new)
        .map(|ty| ty.name.clone())
}

fn resolve_variable_type(
    spec: &VariableSpec,
    module_name: &str,
    module: &CompiledModule,
    udt_defs: &BTreeMap<String, Rc<UdtDef>>,
) -> VbaType {
    resolve_type_from_parts(
        spec.type_name.as_ref(),
        spec.suffix,
        &spec.name,
        module_name,
        module_name,
        module,
        udt_defs,
    )
    .unwrap_or(VbaType::Variant)
}

fn resolve_type_from_parts(
    type_ref: Option<&TypeRef>,
    suffix: Option<char>,
    _field_name: &str,
    udt_name: &str,
    module_name: &str,
    module: &CompiledModule,
    udt_defs: &BTreeMap<String, Rc<UdtDef>>,
) -> Option<VbaType> {
    if let Some(type_ref) = type_ref {
        if let Some(suffix) = type_ref.suffix
            && let Some(ty) = VbaType::from_suffix(suffix)
        {
            return Some(ty);
        }
        let lower = type_ref.name.to_ascii_lowercase();
        if lower != udt_name.to_ascii_lowercase()
            && let Some(ty) = VbaType::from_name(&type_ref.name, None)
        {
            match ty {
                VbaType::UserDefined(name) => {
                    let lower = name.to_ascii_lowercase();
                    if module.udts.contains_key(&lower) || udt_defs.contains_key(&lower) {
                        return Some(VbaType::UserDefined(name));
                    }
                    let _ = module_name;
                    return Some(VbaType::Object);
                }
                other => return Some(other),
            }
        }
    }
    if let Some(suffix) = suffix {
        return VbaType::from_suffix(suffix);
    }
    Some(VbaType::Variant)
}

const COMPILE_MAX_ARRAY_CELLS: usize = 1_000_000;

fn fixed_bounds_cells(bounds: &[ArrayDim]) -> usize {
    let mut total = 1usize;
    for dim in bounds {
        if dim.upper < dim.lower {
            return 0;
        }
        total = total.saturating_mul(dim.len());
    }
    total
}

fn eval_bounds_const(
    bounds: &[ArrayBound],
    base: u8,
    env: &BTreeMap<String, Value>,
) -> Result<Vec<ArrayDim>, String> {
    let mut dims = Vec::with_capacity(bounds.len());
    for bound in bounds {
        let lower = match &bound.lower {
            Some(expr) => const_eval_i32(expr, env)?,
            None => i32::from(base),
        };
        let upper = const_eval_i32(&bound.upper, env)?;
        dims.push(ArrayDim { lower, upper });
    }
    let cells = fixed_bounds_cells(&dims);
    if cells > COMPILE_MAX_ARRAY_CELLS {
        return Err(format!(
            "fixed array exceeds compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}"
        ));
    }
    Ok(dims)
}

fn const_eval_i32(expr: &Expr, env: &BTreeMap<String, Value>) -> Result<i32, String> {
    let value = const_eval_expr(expr, env)?;
    let number = value
        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
        .map_err(|error| error.message)?;
    Ok(number as i32)
}

fn const_eval_expr(expr: &Expr, env: &BTreeMap<String, Value>) -> Result<Value, String> {
    match &expr.kind {
        ExprKind::Literal(literal) => match literal {
            Literal::Number(number) => {
                number_literal_to_value(number).map_err(|error| error.message)
            }
            Literal::String(text) => Ok(Value::String(text.clone())),
            Literal::DateLiteral(text) => datetime::parse_date_text(text)
                .map(Value::Date)
                .ok_or_else(|| format!("invalid date literal '#{text}#'")),
            Literal::Bool(value) => Ok(Value::Bool(*value)),
            Literal::Empty => Ok(Value::Empty),
            Literal::Null => Ok(Value::Null),
            Literal::Nothing => Ok(Value::Object(None)),
        },
        ExprKind::Name { name, .. } => {
            let lower = name.to_ascii_lowercase();
            if let Some(value) = env.get(&lower) {
                return Ok(value.clone());
            }
            if let Some(value) = crate::stdlib::intrinsic_constant(&lower) {
                return Ok(value);
            }
            Err(format!("name '{name}' is not a constant"))
        }
        ExprKind::Paren(inner) => const_eval_expr(inner, env),
        ExprKind::Unary { op, operand } => {
            let value = const_eval_expr(operand, env)?;
            value.unary(*op).map_err(|error| error.message)
        }
        ExprKind::Binary { op, left, right } => {
            let left = const_eval_expr(left, env)?;
            let right = const_eval_expr(right, env)?;
            left.binary(op, &right, OptionCompare::Binary)
                .map_err(|error| error.message)
        }
        _ => Err("expression is not supported in a constant context".to_string()),
    }
}

/// Converts a lexer numeric literal into a typed [`Value`].
pub(crate) fn number_literal_to_value(number: &NumberLiteral) -> Result<Value, ValueError> {
    let suffix = number.suffix;
    let raw = number.raw.as_str();
    if matches!(number.base, NumberBase::Hex | NumberBase::Octal) {
        let body_start = if raw.len() >= 2 && raw.starts_with('&') {
            2
        } else {
            raw.len()
        };
        let body_end = if suffix.is_some() && raw.len() > body_start {
            raw.len() - 1
        } else {
            raw.len()
        };
        let digits = raw.get(body_start..body_end).unwrap_or("");
        let radix = if matches!(number.base, NumberBase::Octal) {
            8
        } else {
            16
        };
        let unsigned = match u64::from_str_radix(digits, radix) {
            Ok(value) => value,
            Err(_) => match number.value {
                Some(value) => value as u64,
                None => {
                    return Err(ValueError::new(
                        error_number::INVALID_CALL,
                        "invalid numeric literal",
                    ));
                }
            },
        };
        return match suffix {
            Some('%') => Ok(Value::Integer(unsigned as u16 as i16)),
            Some('&') => {
                if unsigned <= u32::MAX as u64 {
                    Ok(Value::Long(unsigned as u32 as i32))
                } else {
                    Ok(Value::LongLong(unsigned as i64))
                }
            }
            Some('!') => Ok(Value::Single(unsigned as f32)),
            Some('#') => Ok(Value::Double(unsigned as f64)),
            Some('@') => Ok(Value::Decimal(Decimal::new(i128::from(unsigned), 0))),
            _ => {
                if unsigned <= 0xFFFF {
                    Ok(Value::Integer(unsigned as u16 as i16))
                } else if unsigned <= u32::MAX as u64 {
                    Ok(Value::Long(unsigned as u32 as i32))
                } else {
                    Ok(Value::LongLong(unsigned as i64))
                }
            }
        };
    }
    let numeric_text = if suffix.is_some() && raw.len() > 1 {
        &raw[..raw.len() - 1]
    } else {
        raw
    };
    let is_float = number.is_float
        || numeric_text.contains('.')
        || numeric_text.contains('e')
        || numeric_text.contains('E');
    if let Some(suffix) = suffix {
        let parsed = number
            .value
            .or_else(|| numeric_text.parse::<f64>().ok().filter(|v| v.is_finite()))
            .ok_or_else(|| ValueError::overflow("numeric literal overflow"))?;
        let value = Value::Double(parsed);
        return match suffix {
            '%' => value.coerce_to(&VbaType::Integer),
            '&' => value.coerce_to(&VbaType::Long),
            '!' => Ok(Value::Single(parsed as f32)),
            '#' => Ok(Value::Double(parsed)),
            '@' => value.coerce_to(&VbaType::Currency),
            _ => Ok(value),
        };
    }
    if !is_float && let Ok(parsed) = numeric_text.parse::<i128>() {
        if let Ok(value) = i16::try_from(parsed) {
            return Ok(Value::Integer(value));
        }
        if let Ok(value) = i32::try_from(parsed) {
            return Ok(Value::Long(value));
        }
        if let Ok(value) = i64::try_from(parsed) {
            return Ok(Value::LongLong(value));
        }
    }
    let value = number
        .value
        .or_else(|| numeric_text.parse::<f64>().ok().filter(|v| v.is_finite()))
        .ok_or_else(|| ValueError::overflow("numeric literal overflow"))?;
    Ok(Value::Double(value))
}

// ---------------------------------------------------------------------------
// Procedure compilation
// ---------------------------------------------------------------------------

#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
fn compile_procedure(
    module_idx: usize,
    parsed_module: &ParsedModule,
    proc: &Procedure,
    module: &CompiledModule,
    udt_defs: &BTreeMap<String, Rc<UdtDef>>,
    global_env: &BTreeMap<String, Value>,
) -> (CompiledProcedure, Vec<SymbolDiagnostic>) {
    let mut diagnostics = Vec::new();
    let mut compile_env = global_env.clone();
    for (name, (value, _)) in &module.constants {
        compile_env.insert(name.clone(), value.clone());
    }
    let mut locals: Vec<LocalDef> = Vec::new();
    let mut local_names: BTreeSet<String> = BTreeSet::new();
    let mut constants: Vec<(String, Value)> = Vec::new();
    let mut const_names: BTreeSet<String> = BTreeSet::new();
    let base = module.options.base;

    let resolve_type = |type_ref: Option<&TypeRef>, suffix: Option<char>| -> VbaType {
        if let Some(type_ref) = type_ref {
            let ty = resolve_type_ref_simple(type_ref);
            if let VbaType::UserDefined(name) = &ty {
                let lower = name.to_ascii_lowercase();
                if module.udts.contains_key(&lower) || udt_defs.contains_key(&lower) {
                    return VbaType::UserDefined(name.clone());
                }
                return VbaType::Object;
            }
            return ty;
        }
        suffix
            .and_then(VbaType::from_suffix)
            .unwrap_or(VbaType::Variant)
    };

    collect_proc_locals(
        &proc.body,
        &proc.name,
        proc.is_static,
        module,
        &mut locals,
        &mut local_names,
        &mut constants,
        &mut const_names,
        &mut compile_env,
        &mut diagnostics,
        &resolve_type,
        base,
    );

    let return_type = resolve_type(proc.return_type.as_ref(), proc.suffix);
    let return_lower = proc.name.to_ascii_lowercase();
    if !local_names.contains(&return_lower) {
        locals.push(LocalDef {
            auto_new: None,
            name: proc.name.clone(),
            name_lower: return_lower.clone(),
            ty: return_type.clone(),
            is_array: false,
            fixed_bounds: None,
            is_static: false,
        });
        local_names.insert(return_lower);
    }

    let mut params = Vec::new();
    let mut param_seen = BTreeSet::new();
    for param in &proc.params {
        let ty = resolve_type(param.type_name.as_ref(), param.suffix);
        let default = match &param.default {
            Some(expr) => match const_eval_expr(expr, &compile_env) {
                Ok(value) => Some(match value.coerce_to(&ty) {
                    Ok(value) => value,
                    Err(error) => {
                        diagnostics.push(compile_diag(
                            "vba.compile.constant_conversion",
                            format!("default for parameter '{}': {error}", param.name),
                            &parsed_module.name,
                            Some(&proc.name),
                            Some(param.span),
                        ));
                        ty.default_value()
                    }
                }),
                Err(detail) => {
                    diagnostics.push(compile_diag(
                        "vba.compile.non_constant_expression",
                        format!(
                            "default for parameter '{}' is not constant: {detail}",
                            param.name
                        ),
                        &parsed_module.name,
                        Some(&proc.name),
                        Some(param.span),
                    ));
                    None
                }
            },
            None => None,
        };
        let lower = param.name.to_ascii_lowercase();
        param_seen.insert(lower.clone());
        params.push(ParamDef {
            name: param.name.clone(),
            name_lower: lower,
            ty,
            is_array: param.is_array,
            pass_mode: param.pass_mode.unwrap_or(PassMode::ByRef),
            optional: param.optional,
            param_array: param.param_array,
            default,
        });
    }
    // Parameters shadow any same-named locals.
    locals.retain(|local| !param_seen.contains(&local.name_lower));
    let local_total_cells: usize = locals
        .iter()
        .filter_map(|local| local.fixed_bounds.as_ref())
        .map(|bounds| fixed_bounds_cells(bounds))
        .fold(0usize, usize::saturating_add);
    if local_total_cells > COMPILE_MAX_ARRAY_CELLS {
        diagnostics.push(compile_diag(
            "vba.compile.array_too_large",
            format!(
                "procedure '{}' fixed arrays exceed compile-time cell limit {COMPILE_MAX_ARRAY_CELLS}",
                proc.name
            ),
            &parsed_module.name,
            Some(&proc.name),
            Some(proc.span),
        ));
        for local in &mut locals {
            local.fixed_bounds = None;
        }
    }

    let mut line_numbers = BTreeMap::new();
    collect_line_number_map(&proc.body, &mut line_numbers);
    let mut ctx = CompileCtx {
        module,
        procedure: &proc.name,
        ops: Vec::new(),
        op_lines: Vec::new(),
        line_numbers,
        current_line: 0,
        with_depth: 0,
        for_depth: 0,
        with_depths: Vec::new(),
        for_depths: Vec::new(),
        labels: BTreeMap::new(),
        fixups: Vec::new(),
        temp_count: 0,
        exit_scopes: Vec::new(),
        diagnostics: Vec::new(),
    };
    compile_block(&mut ctx, &proc.body, module.options.compare);
    diagnostics.append(&mut ctx.diagnostics);
    let finalize_labels = ctx.labels.clone();
    for fixup in std::mem::take(&mut ctx.fixups) {
        let key = fixup.target.key();
        if let Some(target) = finalize_labels.get(&key).copied() {
            if let Some(op) = ctx.ops.get_mut(fixup.op_index) {
                match (&fixup.kind, op) {
                    (FixupKind::Jump, Op::Jump { target: slot })
                    | (FixupKind::GoSub, Op::GoSub { target: slot }) => *slot = target,
                    _ => {}
                }
            }
        } else {
            diagnostics.push(compile_diag(
                "vba.compile.label_not_defined",
                format!("label or line number '{key}' is not defined"),
                &parsed_module.name,
                Some(&proc.name),
                Some(fixup.span),
            ));
            if let Some(op) = ctx.ops.get_mut(fixup.op_index) {
                match &fixup.kind {
                    FixupKind::Jump | FixupKind::GoSub => {
                        *op = Op::InvalidLabel {
                            target: key,
                            span: fixup.span,
                        };
                    }
                }
            }
        }
    }

    let compiled = CompiledProcedure {
        module_idx,
        name: proc.name.clone(),
        name_lower: proc.name.to_ascii_lowercase(),
        kind: proc.kind,
        visibility: proc.visibility,
        is_static: proc.is_static,
        is_default: proc.is_default,
        params,
        locals,
        constants,
        return_type,
        ops: ctx.ops,
        op_lines: ctx.op_lines,
        labels: ctx.labels,
        with_depths: ctx.with_depths,
        for_depths: ctx.for_depths,
        temp_count: ctx.temp_count,
        span: proc.span,
        source_module_name: parsed_module.name.clone(),
    };
    (compiled, diagnostics)
}

#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
fn collect_proc_locals(
    body: &[Stmt],
    proc_name: &str,
    proc_static: bool,
    module: &CompiledModule,
    locals: &mut Vec<LocalDef>,
    local_names: &mut BTreeSet<String>,
    constants: &mut Vec<(String, Value)>,
    const_names: &mut BTreeSet<String>,
    env: &mut BTreeMap<String, Value>,
    diagnostics: &mut Vec<SymbolDiagnostic>,
    resolve_type: &impl Fn(Option<&TypeRef>, Option<char>) -> VbaType,
    base: u8,
) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Dim { is_static, decls } => {
                for spec in decls {
                    let lower = spec.name.to_ascii_lowercase();
                    if !local_names.insert(lower.clone()) {
                        diagnostics.push(compile_diag(
                            "vba.compile.duplicate_local",
                            format!("duplicate local variable '{}'", spec.name),
                            &module.name,
                            Some(proc_name),
                            Some(spec.span),
                        ));
                        continue;
                    }
                    let ty = resolve_type(spec.type_name.as_ref(), spec.suffix);
                    let fixed_bounds = if spec.is_array {
                        match &spec.bounds {
                            Some(bounds) if !bounds.is_empty() => {
                                match eval_bounds_const(bounds, base, env) {
                                    Ok(bounds) => Some(bounds),
                                    Err(detail) => {
                                        diagnostics.push(compile_diag(
                                            "vba.compile.constant_required",
                                            format!("array '{}': {detail}", spec.name),
                                            &module.name,
                                            Some(proc_name),
                                            Some(spec.span),
                                        ));
                                        None
                                    }
                                }
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    locals.push(LocalDef {
                        auto_new: auto_new_class(spec),
                        name: spec.name.clone(),
                        name_lower: lower,
                        ty,
                        is_array: spec.is_array,
                        fixed_bounds,
                        is_static: proc_static || *is_static,
                    });
                }
            }
            StmtKind::Const(decl) => {
                for spec in &decl.decls {
                    let lower = spec.name.to_ascii_lowercase();
                    if !local_names.insert(lower.clone()) {
                        diagnostics.push(compile_diag(
                            "vba.compile.duplicate_local",
                            format!("duplicate local constant '{}'", spec.name),
                            &module.name,
                            Some(proc_name),
                            Some(spec.span),
                        ));
                        continue;
                    }
                    const_names.insert(lower.clone());
                    let value = match const_eval_expr(&spec.value, env) {
                        Ok(value) => {
                            if let Some(ty) = resolve_const_type(spec, module) {
                                value.coerce_to(&ty).unwrap_or_else(|_| ty.default_value())
                            } else {
                                value
                            }
                        }
                        Err(detail) => {
                            diagnostics.push(compile_diag(
                                "vba.compile.non_constant_expression",
                                format!("local constant '{}': {detail}", spec.name),
                                &module.name,
                                Some(proc_name),
                                Some(spec.span),
                            ));
                            Value::Empty
                        }
                    };
                    env.insert(lower.clone(), value.clone());
                    constants.push((lower, value));
                }
            }
            StmtKind::If(if_stmt) => {
                collect_proc_locals(
                    &if_stmt.then_branch,
                    proc_name,
                    proc_static,
                    module,
                    locals,
                    local_names,
                    constants,
                    const_names,
                    env,
                    diagnostics,
                    resolve_type,
                    base,
                );
                for branch in &if_stmt.else_ifs {
                    collect_proc_locals(
                        &branch.body,
                        proc_name,
                        proc_static,
                        module,
                        locals,
                        local_names,
                        constants,
                        const_names,
                        env,
                        diagnostics,
                        resolve_type,
                        base,
                    );
                }
                collect_proc_locals(
                    &if_stmt.else_branch,
                    proc_name,
                    proc_static,
                    module,
                    locals,
                    local_names,
                    constants,
                    const_names,
                    env,
                    diagnostics,
                    resolve_type,
                    base,
                );
            }
            StmtKind::SelectCase(select) => {
                for clause in &select.cases {
                    collect_proc_locals(
                        &clause.body,
                        proc_name,
                        proc_static,
                        module,
                        locals,
                        local_names,
                        constants,
                        const_names,
                        env,
                        diagnostics,
                        resolve_type,
                        base,
                    );
                }
            }
            StmtKind::For(for_stmt) => collect_proc_locals(
                &for_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::ForEach(for_each) => collect_proc_locals(
                &for_each.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::DoLoop(loop_stmt) => collect_proc_locals(
                &loop_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::While(while_stmt) => collect_proc_locals(
                &while_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            StmtKind::With(with_stmt) => collect_proc_locals(
                &with_stmt.body,
                proc_name,
                proc_static,
                module,
                locals,
                local_names,
                constants,
                const_names,
                env,
                diagnostics,
                resolve_type,
                base,
            ),
            _ => {}
        }
    }
}

fn collect_line_number_map(body: &[Stmt], map: &mut BTreeMap<u32, i64>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Label(crate::ast::JumpTarget::Line(number)) => {
                let value = i64::try_from(*number).unwrap_or(i64::MAX);
                map.insert(stmt.span.start_line, value);
            }
            StmtKind::If(if_stmt) => {
                collect_line_number_map(&if_stmt.then_branch, map);
                for branch in &if_stmt.else_ifs {
                    collect_line_number_map(&branch.body, map);
                }
                collect_line_number_map(&if_stmt.else_branch, map);
            }
            StmtKind::SelectCase(select) => {
                for clause in &select.cases {
                    collect_line_number_map(&clause.body, map);
                }
            }
            StmtKind::For(for_stmt) => collect_line_number_map(&for_stmt.body, map),
            StmtKind::ForEach(for_each) => collect_line_number_map(&for_each.body, map),
            StmtKind::DoLoop(loop_stmt) => collect_line_number_map(&loop_stmt.body, map),
            StmtKind::While(while_stmt) => collect_line_number_map(&while_stmt.body, map),
            StmtKind::With(with_stmt) => collect_line_number_map(&with_stmt.body, map),
            _ => {}
        }
    }
}

fn compile_block(ctx: &mut CompileCtx<'_>, body: &[Stmt], compare: OptionCompare) {
    let _ = compare;
    for stmt in body {
        compile_stmt(ctx, stmt);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "long validation/dispatch flow is clearer kept together"
)]
fn compile_stmt(ctx: &mut CompileCtx<'_>, stmt: &Stmt) {
    ctx.current_line = ctx
        .line_numbers
        .get(&stmt.span.start_line)
        .copied()
        .unwrap_or(0);
    match &stmt.kind {
        StmtKind::Assign {
            target, value, set, ..
        } => ctx.emit(Op::Assign {
            target: target.clone(),
            value: value.clone(),
            set: *set,
            span: stmt.span,
        }),
        StmtKind::Call(expr) => ctx.emit(Op::CallStmt {
            expr: expr.clone(),
            span: stmt.span,
        }),
        StmtKind::Dim { .. } | StmtKind::Const(_) => {}
        StmtKind::ReDim { preserve, decls } => ctx.emit(Op::ReDim {
            preserve: *preserve,
            decls: decls.clone(),
            base: ctx.module.options.base,
            span: stmt.span,
        }),
        StmtKind::Erase { targets } => ctx.emit(Op::Erase {
            targets: targets.clone(),
            span: stmt.span,
        }),
        StmtKind::If(if_stmt) => compile_if(ctx, if_stmt),
        StmtKind::SelectCase(select) => compile_select(ctx, select),
        StmtKind::For(for_stmt) => compile_for(ctx, for_stmt),
        StmtKind::ForEach(for_each) => compile_for_each(ctx, for_each),
        StmtKind::DoLoop(loop_stmt) => compile_do_loop(ctx, loop_stmt),
        StmtKind::While(while_stmt) => compile_while(ctx, while_stmt),
        StmtKind::With(with_stmt) => compile_with(ctx, with_stmt),
        StmtKind::Exit(kind) => match kind {
            crate::ast::ExitKind::For => {
                if let Some(scope_index) = find_exit_scope_index(&ctx.exit_scopes, true) {
                    let index = ctx.ops.len();
                    ctx.emit(Op::Jump { target: 0 });
                    if let Some(ExitScope::For(patches)) = ctx.exit_scopes.get_mut(scope_index) {
                        patches.push(index);
                    }
                } else {
                    ctx.diagnostics.push(compile_diag(
                        "vba.compile.invalid_exit",
                        "Exit For outside a For loop",
                        &ctx.module.name,
                        Some(ctx.procedure),
                        Some(stmt.span),
                    ));
                    ctx.emit(Op::Nop);
                }
            }
            crate::ast::ExitKind::Do => {
                if let Some(scope_index) = find_exit_scope_index(&ctx.exit_scopes, false) {
                    let index = ctx.ops.len();
                    ctx.emit(Op::Jump { target: 0 });
                    if let Some(ExitScope::Do(patches)) = ctx.exit_scopes.get_mut(scope_index) {
                        patches.push(index);
                    }
                } else {
                    ctx.diagnostics.push(compile_diag(
                        "vba.compile.invalid_exit",
                        "Exit Do outside a Do loop",
                        &ctx.module.name,
                        Some(ctx.procedure),
                        Some(stmt.span),
                    ));
                    ctx.emit(Op::Nop);
                }
            }
            crate::ast::ExitKind::Sub
            | crate::ast::ExitKind::Function
            | crate::ast::ExitKind::Property => {
                ctx.emit(Op::Jump { target: usize::MAX });
            }
        },
        StmtKind::GoTo(target) => {
            let index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            ctx.fixups.push(Fixup {
                op_index: index,
                kind: FixupKind::Jump,
                target: target.clone(),
                span: stmt.span,
                module: ctx.module.name.clone(),
                procedure: ctx.procedure.to_string(),
            });
        }
        StmtKind::GoSub(target) => {
            let index = ctx.ops.len();
            ctx.emit(Op::GoSub { target: 0 });
            ctx.fixups.push(Fixup {
                op_index: index,
                kind: FixupKind::GoSub,
                target: target.clone(),
                span: stmt.span,
                module: ctx.module.name.clone(),
                procedure: ctx.procedure.to_string(),
            });
        }
        StmtKind::Return => ctx.emit(Op::ReturnFromGoSub { span: stmt.span }),
        StmtKind::Label(target) => {
            let key = target.key();
            if ctx.labels.contains_key(&key) {
                ctx.diagnostics.push(compile_diag(
                    "vba.compile.duplicate_label",
                    format!("duplicate label '{key}'"),
                    &ctx.module.name,
                    Some(ctx.procedure),
                    Some(stmt.span),
                ));
            } else {
                ctx.labels.insert(key, ctx.ops.len());
            }
        }
        StmtKind::OnError(action) => ctx.emit(Op::OnError {
            action: action.clone(),
            span: stmt.span,
        }),
        StmtKind::Resume(kind) => ctx.emit(Op::Resume {
            kind: kind.clone(),
            span: stmt.span,
        }),
        StmtKind::End => ctx.emit(Op::EndProgram),
        StmtKind::Error(expr) => ctx.emit(Op::RaiseError {
            number: expr.clone(),
            span: stmt.span,
        }),
        StmtKind::File(statement) => ctx.emit(Op::File {
            statement: statement.clone(),
            span: stmt.span,
        }),
        StmtKind::RaiseEvent { name, args, span } => ctx.emit(Op::RaiseEvent {
            name: name.clone(),
            args: args.clone(),
            span: *span,
        }),
        StmtKind::Unsupported { operation, detail } => ctx.emit(Op::Unsupported {
            operation: operation.clone(),
            detail: detail.clone(),
            span: stmt.span,
        }),
    }
}

fn find_exit_scope_index(scopes: &[ExitScope], want_for: bool) -> Option<usize> {
    for (index, scope) in scopes.iter().enumerate().rev() {
        match (scope, want_for) {
            (ExitScope::For(_), true) | (ExitScope::Do(_), false) => return Some(index),
            _ => {}
        }
    }
    None
}

fn compile_if(ctx: &mut CompileCtx<'_>, if_stmt: &crate::ast::IfStmt) {
    let mut end_jumps = Vec::new();
    ctx.emit(Op::JumpIfFalse {
        cond: if_stmt.condition.clone(),
        target: 0,
        span: if_stmt.condition.span,
    });
    let false_jump = ctx.ops.len() - 1;
    compile_block(ctx, &if_stmt.then_branch, OptionCompare::Binary);
    if !if_stmt.else_ifs.is_empty() || !if_stmt.else_branch.is_empty() {
        let jump_index = ctx.ops.len();
        ctx.emit(Op::Jump { target: 0 });
        end_jumps.push(jump_index);
    }
    ctx.patch_target(false_jump);
    for branch in &if_stmt.else_ifs {
        ctx.emit(Op::JumpIfFalse {
            cond: branch.condition.clone(),
            target: 0,
            span: branch.condition.span,
        });
        let next_false = ctx.ops.len() - 1;
        compile_block(ctx, &branch.body, OptionCompare::Binary);
        if !if_stmt.else_branch.is_empty() || end_jumps.len() < if_stmt.else_ifs.len() {
            let jump_index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            end_jumps.push(jump_index);
        }
        ctx.patch_target(next_false);
    }
    compile_block(ctx, &if_stmt.else_branch, OptionCompare::Binary);
    for jump_index in end_jumps {
        ctx.patch_target(jump_index);
    }
}

fn compile_select(ctx: &mut CompileCtx<'_>, select: &crate::ast::SelectCaseStmt) {
    let slot = ctx.temp_count;
    ctx.temp_count += 1;
    ctx.emit(Op::SetTemp {
        slot,
        value: select.expr.clone(),
    });
    let temp_expr = |span: Span| Expr::new(ExprKind::Temp(slot), span);
    let mut end_jumps = Vec::new();
    for clause in &select.cases {
        if clause.is_else {
            compile_block(ctx, &clause.body, OptionCompare::Binary);
            let jump_index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            end_jumps.push(jump_index);
            continue;
        }
        let mut test_expr: Option<Expr> = None;
        for pattern in &clause.patterns {
            let pattern_expr = match pattern {
                CasePattern::Value(expr) => Expr::new(
                    ExprKind::Binary {
                        op: crate::ast::BinaryOp::Eq,
                        left: Box::new(temp_expr(expr.span)),
                        right: Box::new(expr.clone()),
                    },
                    expr.span,
                ),
                CasePattern::Range { lower, upper } => {
                    let lower_test = Expr::new(
                        ExprKind::Binary {
                            op: crate::ast::BinaryOp::Ge,
                            left: Box::new(temp_expr(lower.span)),
                            right: Box::new(lower.clone()),
                        },
                        lower.span,
                    );
                    let upper_test = Expr::new(
                        ExprKind::Binary {
                            op: crate::ast::BinaryOp::Le,
                            left: Box::new(temp_expr(upper.span)),
                            right: Box::new(upper.clone()),
                        },
                        upper.span,
                    );
                    Expr::new(
                        ExprKind::Binary {
                            op: crate::ast::BinaryOp::AndAlso,
                            left: Box::new(lower_test),
                            right: Box::new(upper_test),
                        },
                        clause.span,
                    )
                }
                CasePattern::Is { op, operand } => Expr::new(
                    ExprKind::Binary {
                        op: op.as_binary(),
                        left: Box::new(temp_expr(operand.span)),
                        right: Box::new(operand.clone()),
                    },
                    operand.span,
                ),
            };
            test_expr = Some(match test_expr {
                None => pattern_expr,
                Some(previous) => Expr::new(
                    ExprKind::Binary {
                        op: crate::ast::BinaryOp::OrElse,
                        left: Box::new(previous),
                        right: Box::new(pattern_expr),
                    },
                    clause.span,
                ),
            });
        }
        if let Some(test) = test_expr {
            ctx.emit(Op::JumpIfFalse {
                cond: test,
                target: 0,
                span: clause.span,
            });
            let next_clause = ctx.ops.len() - 1;
            compile_block(ctx, &clause.body, OptionCompare::Binary);
            let jump_index = ctx.ops.len();
            ctx.emit(Op::Jump { target: 0 });
            end_jumps.push(jump_index);
            ctx.patch_target(next_clause);
        }
    }
    for jump_index in end_jumps {
        ctx.patch_target(jump_index);
    }
}

fn compile_for(ctx: &mut CompileCtx<'_>, for_stmt: &crate::ast::ForStmt) {
    ctx.emit(Op::ForInit {
        variable: for_stmt.variable.clone(),
        start: for_stmt.start.clone(),
        end: for_stmt.end.clone(),
        step: for_stmt.step.clone(),
        span: for_stmt.span,
    });
    ctx.for_depth += 1;
    let test_pc = ctx.ops.len();
    ctx.emit(Op::ForTest {
        exit_target: 0,
        span: for_stmt.span,
    });
    let test_index = ctx.ops.len() - 1;
    ctx.exit_scopes.push(ExitScope::For(Vec::new()));
    compile_block(ctx, &for_stmt.body, OptionCompare::Binary);
    ctx.emit(Op::ForNext {
        test_target: test_pc,
        span: for_stmt.span,
    });
    ctx.for_depth -= 1;
    let exit_pc = ctx.ops.len();
    if let Some(scope) = ctx.exit_scopes.pop()
        && let ExitScope::For(patches) = scope
    {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    if let Some(op) = ctx.ops.get_mut(test_index)
        && let Op::ForTest { exit_target, .. } = op
    {
        *exit_target = exit_pc;
    }
}

fn compile_for_each(ctx: &mut CompileCtx<'_>, for_each: &crate::ast::ForEachStmt) {
    ctx.emit(Op::ForEachInit {
        variable: for_each.variable.clone(),
        collection: for_each.collection.clone(),
        span: for_each.span,
    });
    ctx.for_depth += 1;
    let test_pc = ctx.ops.len();
    ctx.emit(Op::ForEachTest {
        exit_target: 0,
        span: for_each.span,
    });
    let test_index = ctx.ops.len() - 1;
    ctx.exit_scopes.push(ExitScope::For(Vec::new()));
    compile_block(ctx, &for_each.body, OptionCompare::Binary);
    ctx.emit(Op::ForEachNext {
        test_target: test_pc,
        span: for_each.span,
    });
    ctx.for_depth -= 1;
    let exit_pc = ctx.ops.len();
    if let Some(scope) = ctx.exit_scopes.pop()
        && let ExitScope::For(patches) = scope
    {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    if let Some(op) = ctx.ops.get_mut(test_index)
        && let Op::ForEachTest { exit_target, .. } = op
    {
        *exit_target = exit_pc;
    }
}

fn compile_do_loop(ctx: &mut CompileCtx<'_>, loop_stmt: &crate::ast::DoLoopStmt) {
    ctx.exit_scopes.push(ExitScope::Do(Vec::new()));
    let loop_start = ctx.ops.len();
    let mut exit_jumps = Vec::new();
    if let Some((kind, condition)) = &loop_stmt.pre_condition {
        match kind {
            crate::ast::LoopConditionKind::While => {
                ctx.emit(Op::JumpIfFalse {
                    cond: condition.clone(),
                    target: 0,
                    span: condition.span,
                });
            }
            crate::ast::LoopConditionKind::Until => {
                ctx.emit(Op::JumpIfTrue {
                    cond: condition.clone(),
                    target: 0,
                    span: condition.span,
                });
            }
        }
        exit_jumps.push(ctx.ops.len() - 1);
    }
    let body_start = ctx.ops.len();
    compile_block(ctx, &loop_stmt.body, OptionCompare::Binary);
    match &loop_stmt.post_condition {
        Some((kind, condition)) => match kind {
            crate::ast::LoopConditionKind::While => {
                ctx.emit(Op::JumpIfTrue {
                    cond: condition.clone(),
                    target: body_start,
                    span: condition.span,
                });
            }
            crate::ast::LoopConditionKind::Until => {
                ctx.emit(Op::JumpIfFalse {
                    cond: condition.clone(),
                    target: body_start,
                    span: condition.span,
                });
            }
        },
        None => {
            ctx.emit(Op::Jump { target: loop_start });
        }
    }
    let exit_pc = ctx.ops.len();
    if let Some(ExitScope::Do(patches)) = ctx.exit_scopes.pop() {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    for exit_jump in exit_jumps {
        let target = ctx.ops.len();
        if let Some(op) = ctx.ops.get_mut(exit_jump)
            && let Op::JumpIfFalse { target: slot, .. } | Op::JumpIfTrue { target: slot, .. } = op
        {
            *slot = target;
        }
    }
}

fn compile_while(ctx: &mut CompileCtx<'_>, while_stmt: &crate::ast::WhileStmt) {
    let test_pc = ctx.ops.len();
    ctx.emit(Op::JumpIfFalse {
        cond: while_stmt.condition.clone(),
        target: 0,
        span: while_stmt.condition.span,
    });
    let exit_index = ctx.ops.len() - 1;
    ctx.exit_scopes.push(ExitScope::Do(Vec::new()));
    compile_block(ctx, &while_stmt.body, OptionCompare::Binary);
    ctx.emit(Op::Jump { target: test_pc });
    let exit_pc = ctx.ops.len();
    if let Some(scope) = ctx.exit_scopes.pop()
        && let ExitScope::Do(patches) = scope
    {
        for patch in patches {
            if let Some(op) = ctx.ops.get_mut(patch)
                && let Op::Jump { target } = op
            {
                *target = exit_pc;
            }
        }
    }
    if let Some(op) = ctx.ops.get_mut(exit_index)
        && let Op::JumpIfFalse { target, .. } = op
    {
        *target = exit_pc;
    }
}

fn compile_with(ctx: &mut CompileCtx<'_>, with_stmt: &crate::ast::WithStmt) {
    ctx.emit(Op::WithPush {
        expr: with_stmt.expr.clone(),
        span: with_stmt.expr.span,
    });
    ctx.with_depth += 1;
    compile_block(ctx, &with_stmt.body, OptionCompare::Binary);
    ctx.emit(Op::WithPop);
    ctx.with_depth -= 1;
}

// ---------------------------------------------------------------------------
// Runtime frames, lvalues, object heap
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum LValue {
    Cell {
        cell: Rc<RefCell<Value>>,
        ty: VbaType,
    },
    ArrayElem {
        array: Rc<RefCell<VbaArray>>,
        indices: Vec<i32>,
    },
    UdtField {
        udt: Rc<RefCell<UdtValue>>,
        field_lower: String,
        ty: VbaType,
    },
}

impl LValue {
    fn get(&self) -> Result<Value, RuntimeError> {
        match self {
            Self::Cell { cell, .. } => Ok(cell.borrow().clone()),
            Self::ArrayElem { array, indices } => {
                let array_ref = array.borrow();
                Ok(array_ref.get(indices)?)
            }
            Self::UdtField {
                udt, field_lower, ..
            } => {
                let udt_ref = udt.borrow();
                let field = udt_ref.fields.get(field_lower).ok_or_else(|| {
                    RuntimeError::vba(error_number::OBJECT_UNSUPPORTED, "UDT field not found")
                })?;
                Ok(field.value.clone())
            }
        }
    }

    fn set(&self, value: Value) -> Result<(), RuntimeError> {
        match self {
            Self::Cell { cell, ty } => {
                let converted = convert_for_slot(value, ty)?;
                *cell.borrow_mut() = converted;
                Ok(())
            }
            Self::ArrayElem { array, indices } => {
                let base_type = array.borrow().base_type.clone();
                let converted = if matches!(base_type, VbaType::Variant) {
                    value
                } else {
                    value.coerce_to(&base_type)?
                };
                array.borrow_mut().set_raw(indices, converted)?;
                Ok(())
            }
            Self::UdtField {
                udt,
                field_lower,
                ty,
            } => {
                let converted = convert_for_slot(value, ty)?;
                let mut udt_ref = udt.borrow_mut();
                let field = udt_ref.fields.get_mut(field_lower).ok_or_else(|| {
                    RuntimeError::vba(error_number::OBJECT_UNSUPPORTED, "UDT field not found")
                })?;
                field.value = converted;
                Ok(())
            }
        }
    }

    fn cell(&self) -> Option<Rc<RefCell<Value>>> {
        match self {
            Self::Cell { cell, .. } => Some(Rc::clone(cell)),
            _ => None,
        }
    }
}

fn convert_for_slot(value: Value, ty: &VbaType) -> Result<Value, RuntimeError> {
    match ty {
        VbaType::Variant | VbaType::Empty => Ok(value),
        VbaType::Array(_) => match value {
            Value::Array(_) | Value::Empty => Ok(value),
            _ => Err(ValueError::type_mismatch("array variable requires an array value").into()),
        },
        VbaType::Null => Ok(Value::Null),
        other => Ok(value.coerce_to(other)?),
    }
}

#[expect(
    dead_code,
    reason = "retained for runtime metadata, diagnostics, or host compatibility"
)]
#[derive(Debug, Clone)]
struct PreparedArg {
    name: Option<String>,
    value: Option<Value>,
    lvalue: Option<LValue>,
    span: Span,
}

#[derive(Debug, Clone, Default)]
enum ErrorMode {
    #[default]
    None,
    ResumeNext,
    GoTo(JumpTarget),
}

#[derive(Debug, Clone)]
enum LoopState {
    For {
        variable: String,
        end: Value,
        step: Value,
    },
    ForEach {
        variable: String,
        items: Vec<Value>,
        index: usize,
    },
}

pub(crate) struct Frame {
    code: Rc<CompiledProcedure>,
    module_idx: usize,
    this_obj: Option<ObjectRef>,
    locals: BTreeMap<String, Rc<RefCell<Value>>>,
    local_types: BTreeMap<String, VbaType>,
    fixed_arrays: BTreeSet<String>,
    consts: BTreeMap<String, Value>,
    const_names: BTreeSet<String>,
    copy_out: Vec<(LValue, Rc<RefCell<Value>>)>,
    with_stack: Vec<Value>,
    temps: Vec<Value>,
    for_stack: Vec<LoopState>,
    gosub_stack: Vec<usize>,
    error_mode: ErrorMode,
    in_handler: bool,
    last_error_pc: Option<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct ClassInstance {
    pub(crate) module_idx: usize,
    pub(crate) class_name: String,
    pub(crate) fields: BTreeMap<String, Rc<RefCell<Value>>>,
    pub(crate) field_types: BTreeMap<String, VbaType>,
    pub(crate) field_visibility: BTreeMap<String, Visibility>,
    pub(crate) terminated: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct CollectionEntry {
    pub(crate) key: Option<String>,
    pub(crate) item: Value,
}

#[derive(Debug, Clone)]
pub(crate) struct CollectionInstance {
    pub(crate) entries: Vec<CollectionEntry>,
}

#[derive(Debug, Clone)]
pub(crate) enum ObjectSlot {
    Class(ClassInstance),
    Collection(CollectionInstance),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ErrState {
    pub(crate) number: i32,
    pub(crate) description: String,
    pub(crate) source: String,
    pub(crate) help_file: String,
    pub(crate) help_context: i32,
    pub(crate) last_dll_error: i32,
    pub(crate) line: i64,
}

// ---------------------------------------------------------------------------
// Interpreter
// ---------------------------------------------------------------------------

/// Stateful VBA interpreter over a compiled [`Program`].
pub struct Interpreter {
    pub(crate) program: Program,
    pub(crate) limits: ExecutionLimits,
    pub(crate) host: Box<dyn HostServices>,
    pub(crate) module_state: Vec<ModuleState>,
    pub(crate) static_locals: BTreeMap<String, Rc<RefCell<Value>>>,
    pub(crate) objects: Vec<ObjectSlot>,
    pub(crate) err: ErrState,
    pub(crate) rng: VbaRng,
    pub(crate) steps: u64,
    pub(crate) call_depth: usize,
    pub(crate) stopped: bool,
    pub(crate) model: ObjectModelState,
    pub(crate) interaction: InteractionState,
    pub(crate) open_files: BTreeMap<u16, OpenVbaFile>,
    pub(crate) dir_iter: Option<DirIteration>,
    pub(crate) event_depth: usize,
    pub(crate) event_sequence: u64,
    pub(crate) event_sinks: Vec<EventSink>,
    pub(crate) event_limits: crate::events::EventLimits,
    pub(crate) last_event_report: Option<crate::events::EventDispatchReport>,
    pub(crate) allowed_factories: BTreeSet<String>,
}

/// Binding of a `WithEvents` module variable to a class instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventSink {
    pub(crate) owner_module: usize,
    owner_instance: Option<usize>,
    pub(crate) variable_lower: String,
    pub(crate) object_id: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ModuleState {
    pub vars: BTreeMap<String, Rc<RefCell<Value>>>,
}

impl fmt::Debug for Interpreter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Interpreter")
            .field("program", &self.program)
            .field("limits", &self.limits)
            .field("steps", &self.steps)
            .field("call_depth", &self.call_depth)
            .field("objects", &self.objects.len())
            .field("err", &self.err)
            .finish_non_exhaustive()
    }
}

impl Interpreter {
    /// Creates an interpreter with the default deterministic host and default
    /// execution limits.
    #[must_use]
    pub fn new(program: Program) -> Self {
        Self::with_host(program, ExecutionLimits::default(), Box::new(DefaultHost))
    }

    /// Creates an interpreter with explicit limits and default host.
    #[must_use]
    pub fn with_limits(program: Program, limits: ExecutionLimits) -> Self {
        Self::with_host(program, limits, Box::new(DefaultHost))
    }

    /// Creates an interpreter with explicit execution limits and host services.
    #[must_use]
    pub fn with_host(
        program: Program,
        limits: ExecutionLimits,
        host: Box<dyn HostServices>,
    ) -> Self {
        let mut interpreter = Self {
            program,
            limits,
            host,
            module_state: Vec::new(),
            static_locals: BTreeMap::new(),
            objects: Vec::new(),
            err: ErrState::default(),
            rng: VbaRng::default(),
            steps: 0,
            call_depth: 0,
            stopped: false,
            model: ObjectModelState::default(),
            interaction: InteractionState::default(),
            open_files: BTreeMap::new(),
            dir_iter: None,
            event_depth: 0,
            event_sequence: 0,
            event_sinks: Vec::new(),
            event_limits: crate::events::EventLimits::default(),
            last_event_report: None,
            allowed_factories: BTreeSet::new(),
        };
        interpreter.initialize_module_state();
        interpreter
    }

    /// Returns the compiled program.
    #[must_use]
    pub const fn program(&self) -> &Program {
        &self.program
    }

    /// Returns the execution limits.
    #[must_use]
    pub const fn limits(&self) -> &ExecutionLimits {
        &self.limits
    }

    /// Replaces the execution limits (validated on the next run).
    pub fn set_limits(&mut self, limits: ExecutionLimits) {
        self.limits = limits;
    }

    /// Returns the number of fuel/step ticks consumed by the current/last run.
    #[must_use]
    pub const fn steps_used(&self) -> u64 {
        self.steps
    }

    /// Returns the current `Err.Number`.
    #[must_use]
    pub const fn err_number(&self) -> i32 {
        self.err.number
    }

    /// Returns the current `Err.Description`.
    #[must_use]
    pub fn err_description(&self) -> &str {
        &self.err.description
    }

    /// Returns the current `Err.Source`.
    #[must_use]
    pub fn err_source(&self) -> &str {
        &self.err.source
    }

    /// Returns the numeric source line number associated with the last VBA
    /// error (`0` when the failing line had no numeric line number).
    #[must_use]
    pub const fn err_line(&self) -> i64 {
        self.err.line
    }

    /// Returns mutable access to the injected host services.
    pub fn host_mut(&mut self) -> &mut dyn HostServices {
        self.host.as_mut()
    }

    /// Returns the object-model state (workbook bridge, host objects, forms).
    #[must_use]
    pub const fn object_model(&self) -> &ObjectModelState {
        &self.model
    }

    /// Returns mutable object-model state.
    pub fn object_model_mut(&mut self) -> &mut ObjectModelState {
        &mut self.model
    }

    /// Installs a workbook host bridge (V2 object model backing) and enables
    /// the object model.
    pub fn set_workbook_host(&mut self, host: Box<dyn crate::object_model::WorkbookHost>) {
        self.model.set_host(host);
    }

    /// Enables the V2/V3 object model with the deterministic in-memory
    /// workbook (for example `Application`, `Range`, `Cells`, `Worksheets`).
    pub fn enable_object_model(&mut self) {
        self.model.enable_default();
    }

    /// Enables the built-in sandbox-safe `CreateObject` factories
    /// (`Scripting.Dictionary`, `Scripting.FileSystemObject`, `ADODB.Stream`,
    /// `MSXML2.XMLHTTP`/`ServerXMLHTTP`, `WinHttp.WinHttpRequest.5.1`,
    /// `Teburu.Clipboard`). Without this call (or a host capability provider)
    /// `CreateObject` is denied with `vba.sandbox.createobject_blocked`.
    pub fn enable_default_object_factories(&mut self) {
        for prog_id in [
            "scripting.dictionary",
            "scripting.filesystemobject",
            "adodb.stream",
            "msxml2.xmlhttp",
            "msxml2.xmlhttp.6.0",
            "msxml2.serverxmlhttp",
            "msxml2.serverxmlhttp.6.0",
            "winhttp.winhttprequest",
            "winhttp.winhttprequest.5.1",
            "teburu.clipboard",
            "clipboard",
            "new:{1c3b4210-f441-11ce-b9ea-00aa006b1a69}",
        ] {
            self.allowed_factories.insert(prog_id.to_string());
        }
    }

    /// Adds a ProgID to the built-in factory allowlist.
    pub fn allow_factory(&mut self, prog_id: impl Into<String>) {
        self.allowed_factories
            .insert(prog_id.into().trim().to_ascii_lowercase());
    }

    /// Returns whether a ProgID is enabled for built-in factory creation.
    #[must_use]
    pub fn is_factory_allowed(&self, prog_id: &str) -> bool {
        self.allowed_factories
            .contains(&prog_id.trim().to_ascii_lowercase())
    }

    /// Installs parsed UserForm definitions for `Show`/`Load` support.
    pub fn set_forms(&mut self, forms: Vec<crate::forms::FormDefinition>) {
        self.model.enable_default();
        self.model.set_forms(forms);
    }

    /// Returns the number of open VBA file handles.
    #[must_use]
    pub fn open_file_count(&self) -> usize {
        self.open_files.len()
    }

    /// Returns configured event limits.
    #[must_use]
    pub const fn event_limits_config(&self) -> &crate::events::EventLimits {
        &self.event_limits
    }

    /// Replaces event limits.
    pub fn set_event_limits(&mut self, limits: crate::events::EventLimits) {
        self.event_limits = limits;
    }

    pub(crate) fn event_limits(&self) -> &crate::events::EventLimits {
        &self.event_limits
    }

    pub(crate) const fn event_depth(&self) -> usize {
        self.event_depth
    }

    /// Returns the current event dispatch nesting depth.
    #[must_use]
    pub const fn current_event_depth(&self) -> usize {
        self.event_depth
    }

    fn sheet_for_module(&self, module_idx: usize) -> Option<String> {
        if !self.model.is_enabled() {
            return None;
        }
        let module = self.program.modules.get(module_idx)?;
        if module.kind != ModuleKind::Document {
            return None;
        }
        self.model.resolve_sheet(&module.name)
    }

    pub(crate) const fn set_event_depth(&mut self, depth: usize) {
        self.event_depth = depth;
    }

    pub(crate) fn set_last_event_report(&mut self, report: crate::events::EventDispatchReport) {
        self.last_event_report = Some(report);
    }

    pub(crate) fn program_modules(&self) -> &[CompiledModule] {
        &self.program.modules
    }

    pub(crate) fn reset_run_state(&mut self) {
        self.steps = 0;
        self.call_depth = 0;
        self.stopped = false;
        self.err = ErrState::default();
    }

    /// Invokes an event handler procedure with by-reference argument cells and
    /// returns the arguments after the call (for `Cancel` flags).
    pub(crate) fn invoke_event_handler(
        &mut self,
        proc_index: usize,
        args: &[Value],
    ) -> Result<Vec<Value>, RuntimeError> {
        self.invoke_bound_event(proc_index, args, None)
    }

    fn invoke_bound_event(
        &mut self,
        proc_index: usize,
        args: &[Value],
        owner: Option<usize>,
    ) -> Result<Vec<Value>, RuntimeError> {
        let cells: Vec<Rc<RefCell<Value>>> = args
            .iter()
            .map(|value| Rc::new(RefCell::new(value.clone())))
            .collect();
        let prepared: Vec<PreparedArg> = cells
            .iter()
            .map(|cell| PreparedArg {
                name: None,
                value: Some(cell.borrow().clone()),
                lvalue: Some(LValue::Cell {
                    cell: Rc::clone(cell),
                    ty: VbaType::Variant,
                }),
                span: Span::new(0, 0, 1, 1, 1, 1),
            })
            .collect();
        self.invoke_procedure(proc_index, &prepared, owner.map(ObjectRef::Class))?;
        Ok(cells.iter().map(|cell| cell.borrow().clone()).collect())
    }

    fn initialize_module_state(&mut self) {
        let module_count = self.program.modules.len();
        self.module_state = (0..module_count)
            .map(|_| ModuleState {
                vars: BTreeMap::new(),
            })
            .collect();
        for module_idx in 0..module_count {
            if self.program.modules[module_idx].kind == ModuleKind::Class {
                continue;
            }
            let globals = self.program.modules[module_idx].globals.clone();
            for global in globals {
                let value = self.initial_value_for_global(&global);
                let cell = Rc::new(RefCell::new(value));
                self.module_state[module_idx]
                    .vars
                    .insert(global.name_lower, cell);
            }
        }
    }

    fn initial_value_for_global(&self, global: &GlobalDef) -> Value {
        if global.is_array {
            if let Some(bounds) = &global.fixed_bounds
                && let Ok(array) = VbaArray::new(bounds.clone(), global.ty.clone())
            {
                return Value::Array(Rc::new(RefCell::new(array)));
            }
            return Value::Array(Rc::new(RefCell::new(VbaArray::unallocated(
                global.ty.clone(),
            ))));
        }
        self.default_value_for_type(&global.ty)
    }

    pub(crate) fn default_value_for_type(&self, ty: &VbaType) -> Value {
        match ty {
            VbaType::UserDefined(name) => {
                let lower = name.to_ascii_lowercase();
                if let Some(def) = self.program.udt_defs.get(&lower) {
                    let mut udt = UdtValue::empty(&def.name);
                    for field in &def.fields {
                        let value = if field.is_array {
                            match &field.fixed_bounds {
                                Some(bounds) => VbaArray::new(bounds.clone(), field.ty.clone())
                                    .map_or_else(
                                        |_| {
                                            Value::Array(Rc::new(RefCell::new(
                                                VbaArray::unallocated(field.ty.clone()),
                                            )))
                                        },
                                        |array| Value::Array(Rc::new(RefCell::new(array))),
                                    ),
                                None => Value::Array(Rc::new(RefCell::new(VbaArray::unallocated(
                                    field.ty.clone(),
                                )))),
                            }
                        } else {
                            self.default_value_for_type(&field.ty)
                        };
                        udt.fields.insert(
                            field.name_lower.clone(),
                            UdtFieldValue {
                                name: field.name.clone(),
                                field_type: field.ty.clone(),
                                value,
                            },
                        );
                    }
                    Value::Udt(Rc::new(RefCell::new(udt)))
                } else {
                    ty.default_value()
                }
            }
            other => other.default_value(),
        }
    }

    pub(crate) fn tick(&mut self) -> Result<(), RuntimeError> {
        self.steps = self.steps.saturating_add(1);
        if self.steps > self.limits.max_steps {
            return Err(RuntimeError::FuelExhausted {
                limit: self.limits.max_steps,
            });
        }
        Ok(())
    }

    pub(crate) fn check_string(&self, text: &str) -> Result<(), RuntimeError> {
        if text.len() > self.limits.max_string_bytes {
            return Err(RuntimeError::StringLimitExceeded {
                bytes: text.len(),
                limit: self.limits.max_string_bytes,
            });
        }
        Ok(())
    }

    pub(crate) fn check_string_value(&self, value: &Value) -> Result<(), RuntimeError> {
        if let Value::String(text) = value {
            self.check_string(text)?;
        }
        Ok(())
    }

    pub(crate) fn check_array_cells(&self, cells: usize) -> Result<(), RuntimeError> {
        if cells > self.limits.max_array_cells {
            return Err(RuntimeError::ArrayLimitExceeded {
                cells,
                limit: self.limits.max_array_cells,
            });
        }
        Ok(())
    }

    /// Runs a named procedure (optionally `Module.Proc`) with positional
    /// arguments passed by value, returning its result.
    ///
    /// # Errors
    ///
    /// Returns a typed [`RuntimeError`] for parse-free lookup failures,
    /// uncaught VBA errors, sandbox denials, capability gaps, or limits.
    pub fn run(&mut self, procedure: &str, args: &[Value]) -> Result<Value, RuntimeError> {
        self.limits.validate()?;
        self.steps = 0;
        self.call_depth = 0;
        self.stopped = false;
        self.err = ErrState::default();
        let (qualifier, name) = match procedure.split_once('.') {
            Some((module, name)) => (Some(module), name),
            None => (None, procedure),
        };
        let proc_index = self.program.find_run_procedure(qualifier, name)?;
        let prepared: Vec<PreparedArg> = args
            .iter()
            .map(|value| PreparedArg {
                name: None,
                value: Some(value.clone()),
                lvalue: None,
                span: Span::new(0, 0, 1, 1, 1, 1),
            })
            .collect();
        let result = self.invoke_procedure(proc_index, &prepared, None)?;
        if self.stopped {
            Ok(Value::Empty)
        } else {
            Ok(result)
        }
    }

    fn invoke_procedure(
        &mut self,
        proc_index: usize,
        prepared: &[PreparedArg],
        this_obj: Option<ObjectRef>,
    ) -> Result<Value, RuntimeError> {
        self.call_depth += 1;
        if self.call_depth > self.limits.max_call_depth {
            self.call_depth = self.call_depth.saturating_sub(1);
            return Err(RuntimeError::CallDepthExceeded {
                limit: self.limits.max_call_depth,
            });
        }
        let result = self.execute_procedure(proc_index, prepared, this_obj);
        self.call_depth = self.call_depth.saturating_sub(1);
        result
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn execute_procedure(
        &mut self,
        proc_index: usize,
        prepared: &[PreparedArg],
        this_obj: Option<ObjectRef>,
    ) -> Result<Value, RuntimeError> {
        let code =
            Rc::clone(self.program.procedures.get(proc_index).ok_or_else(|| {
                RuntimeError::vba_error(error_number::SUB_OR_FUNCTION_NOT_DEFINED)
            })?);
        let module_idx = code.module_idx;
        let mut frame = Frame {
            code: Rc::clone(&code),
            module_idx,
            this_obj,
            locals: BTreeMap::new(),
            local_types: BTreeMap::new(),
            fixed_arrays: BTreeSet::new(),
            consts: BTreeMap::new(),
            const_names: BTreeSet::new(),
            copy_out: Vec::new(),
            with_stack: Vec::new(),
            temps: vec![Value::Empty; code.temp_count],
            for_stack: Vec::new(),
            gosub_stack: Vec::new(),
            error_mode: ErrorMode::None,
            in_handler: false,
            last_error_pc: None,
        };

        // Constants.
        for (name, value) in &code.constants {
            frame.consts.insert(name.clone(), value.clone());
            frame.const_names.insert(name.clone());
        }

        // Local variable initialization.
        for local in &code.locals {
            let ty = if local.is_array {
                VbaType::Array(Box::new(local.ty.clone()))
            } else {
                local.ty.clone()
            };
            let value = if local.is_array {
                match &local.fixed_bounds {
                    Some(bounds) => {
                        let cells: usize = bounds.iter().map(ArrayDim::len).product();
                        self.check_array_cells(cells)?;
                        VbaArray::new(bounds.clone(), local.ty.clone())?.pipe_array()
                    }
                    None => VbaArray::unallocated(local.ty.clone()).pipe_array(),
                }
            } else {
                self.default_value_for_type(&local.ty)
            };
            let value = if local.is_static {
                let key = format!(
                    "{}:{}:{}",
                    self.program.modules[module_idx].name_lower, code.name_lower, local.name_lower
                );
                let cell = self
                    .static_locals
                    .entry(key)
                    .or_insert_with(|| Rc::new(RefCell::new(value)));
                Rc::clone(cell)
            } else {
                Rc::new(RefCell::new(value))
            };
            if local.is_array && local.fixed_bounds.is_some() {
                frame.fixed_arrays.insert(local.name_lower.clone());
            }
            frame.locals.insert(local.name_lower.clone(), value);
            frame.local_types.insert(local.name_lower.clone(), ty);
        }

        // Bind parameters.
        self.bind_parameters(&mut frame, prepared)?;

        // Ensure the return variable exists with the declared return type.
        if !frame.locals.contains_key(&code.name_lower) {
            let value = self.default_value_for_type(&code.return_type);
            frame
                .locals
                .insert(code.name_lower.clone(), Rc::new(RefCell::new(value)));
            frame
                .local_types
                .insert(code.name_lower.clone(), code.return_type.clone());
        }

        let mut pc: usize = 0;
        let mut outcome: Result<(), RuntimeError> = Ok(());
        loop {
            if self.stopped || pc >= code.ops.len() {
                break;
            }
            if let Err(error) = self.tick() {
                outcome = Err(error);
                break;
            }
            let op = &code.ops[pc];
            let step_result = self.execute_op(&mut frame, &code, pc, op);
            match step_result {
                Ok(OpOutcome::Next) => {
                    pc += 1;
                }
                Ok(OpOutcome::Jump(target)) => {
                    if target == usize::MAX {
                        break;
                    }
                    if target >= code.ops.len() {
                        break;
                    }
                    self.jump_to(&mut frame, &code, &mut pc, target);
                }
                Ok(OpOutcome::EndProgram) => {
                    self.stopped = true;
                    break;
                }
                Err(error) => {
                    if let Err(fatal) =
                        self.handle_runtime_error(&mut frame, &code, pc, error, &mut pc)
                    {
                        outcome = Err(fatal);
                        break;
                    }
                }
            }
        }
        outcome?;
        if self.stopped {
            return Ok(Value::Empty);
        }
        // Copy-out ByRef parameters.
        for (lvalue, cell) in &frame.copy_out {
            let value = cell.borrow().clone();
            lvalue.set(value)?;
        }
        // Return value.
        let result = if matches!(
            code.kind,
            ProcedureKind::Function | ProcedureKind::PropertyGet
        ) {
            let value = frame
                .locals
                .get(&code.name_lower)
                .map_or(Value::Empty, |cell| cell.borrow().clone());
            if matches!(code.return_type, VbaType::Variant) {
                value
            } else {
                value.coerce_to(&code.return_type)?
            }
        } else {
            Value::Empty
        };
        self.check_string_value(&result)?;
        Ok(result)
    }

    fn bind_parameters(
        &mut self,
        frame: &mut Frame,
        prepared: &[PreparedArg],
    ) -> Result<(), RuntimeError> {
        let code = Rc::clone(&frame.code);
        let param_count = code.params.len();
        // Map supplied positional/named args to parameter slots.
        let mut assigned: Vec<Option<&PreparedArg>> = vec![None; param_count];
        let mut next_positional = 0usize;
        let mut param_array_args: Vec<&PreparedArg> = Vec::new();
        for arg in prepared {
            if let Some(name) = &arg.name {
                let lower = name.to_ascii_lowercase();
                let Some(index) = code
                    .params
                    .iter()
                    .position(|param| param.name_lower == lower)
                else {
                    return Err(RuntimeError::vba_error(
                        error_number::NAMED_ARGUMENT_NOT_FOUND,
                    ));
                };
                if code.params[index].param_array {
                    param_array_args.push(arg);
                    continue;
                }
                if assigned[index].is_some() {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        format!("argument '{name}' supplied more than once"),
                    ));
                }
                assigned[index] = Some(arg);
            } else {
                // Positional: advance to next unassigned non-paramarray slot.
                while next_positional < param_count
                    && (assigned[next_positional].is_some()
                        || code.params[next_positional].param_array)
                {
                    if code.params[next_positional].param_array {
                        break;
                    }
                    next_positional += 1;
                }
                if next_positional >= param_count {
                    if let Some(param) = code.params.last()
                        && param.param_array
                    {
                        param_array_args.push(arg);
                        continue;
                    }
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                if code.params[next_positional].param_array {
                    param_array_args.push(arg);
                } else {
                    assigned[next_positional] = Some(arg);
                    next_positional += 1;
                }
            }
        }
        let mut param_array_collected: Vec<Value> = Vec::new();
        for arg in param_array_args {
            let value = match &arg.value {
                Some(value) => value.clone(),
                None => Value::Empty,
            };
            param_array_collected.push(value);
        }
        for (index, param) in code.params.iter().enumerate() {
            if param.param_array {
                let elements = std::mem::take(&mut param_array_collected);
                let cells = elements.len();
                self.check_array_cells(cells)?;
                let value = Value::Array(Rc::new(RefCell::new(VbaArray::from_elements(
                    elements,
                    VbaType::Variant,
                ))));
                frame
                    .locals
                    .insert(param.name_lower.clone(), Rc::new(RefCell::new(value)));
                frame.local_types.insert(
                    param.name_lower.clone(),
                    VbaType::Array(Box::new(VbaType::Variant)),
                );
                continue;
            }
            let supplied = assigned[index];
            let cell = if let Some(arg) = supplied {
                match arg.value.as_ref() {
                    Some(value) => value.clone(),
                    None => Value::Missing,
                }
            } else if param.optional {
                match &param.default {
                    Some(default) => default.clone(),
                    None => {
                        if matches!(param.ty, VbaType::Variant) {
                            Value::Missing
                        } else {
                            self.default_value_for_type(&param.ty)
                        }
                    }
                }
            } else {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    format!("argument '{}' is not optional", param.name),
                ));
            };
            let is_omitted = supplied.is_some_and(|arg| arg.value.is_none())
                || (supplied.is_none() && param.optional);
            let cell = if !is_omitted
                && param.pass_mode == PassMode::ByRef
                && let Some(arg) = supplied
                && let Some(lvalue) = &arg.lvalue
            {
                if param.is_array || matches!(param.ty, VbaType::Variant) {
                    if let Some(cell) = lvalue.cell() {
                        // Coerce initial value for typed arrays only when the
                        // cell is empty; Typed scalar uses copy-out below.
                        frame
                            .locals
                            .insert(param.name_lower.clone(), Rc::clone(&cell));
                        frame.local_types.insert(
                            param.name_lower.clone(),
                            if param.is_array {
                                VbaType::Array(Box::new(param.ty.clone()))
                            } else {
                                param.ty.clone()
                            },
                        );
                        continue;
                    }
                    if param.is_array {
                        let converted = cell.clone();
                        let temp = Rc::new(RefCell::new(converted));
                        frame.copy_out.push((lvalue.clone(), Rc::clone(&temp)));
                        frame.locals.insert(param.name_lower.clone(), temp);
                        frame.local_types.insert(
                            param.name_lower.clone(),
                            VbaType::Array(Box::new(param.ty.clone())),
                        );
                        continue;
                    }
                }
                let converted = convert_for_slot(cell.clone(), &param.ty)?;
                let temp = Rc::new(RefCell::new(converted));
                frame.copy_out.push((lvalue.clone(), Rc::clone(&temp)));
                temp
            } else {
                let converted = if param.is_array {
                    match cell {
                        Value::Array(_) | Value::Empty => cell,
                        other => other.coerce_to(&param.ty)?,
                    }
                } else {
                    convert_for_slot(cell, &param.ty)?
                };
                Rc::new(RefCell::new(converted))
            };
            frame.locals.insert(param.name_lower.clone(), cell);
            frame.local_types.insert(
                param.name_lower.clone(),
                if param.is_array {
                    VbaType::Array(Box::new(param.ty.clone()))
                } else {
                    param.ty.clone()
                },
            );
        }
        Ok(())
    }

    fn jump_to(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        pc: &mut usize,
        target: usize,
    ) {
        *pc = target;
        let with_depth = code.with_depths.get(target).copied().unwrap_or(0) as usize;
        if frame.with_stack.len() > with_depth {
            frame.with_stack.truncate(with_depth);
        }
        let for_depth = code.for_depths.get(target).copied().unwrap_or(0) as usize;
        if frame.for_stack.len() > for_depth {
            frame.for_stack.truncate(for_depth);
        }
    }

    fn handle_runtime_error(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        pc: usize,
        error: RuntimeError,
        new_pc: &mut usize,
    ) -> Result<(), RuntimeError> {
        let RuntimeError::Vba {
            number,
            description,
            source,
        } = &error
        else {
            return Err(error);
        };
        // Record Err state for any VBA error, even if unhandled, so callers
        // can inspect it after a failed run.
        let source_text = source
            .clone()
            .unwrap_or_else(|| format!("{}.{}", code.source_module_name, code.name));
        self.err = ErrState {
            number: *number,
            description: description.clone(),
            source: source_text,
            help_file: String::new(),
            help_context: 0,
            last_dll_error: 0,
            line: code.op_lines.get(pc).copied().unwrap_or(0),
        };
        if frame.in_handler {
            return Err(error);
        }
        match &frame.error_mode {
            ErrorMode::None => Err(error),
            ErrorMode::ResumeNext => {
                frame.last_error_pc = Some(pc);
                *new_pc = pc + 1;
                Ok(())
            }
            ErrorMode::GoTo(target) => {
                let key = target.key();
                let Some(&target_pc) = code.labels.get(&key) else {
                    return Err(RuntimeError::vba(
                        error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                        format!("label '{key}' is not defined"),
                    ));
                };
                frame.last_error_pc = Some(pc);
                frame.in_handler = true;
                self.jump_to(frame, code, new_pc, target_pc);
                Ok(())
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn execute_op(
        &mut self,
        frame: &mut Frame,
        code: &CompiledProcedure,
        pc: usize,
        op: &Op,
    ) -> Result<OpOutcome, RuntimeError> {
        match op {
            Op::Nop => Ok(OpOutcome::Next),
            Op::Assign {
                target,
                value,
                set,
                span,
            } => {
                let _ = span;
                let value = self.eval_expr(frame, value)?;
                self.assign_target(frame, target, value, *set)?;
                Ok(OpOutcome::Next)
            }
            Op::CallStmt { expr, span } => {
                self.execute_call_statement(frame, expr, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::Jump { target } => Ok(OpOutcome::Jump(*target)),
            Op::JumpIfFalse { cond, target, .. } => {
                let value = self.eval_expr(frame, cond)?;
                let flag = value.to_bool()?;
                if flag {
                    Ok(OpOutcome::Next)
                } else {
                    Ok(OpOutcome::Jump(*target))
                }
            }
            Op::JumpIfTrue { cond, target, .. } => {
                let value = self.eval_expr(frame, cond)?;
                let flag = value.to_bool()?;
                if flag {
                    Ok(OpOutcome::Jump(*target))
                } else {
                    Ok(OpOutcome::Next)
                }
            }
            Op::SetTemp { slot, value } => {
                let value = self.eval_expr(frame, value)?;
                if let Some(temp) = frame.temps.get_mut(*slot) {
                    *temp = value;
                }
                Ok(OpOutcome::Next)
            }
            Op::ForInit {
                variable,
                start,
                end,
                step,
                span,
            } => {
                let start_value = self.eval_expr(frame, start)?;
                let end_value = self.eval_expr(frame, end)?;
                let step_value = match step {
                    Some(expr) => self.eval_expr(frame, expr)?,
                    None => Value::Integer(1),
                };
                let variable_lower = variable.to_ascii_lowercase();
                let cell = self.resolve_variable_cell(frame, variable, None, true)?;
                let ty = frame
                    .local_types
                    .get(&variable_lower)
                    .cloned()
                    .unwrap_or(VbaType::Variant);
                let start_converted = convert_for_slot(start_value, &ty)?;
                *cell.borrow_mut() = start_converted;
                let end_value = if matches!(ty, VbaType::Variant) {
                    end_value
                } else {
                    convert_for_slot(end_value, &ty)?
                };
                let step_value = if matches!(ty, VbaType::Variant) {
                    step_value
                } else {
                    convert_for_slot(step_value, &ty)?
                };
                frame.for_stack.push(LoopState::For {
                    variable: variable_lower,
                    end: end_value,
                    step: step_value,
                });
                let _ = span;
                Ok(OpOutcome::Next)
            }
            Op::ForTest { exit_target, .. } => {
                let Some(state) = frame.for_stack.last() else {
                    return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
                };
                let LoopState::For {
                    variable,
                    end,
                    step,
                } = state
                else {
                    return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
                };
                let variable = variable.clone();
                let end = end.clone();
                let step = step.clone();
                let cell = self.resolve_variable_cell(frame, &variable, None, true)?;
                let current = cell.borrow().clone();
                let step_zero = step.to_f64().is_ok_and(|v| v == 0.0);
                let gt =
                    current.binary(&crate::ast::BinaryOp::Gt, &end, self.compare_mode(frame))?;
                let lt =
                    current.binary(&crate::ast::BinaryOp::Lt, &end, self.compare_mode(frame))?;
                let step_negative = step.to_f64().is_ok_and(|v| v < 0.0);
                let finished = if step_zero {
                    false
                } else if step_negative {
                    matches!(lt, Value::Bool(true))
                } else {
                    matches!(gt, Value::Bool(true))
                };
                if finished {
                    Ok(OpOutcome::Jump(*exit_target))
                } else {
                    Ok(OpOutcome::Next)
                }
            }
            Op::ForNext { test_target, .. } => {
                let Some(LoopState::For { variable, step, .. }) = frame.for_stack.last() else {
                    return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
                };
                let variable = variable.clone();
                let step = step.clone();
                let cell = self.resolve_variable_cell(frame, &variable, None, false)?;
                let current = cell.borrow().clone();
                let next =
                    current.binary(&crate::ast::BinaryOp::Add, &step, self.compare_mode(frame))?;
                let ty = frame
                    .local_types
                    .get(&variable)
                    .cloned()
                    .unwrap_or(VbaType::Variant);
                let converted = convert_for_slot(next, &ty)?;
                *cell.borrow_mut() = converted;
                Ok(OpOutcome::Jump(*test_target))
            }
            Op::ForEachInit {
                variable,
                collection,
                span,
            } => {
                let value = self.eval_expr(frame, collection)?;
                let items = self.collect_iterable(&value)?;
                let variable_lower = variable.to_ascii_lowercase();
                let _ = span;
                frame.for_stack.push(LoopState::ForEach {
                    variable: variable_lower,
                    items,
                    index: 0,
                });
                Ok(OpOutcome::Next)
            }
            Op::ForEachTest { exit_target, .. } => {
                let Some(LoopState::ForEach {
                    variable,
                    items,
                    index,
                }) = frame.for_stack.last()
                else {
                    return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
                };
                if *index >= items.len() {
                    return Ok(OpOutcome::Jump(*exit_target));
                }
                let variable = variable.clone();
                let item = items[*index].clone();
                let cell = self.resolve_variable_cell(frame, &variable, None, true)?;
                let ty = frame
                    .local_types
                    .get(&variable)
                    .cloned()
                    .unwrap_or(VbaType::Variant);
                *cell.borrow_mut() = convert_for_slot(item, &ty)?;
                Ok(OpOutcome::Next)
            }
            Op::ForEachNext { test_target, .. } => {
                let Some(LoopState::ForEach { index, .. }) = frame.for_stack.last_mut() else {
                    return Err(RuntimeError::vba_error(error_number::FOR_NOT_INITIALIZED));
                };
                *index += 1;
                Ok(OpOutcome::Jump(*test_target))
            }
            Op::WithPush { expr, .. } => {
                let value = self.eval_expr(frame, expr)?;
                if matches!(value, Value::Object(None)) {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET));
                }
                frame.with_stack.push(value);
                Ok(OpOutcome::Next)
            }
            Op::WithPop => {
                frame.with_stack.pop();
                Ok(OpOutcome::Next)
            }
            Op::GoSub { target } => {
                frame.gosub_stack.push(pc + 1);
                Ok(OpOutcome::Jump(*target))
            }
            Op::ReturnFromGoSub { .. } => {
                let Some(return_pc) = frame.gosub_stack.pop() else {
                    return Err(RuntimeError::vba_error(error_number::RETURN_WITHOUT_GOSUB));
                };
                Ok(OpOutcome::Jump(return_pc))
            }
            Op::ReDim {
                preserve,
                decls,
                base,
                span,
            } => {
                self.execute_redim(frame, *preserve, decls, *base, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::Erase { targets, span } => {
                self.execute_erase(frame, targets, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::OnError { action, .. } => {
                match action {
                    OnErrorAction::ResumeNext => frame.error_mode = ErrorMode::ResumeNext,
                    OnErrorAction::GoToZero => frame.error_mode = ErrorMode::None,
                    OnErrorAction::GoTo(target) => {
                        frame.error_mode = ErrorMode::GoTo(target.clone());
                    }
                    OnErrorAction::GoToMinusOne => {
                        frame.in_handler = false;
                        frame.last_error_pc = None;
                        self.err = ErrState::default();
                    }
                }
                Ok(OpOutcome::Next)
            }
            Op::Resume { kind, span } => {
                let Some(last_pc) = frame.last_error_pc else {
                    return Err(RuntimeError::vba_error(error_number::RESUME_WITHOUT_ERROR));
                };
                let target = match kind {
                    ResumeKind::Retry => last_pc,
                    ResumeKind::Next => last_pc + 1,
                    ResumeKind::Label(target) => match code.labels.get(&target.key()).copied() {
                        Some(pc) => pc,
                        None => {
                            return Err(RuntimeError::vba(
                                error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                                format!("label '{}' is not defined", target.key()),
                            ));
                        }
                    },
                };
                frame.in_handler = false;
                frame.last_error_pc = None;
                self.err = ErrState::default();
                let _ = span;
                Ok(OpOutcome::Jump(target))
            }
            Op::RaiseError { number, span } => {
                let value = self.eval_expr(frame, number)?;
                let number =
                    value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                let _ = span;
                if number == 0 {
                    self.err = ErrState::default();
                    return Ok(OpOutcome::Next);
                }
                Err(RuntimeError::vba_error(number))
            }
            Op::File { statement, span } => {
                self.execute_file_statement(frame, statement, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::RaiseEvent { name, args, span } => {
                self.raise_custom_event(frame, name, args, *span)?;
                Ok(OpOutcome::Next)
            }
            Op::Unsupported {
                operation,
                detail,
                span,
            } => {
                let _ = span;
                let code = match operation.as_str() {
                    "open" | "close" | "print" | "write" | "input" | "line" | "kill" | "mkdir"
                    | "rmdir" | "chdir" | "chdrive" | "filecopy" | "name" | "seek" | "lock"
                    | "unlock" | "reset" => "vba.capability.file_unavailable",
                    _ => "vba.runtime.unsupported_feature",
                };
                Err(RuntimeError::Unsupported {
                    code,
                    feature: operation.clone(),
                    detail: detail.clone(),
                })
            }
            Op::InvalidLabel { target, .. } => Err(RuntimeError::vba(
                error_number::SUB_OR_FUNCTION_NOT_DEFINED,
                format!("label '{target}' is not defined"),
            )),
            Op::EndProgram => Ok(OpOutcome::EndProgram),
        }
    }
}

enum OpOutcome {
    Next,
    Jump(usize),
    EndProgram,
}

trait PipeArray {
    fn pipe_array(self) -> Value;
}

impl PipeArray for VbaArray {
    fn pipe_array(self) -> Value {
        Value::Array(Rc::new(RefCell::new(self)))
    }
}

impl Interpreter {
    fn compare_mode(&self, frame: &Frame) -> OptionCompare {
        self.program.modules[frame.module_idx].options.compare
    }

    fn raise_custom_event(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<(), RuntimeError> {
        let _ = span;
        let lower = name.to_ascii_lowercase();
        let declared = self.program.parsed[frame.module_idx]
            .module
            .declarations
            .iter()
            .any(|decl| {
                matches!(decl, ModuleDecl::Event(event) if event.name.eq_ignore_ascii_case(&lower))
            });
        if !declared {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("RaiseEvent: event '{name}' is not declared in this module"),
            ));
        }
        let Some(ObjectRef::Class(object_id)) = frame.this_obj.clone() else {
            return Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "RaiseEvent is only valid inside a class module instance",
            ));
        };
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            match &arg.value {
                Some(expr) => values.push(self.eval_expr(frame, expr)?),
                None => values.push(Value::Missing),
            }
        }
        if self.event_depth >= self.event_limits.max_depth {
            return Err(RuntimeError::Unsupported {
                code: "vba.events.depth_limit",
                feature: format!("RaiseEvent {name}"),
                detail: format!(
                    "event nesting depth {} reached limit {}",
                    self.event_depth, self.event_limits.max_depth
                ),
            });
        }
        let mut targets = Vec::new();
        for sink in self
            .event_sinks
            .iter()
            .filter(|sink| sink.object_id == object_id)
        {
            let handler = format!("{}_{}", sink.variable_lower, lower);
            let proc_index = self
                .program
                .modules
                .get(sink.owner_module)
                .and_then(|module| module.methods.get(&handler))
                .and_then(|group| {
                    group
                        .sub_indices
                        .first()
                        .or_else(|| group.function_indices.first())
                        .copied()
                });
            if let Some(proc_index) = proc_index {
                self.event_limits.check_handlers(targets.len() + 1)?;
                targets.push((proc_index, sink.owner_instance));
            }
        }
        self.event_depth += 1;
        let result = targets.into_iter().try_for_each(|(proc_index, owner)| {
            self.invoke_bound_event(proc_index, &values, owner)
                .map(|_| ())
        });
        self.event_depth = self.event_depth.saturating_sub(1);
        result
    }

    fn update_event_sink_for_variable(
        &mut self,
        owner_instance: Option<usize>,
        module_idx: usize,
        variable_lower: &str,
        value: &Value,
    ) {
        let is_with_events = self.program.modules.get(module_idx).is_some_and(|module| {
            module
                .globals
                .iter()
                .any(|global| global.name_lower == variable_lower && global.is_with_events)
        });
        if !is_with_events {
            return;
        }
        self.event_sinks.retain(|sink| {
            !(sink.owner_module == module_idx
                && sink.owner_instance == owner_instance
                && sink.variable_lower == variable_lower)
        });
        if let Value::Object(Some(ObjectRef::Class(object_id))) = value {
            self.event_sinks.push(EventSink {
                owner_module: module_idx,
                owner_instance,
                variable_lower: variable_lower.to_string(),
                object_id: *object_id,
            });
        }
    }

    fn find_variable_cell(&self, frame: &Frame, name_lower: &str) -> Option<Rc<RefCell<Value>>> {
        if let Some(cell) = frame.locals.get(name_lower) {
            return Some(Rc::clone(cell));
        }
        if let Some(ObjectRef::Class(id)) = &frame.this_obj
            && let Some(ObjectSlot::Class(instance)) = self.objects.get(*id)
            && let Some(cell) = instance.fields.get(name_lower)
        {
            return Some(Rc::clone(cell));
        }
        if let Some(cell) = self
            .module_state
            .get(frame.module_idx)
            .and_then(|state| state.vars.get(name_lower))
        {
            return Some(Rc::clone(cell));
        }
        // Public/Friend globals in other non-class modules.
        for (module_idx, module) in self.program.modules.iter().enumerate() {
            if module_idx == frame.module_idx || module.kind == ModuleKind::Class {
                continue;
            }
            if let Some(global) = module
                .globals
                .iter()
                .find(|global| global.name_lower == *name_lower)
            {
                if global.visibility == Visibility::Private {
                    continue;
                }
                if let Some(cell) = self
                    .module_state
                    .get(module_idx)
                    .and_then(|state| state.vars.get(name_lower))
                {
                    return Some(Rc::clone(cell));
                }
            }
        }
        None
    }

    fn variable_type(&self, frame: &Frame, name_lower: &str) -> VbaType {
        if let Some(ty) = frame.local_types.get(name_lower) {
            return ty.clone();
        }
        if let Some(ObjectRef::Class(id)) = &frame.this_obj
            && let Some(ObjectSlot::Class(instance)) = self.objects.get(*id)
            && let Some(ty) = instance.field_types.get(name_lower)
        {
            return ty.clone();
        }
        if let Some(ty) = module_global_type(&self.program.modules[frame.module_idx], name_lower) {
            return ty;
        }
        for (module_idx, module) in self.program.modules.iter().enumerate() {
            if module_idx == frame.module_idx || module.kind == ModuleKind::Class {
                continue;
            }
            if let Some(global) = module
                .globals
                .iter()
                .find(|global| global.name_lower == *name_lower)
                && global.visibility != Visibility::Private
            {
                return if global.is_array {
                    VbaType::Array(Box::new(global.ty.clone()))
                } else {
                    global.ty.clone()
                };
            }
        }
        VbaType::Variant
    }

    fn resolve_variable_cell(
        &self,
        frame: &mut Frame,
        name: &str,
        suffix: Option<char>,
        create_if_implicit: bool,
    ) -> Result<Rc<RefCell<Value>>, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if self.is_constant_name(frame, &lower) {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("cannot assign to constant '{name}'"),
            ));
        }
        if let Some(cell) = self.find_variable_cell(frame, &lower) {
            return Ok(cell);
        }
        let module = &self.program.modules[frame.module_idx];
        if !create_if_implicit || module.options.explicit {
            return Err(RuntimeError::UndefinedName { name: name.into() });
        }
        let ty = suffix
            .and_then(VbaType::from_suffix)
            .or_else(|| module.default_types.get(&lower.chars().next()?).cloned())
            .unwrap_or(VbaType::Variant);
        let cell = Rc::new(RefCell::new(ty.default_value()));
        frame.locals.insert(lower.clone(), Rc::clone(&cell));
        frame.local_types.insert(lower, ty);
        Ok(cell)
    }

    fn is_constant_name(&self, frame: &Frame, lower: &str) -> bool {
        if frame.const_names.contains(lower) {
            return true;
        }
        if self.program.modules[frame.module_idx]
            .constants
            .contains_key(lower)
        {
            return true;
        }
        self.program.modules[frame.module_idx]
            .enum_members
            .contains_key(lower)
    }

    fn module_qualifier(&self, frame: &Frame, expr: &Expr) -> Option<usize> {
        let ExprKind::Name { name, .. } = &expr.kind else {
            return None;
        };
        let lower = name.to_ascii_lowercase();
        if self.model.form(&lower).is_some() {
            return None;
        }
        if frame.locals.contains_key(&lower)
            || frame.const_names.contains(&lower)
            || self.find_variable_cell(frame, &lower).is_some()
            || self.is_constant_name(frame, &lower)
            || crate::stdlib::is_builtin_name(&lower)
            || crate::stdlib::intrinsic_constant(&lower).is_some()
        {
            return None;
        }
        self.program.module_index(name)
    }

    // Instantiate on read, never on a Set target. Setting Nothing re-arms the declaration.
    fn read_binding(
        &mut self,
        frame: &Frame,
        cell: &Rc<RefCell<Value>>,
        lower: &str,
        owner: Option<usize>,
    ) -> Result<Value, RuntimeError> {
        let current = cell.borrow().clone();
        if !matches!(current, Value::Object(None)) {
            return Ok(current);
        }
        let class = if owner.is_none() && frame.locals.contains_key(lower) {
            frame
                .code
                .locals
                .iter()
                .find(|var| var.name_lower == lower)
                .and_then(|var| var.auto_new.clone())
        } else {
            let module = owner
                .or_else(|| {
                    self.module_state.iter().position(|state| {
                        state.vars.get(lower).is_some_and(|c| Rc::ptr_eq(c, cell))
                    })
                })
                .unwrap_or(frame.module_idx);
            self.program.modules[module]
                .globals
                .iter()
                .find(|var| var.name_lower == lower)
                .and_then(|var| var.auto_new.clone())
        };
        let Some(class) = class else {
            return Ok(current);
        };
        let instance = self.eval_new(frame, &class)?;
        *cell.borrow_mut() = instance.clone();
        Ok(instance)
    }

    fn resolve_name_value(
        &mut self,
        frame: &mut Frame,
        name: &str,
        suffix: Option<char>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if let Some(cell) = self.find_variable_cell(frame, &lower) {
            return self.read_binding(frame, &cell, &lower, None);
        }
        if let Some(value) = frame.consts.get(&lower) {
            return Ok(value.clone());
        }
        if let Some((value, _)) = self.program.modules[frame.module_idx].constants.get(&lower) {
            return Ok(value.clone());
        }
        if let Some(value) = self.program.modules[frame.module_idx]
            .enum_members
            .get(&lower)
        {
            return Ok(Value::Long(*value as i32));
        }
        for (module_idx, module) in self.program.modules.iter().enumerate() {
            if module_idx == frame.module_idx {
                continue;
            }
            if let Some((value, visibility)) = module.constants.get(&lower)
                && *visibility != Visibility::Private
            {
                return Ok(value.clone());
            }
            if let Some(value) = module.enum_members.get(&lower) {
                return Ok(Value::Long(*value as i32));
            }
            if module.kind != ModuleKind::Class
                && let Some(global) = module
                    .globals
                    .iter()
                    .find(|global| global.name_lower == lower)
                && global.visibility != Visibility::Private
                && let Some(cell) = self
                    .module_state
                    .get(module_idx)
                    .and_then(|state| state.vars.get(&lower))
            {
                return Ok(cell.borrow().clone());
            }
        }
        if let Some(value) = crate::stdlib::intrinsic_constant(&lower) {
            return Ok(value);
        }
        if lower == "err" {
            return Ok(Value::Object(Some(ObjectRef::Err)));
        }
        if self.model.form(&lower).is_some()
            && let Some(value) = self.allocate_builtin_object(&lower)
        {
            return Ok(value);
        }
        if self.model.is_enabled()
            && let Some(sheet) = self.model.resolve_sheet(name)
        {
            let index = self
                .model
                .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        if denied_builtin(&lower).is_some() {
            let (code, description) = denied_builtin(&lower).expect("checked");
            return Err(RuntimeError::Denied {
                code,
                construct: name.to_string(),
                detail: format!("{description} is blocked by the VBA sandbox"),
            });
        }
        // Zero-argument user procedure in scope.
        if let Some(proc_index) = self.find_unqualified_procedure(frame, &lower, false)? {
            let proc = self.program.procedures[proc_index].clone();
            if proc.kind == ProcedureKind::Function || proc.kind == ProcedureKind::PropertyGet {
                return self.invoke_procedure(proc_index, &[], None);
            }
        }
        if crate::stdlib::is_builtin_function(&lower) {
            return self.dispatch_builtin(frame, name, &lower, Vec::new(), span);
        }
        if let Some((proc_index, this_obj)) = self.find_class_own_member_procedure(frame, &lower) {
            let proc = self.program.procedures[proc_index].clone();
            if matches!(
                proc.kind,
                ProcedureKind::Function | ProcedureKind::PropertyGet
            ) {
                return self.invoke_procedure(proc_index, &[], this_obj);
            }
        }
        if crate::symbols::is_host_placeholder(&lower) {
            if let Some(value) = self.allocate_builtin_object(&lower) {
                return Ok(value);
            }
            return Ok(Value::Object(Some(ObjectRef::Host(name.to_string()))));
        }
        if self.program.modules[frame.module_idx].options.explicit {
            return Err(RuntimeError::UndefinedName {
                name: name.to_string(),
            });
        }
        let cell = self.resolve_variable_cell(frame, &lower, suffix, true)?;
        Ok(cell.borrow().clone())
    }

    pub(crate) fn allocate_builtin_object(&mut self, lower: &str) -> Option<Value> {
        use crate::object_model::{CollectionKind, HostObject};
        if !self.model.is_enabled() {
            return None;
        }
        let object = match lower {
            "application" => HostObject::Application,
            "activeworkbook" | "thisworkbook" => HostObject::Workbook,
            "activechart" => return Some(self.model.active_chart()),
            "activesheet" => {
                let sheet = self.model.active_sheet_name();
                HostObject::Worksheet { name: sheet }
            }
            "workbooks" => HostObject::Collection {
                kind: CollectionKind::Workbooks,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "worksheets" => HostObject::Collection {
                kind: CollectionKind::Worksheets,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "sheets" => HostObject::Collection {
                kind: CollectionKind::Sheets,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "names" => HostObject::Collection {
                kind: CollectionKind::Names,
                sheet: None,
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            },
            "worksheetfunction" => HostObject::WorksheetFunction,
            _ => {
                if let Some(definition) = self.model.form(lower) {
                    HostObject::Form {
                        name: definition.name.clone(),
                    }
                } else {
                    let module = self.program.modules.iter().find(|module| {
                        module.kind == ModuleKind::Form && module.name_lower == lower
                    })?;
                    HostObject::Form {
                        name: module.name.clone(),
                    }
                }
            }
        };
        let index = self.model.alloc(object);
        Some(Value::Object(Some(ObjectRef::HostObject(index))))
    }

    fn find_unqualified_procedure(
        &self,
        frame: &Frame,
        lower: &str,
        allow_sub: bool,
    ) -> Result<Option<usize>, RuntimeError> {
        let current_idx = frame.module_idx;
        let module = &self.program.modules[current_idx];
        if let Some(group) = module.methods.get(lower) {
            if let Some(index) = select_procedure_from_group(group, allow_sub) {
                return Ok(Some(index));
            }
            if group.any().is_some() {
                return Ok(None);
            }
        }
        let mut matches = Vec::new();
        for (module_idx, other) in self.program.modules.iter().enumerate() {
            if module_idx == current_idx || other.kind == ModuleKind::Class {
                continue;
            }
            if let Some(group) = other.methods.get(lower)
                && let Some(index) = select_procedure_from_group(group, allow_sub)
                && self.program.procedures[index].visibility != Visibility::Private
            {
                matches.push(index);
            }
        }
        if matches.len() > 1 {
            let proc = self.program.procedures[matches[0]].clone();
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("procedure '{}' is ambiguous across modules", proc.name),
            ));
        }
        Ok(matches.first().copied())
    }

    fn find_class_own_member_procedure(
        &self,
        frame: &Frame,
        lower: &str,
    ) -> Option<(usize, Option<ObjectRef>)> {
        let this_obj = frame.this_obj.clone()?;
        let ObjectRef::Class(id) = &this_obj else {
            return None;
        };
        let Some(ObjectSlot::Class(instance)) = self.objects.get(*id) else {
            return None;
        };
        let module = &self.program.modules[instance.module_idx];
        let group = module.methods.get(lower)?;
        let index = group
            .function()
            .or_else(|| group.sub())
            .or_else(|| group.getter())?;
        Some((index, Some(this_obj)))
    }

    fn execute_call_statement(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
        span: Span,
    ) -> Result<(), RuntimeError> {
        match &expr.kind {
            ExprKind::Call { callee, args } => {
                self.eval_call(frame, callee, args, expr.span, true)?;
                Ok(())
            }
            ExprKind::Name { name, suffix } => {
                let lower = name.to_ascii_lowercase();
                if let Some((code, description)) = denied_builtin(&lower) {
                    return Err(RuntimeError::Denied {
                        code,
                        construct: name.clone(),
                        detail: format!("{description} is blocked by the VBA sandbox"),
                    });
                }
                if let Some(cell) = self.find_variable_cell(frame, &lower) {
                    let _ = cell;
                    // Bare variable expression statement: evaluate for side
                    // effects and discard.
                    let _ = self.resolve_name_value(frame, name, *suffix, span)?;
                    return Ok(());
                }
                if self
                    .program
                    .procedures
                    .iter()
                    .any(|proc| proc.kind != ProcedureKind::Function && false)
                {
                    let _ = suffix;
                }
                if let Some(proc_index) = self.find_unqualified_procedure(frame, &lower, true)? {
                    self.invoke_procedure(proc_index, &[], None)?;
                    return Ok(());
                }
                if let Some((proc_index, this_obj)) =
                    self.find_class_own_member_procedure(frame, &lower)
                {
                    self.invoke_procedure(proc_index, &[], this_obj)?;
                    return Ok(());
                }
                if crate::stdlib::is_builtin_function(&lower) {
                    let _ = self.dispatch_builtin(frame, name, &lower, Vec::new(), span)?;
                    return Ok(());
                }
                if self.find_declared_procedure(&lower).is_some() {
                    return Err(RuntimeError::Denied {
                        code: "vba.sandbox.declare_blocked",
                        construct: name.clone(),
                        detail: "external Declare call is blocked in the sandbox".to_string(),
                    });
                }
                if crate::symbols::is_host_placeholder(&lower) {
                    return Err(RuntimeError::Unsupported {
                        code: "vba.runtime.unsupported_host_object",
                        feature: name.clone(),
                        detail: "host/application object model is not implemented in this slice"
                            .to_string(),
                    });
                }
                if self.program.modules[frame.module_idx].options.explicit {
                    return Err(RuntimeError::UndefinedName { name: name.clone() });
                }
                Ok(())
            }
            ExprKind::Member { object, name, bang } => {
                self.eval_member_call(frame, object, name, *bang, &[], expr.span, true)?;
                Ok(())
            }
            ExprKind::WithMember { name, bang } => {
                let with_value = frame
                    .with_stack
                    .last()
                    .cloned()
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                self.eval_value_member_call(frame, &with_value, name, *bang, &[], expr.span, true)?;
                Ok(())
            }
            _ => {
                let _ = self.eval_expr(frame, expr)?;
                Ok(())
            }
        }
    }

    pub(crate) fn eval_expr(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
    ) -> Result<Value, RuntimeError> {
        self.tick()?;
        let value =
            match &expr.kind {
                ExprKind::Literal(literal) => match literal {
                    Literal::Number(number) => number_literal_to_value(number)?,
                    Literal::String(text) => Value::String(text.clone()),
                    Literal::DateLiteral(text) => {
                        let serial = datetime::parse_date_text(text).ok_or_else(|| {
                            RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                format!("invalid date literal '#{text}#'"),
                            )
                        })?;
                        Value::Date(serial)
                    }
                    Literal::Bool(value) => Value::Bool(*value),
                    Literal::Empty => Value::Empty,
                    Literal::Null => Value::Null,
                    Literal::Nothing => Value::Object(None),
                },
                ExprKind::Name { name, suffix } => {
                    self.resolve_name_value(frame, name, *suffix, expr.span)?
                }
                ExprKind::Me => match &frame.this_obj {
                    Some(object) => Value::Object(Some(object.clone())),
                    None => {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_REQUIRED,
                            "Me is only valid inside a class module",
                        ));
                    }
                },
                ExprKind::Member { object, name, bang } => {
                    if let Some(module_idx) = self.module_qualifier(frame, object) {
                        match self.read_module_member(frame, module_idx, name, expr.span) {
                            Ok(value) => value,
                            Err(error) => {
                                if let Some(sheet) = self.sheet_for_module(module_idx) {
                                    let worksheet = self.model.alloc(
                                        crate::object_model::HostObject::Worksheet { name: sheet },
                                    );
                                    let call_args = Vec::new();
                                    self.call_host_object_method(worksheet, Some(name), &call_args)?
                                } else {
                                    return Err(error);
                                }
                            }
                        }
                    } else {
                        let base = self.eval_expr(frame, object)?;
                        match self.get_member_value(frame, &base, name, *bang) {
                            Ok(value) => value,
                            Err(error) => {
                                if let Value::Object(Some(ObjectRef::HostObject(id))) = &base
                                    && matches!(
                                        &error,
                                        RuntimeError::Unsupported { code, .. }
                                            if *code == "vba.object.unsupported_member"
                                            || *code == "vba.object.r1c1_unsupported"
                                    )
                                {
                                    let call_args = Vec::new();
                                    self.call_host_object_method(*id, Some(name), &call_args)?
                                } else {
                                    return Err(error);
                                }
                            }
                        }
                    }
                }
                ExprKind::WithMember { name, bang } => {
                    let with_value = frame
                        .with_stack
                        .last()
                        .cloned()
                        .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                    self.get_member_value(frame, &with_value, name, *bang)?
                }
                ExprKind::Call { callee, args } => {
                    self.eval_call(frame, callee, args, expr.span, false)?
                }
                ExprKind::New { class_name } => self.eval_new(frame, class_name)?,
                ExprKind::Paren(inner) => self.eval_expr(frame, inner)?,
                ExprKind::Missing => Value::Missing,
                ExprKind::Unary { op, operand } => {
                    let value = self.eval_expr(frame, operand)?;
                    value.unary(*op)?
                }
                ExprKind::Binary { op, left, right } => match op {
                    crate::ast::BinaryOp::AndAlso => {
                        let left_value = self.eval_expr(frame, left)?;
                        if !left_value.to_bool()? {
                            Value::Bool(false)
                        } else {
                            let right_value = self.eval_expr(frame, right)?;
                            Value::Bool(right_value.to_bool()?)
                        }
                    }
                    crate::ast::BinaryOp::OrElse => {
                        let left_value = self.eval_expr(frame, left)?;
                        if left_value.to_bool()? {
                            Value::Bool(true)
                        } else {
                            let right_value = self.eval_expr(frame, right)?;
                            Value::Bool(right_value.to_bool()?)
                        }
                    }
                    _ => {
                        let left_value = self.eval_expr(frame, left)?;
                        let right_value = self.eval_expr(frame, right)?;
                        left_value.binary(op, &right_value, self.compare_mode(frame))?
                    }
                },
                ExprKind::TypeOfIs {
                    expr: inner,
                    type_name,
                } => {
                    let value = self.eval_expr(frame, inner)?;
                    let matched = match (&value, type_name.to_ascii_lowercase().as_str()) {
                        (Value::Object(None), "nothing")
                        | (Value::Object(Some(ObjectRef::Collection(_))), "collection")
                        | (Value::Object(Some(_)), "object")
                        | (Value::Object(Some(ObjectRef::Err)), "errobject") => true,
                        (Value::Object(Some(ObjectRef::Class(id))), class_name) => {
                            match self.objects.get(*id) {
                                Some(ObjectSlot::Class(instance)) => {
                                    instance.class_name.eq_ignore_ascii_case(class_name)
                                        || self.program.modules[instance.module_idx]
                                            .interfaces
                                            .iter()
                                            .any(|name| name == class_name)
                                }
                                _ => false,
                            }
                        }
                        _ => false,
                    };
                    Value::Bool(matched)
                }
                ExprKind::Temp(slot) => frame.temps.get(*slot).cloned().ok_or_else(|| {
                    RuntimeError::vba(error_number::INVALID_CALL, "temporary slot out of range")
                })?,
            };
        self.check_string_value(&value)?;
        Ok(value)
    }

    fn read_module_member(
        &mut self,
        frame: &Frame,
        module_idx: usize,
        name: &str,
        _span: Span,
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        let module = self.program.modules[module_idx].clone();
        if let Some(global) = module
            .globals
            .iter()
            .find(|global| global.name_lower == lower)
        {
            if module_idx != frame.module_idx && global.visibility == Visibility::Private {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("member '{}' is private to module '{}'", name, module.name),
                ));
            }
            if module.kind == ModuleKind::Class {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_REQUIRED,
                    format!(
                        "class field '{}.{}' requires an object instance",
                        module.name, name
                    ),
                ));
            }
            if let Some(cell) = self
                .module_state
                .get(module_idx)
                .and_then(|state| state.vars.get(&lower))
            {
                return self.read_binding(frame, &Rc::clone(cell), &lower, Some(module_idx));
            }
        }
        if let Some((value, visibility)) = module.constants.get(&lower) {
            if module_idx != frame.module_idx && *visibility == Visibility::Private {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("constant '{}' is private to module '{}'", name, module.name),
                ));
            }
            return Ok(value.clone());
        }
        if let Some(value) = module.enum_members.get(&lower) {
            return Ok(Value::Long(*value as i32));
        }
        let this_obj = if module_idx == frame.module_idx {
            frame.this_obj.clone()
        } else {
            None
        };
        if let Some(group) = module.methods.get(&lower)
            && let Some(index) = group
                .function()
                .or_else(|| group.getter())
                .or_else(|| group.sub())
        {
            let proc = self.program.procedures.get(index).cloned();
            if let Some(proc) = proc {
                if module_idx != frame.module_idx && proc.visibility == Visibility::Private {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!(
                            "procedure '{}' is private to module '{}'",
                            name, module.name
                        ),
                    ));
                }
                if proc.kind == ProcedureKind::Sub {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Sub '{name}' cannot be used in an expression"),
                    ));
                }
                return self.invoke_procedure(index, &[], this_obj);
            }
        }
        Err(RuntimeError::vba(
            error_number::OBJECT_UNSUPPORTED,
            format!("module '{}' has no member '{}'", module.name, name),
        ))
    }

    fn eval_new(&mut self, frame: &Frame, class_name: &str) -> Result<Value, RuntimeError> {
        if class_name.eq_ignore_ascii_case("collection") {
            return self.create_collection();
        }
        let Some(module_idx) = self
            .program
            .modules
            .iter()
            .position(|module| module.name_lower == class_name.to_ascii_lowercase())
        else {
            return Err(RuntimeError::vba(
                429,
                format!("cannot create object of class '{class_name}'"),
            ));
        };
        if self.program.modules[module_idx].kind != ModuleKind::Class
            && self.program.modules[module_idx].kind != ModuleKind::Form
        {
            return Err(RuntimeError::vba(
                429,
                format!("module '{class_name}' is not a creatable class"),
            ));
        }
        if self.objects.len() >= self.limits.max_objects {
            return Err(RuntimeError::ObjectLimitExceeded {
                limit: self.limits.max_objects,
            });
        }
        let module = self.program.modules[module_idx].clone();
        let mut fields = BTreeMap::new();
        let mut field_types = BTreeMap::new();
        let mut field_visibility = BTreeMap::new();
        for global in &module.globals {
            let value = if global.is_array {
                match &global.fixed_bounds {
                    Some(bounds) => {
                        let cells: usize = bounds.iter().map(ArrayDim::len).product();
                        self.check_array_cells(cells)?;
                        VbaArray::new(bounds.clone(), global.ty.clone()).map_or_else(
                            |_| VbaArray::unallocated(global.ty.clone()).pipe_array(),
                            PipeArray::pipe_array,
                        )
                    }
                    None => VbaArray::unallocated(global.ty.clone()).pipe_array(),
                }
            } else {
                self.default_value_for_type(&global.ty)
            };
            fields.insert(global.name_lower.clone(), Rc::new(RefCell::new(value)));
            let slot_type = if global.is_array {
                VbaType::Array(Box::new(global.ty.clone()))
            } else {
                global.ty.clone()
            };
            field_types.insert(global.name_lower.clone(), slot_type);
            field_visibility.insert(global.name_lower.clone(), global.visibility);
        }
        let object_id = self.objects.len();
        self.objects.push(ObjectSlot::Class(ClassInstance {
            module_idx,
            class_name: module.name.clone(),
            fields,
            field_types,
            field_visibility,
            terminated: false,
        }));
        let object_ref = ObjectRef::Class(object_id);
        if let Some(group) = module.methods.get("class_initialize")
            && let Some(proc_index) = group.sub().or_else(|| group.function())
        {
            let _ = frame;
            self.invoke_procedure(proc_index, &[], Some(object_ref.clone()))?;
        }
        Ok(Value::Object(Some(object_ref)))
    }

    fn create_collection(&mut self) -> Result<Value, RuntimeError> {
        if self.objects.len() >= self.limits.max_objects {
            return Err(RuntimeError::ObjectLimitExceeded {
                limit: self.limits.max_objects,
            });
        }
        let id = self.objects.len();
        self.objects
            .push(ObjectSlot::Collection(CollectionInstance {
                entries: Vec::new(),
            }));
        Ok(Value::Object(Some(ObjectRef::Collection(id))))
    }

    fn get_member_value(
        &mut self,
        frame: &mut Frame,
        object: &Value,
        name: &str,
        bang: bool,
    ) -> Result<Value, RuntimeError> {
        match object {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let Some(object) = self.model.object(*id).cloned() else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                crate::object_model::get_member(&mut self.model, &object, name)
                    .map_err(crate::object_model::ObjectError::into_runtime)
            }
            Value::Object(Some(ObjectRef::Err)) => {
                let lower = name.to_ascii_lowercase();
                match lower.as_str() {
                    "number" => Ok(Value::Long(self.err.number)),
                    "description" => Ok(Value::String(self.err.description.clone())),
                    "source" => Ok(Value::String(self.err.source.clone())),
                    "helpfile" => Ok(Value::String(self.err.help_file.clone())),
                    "helpcontext" => Ok(Value::Long(self.err.help_context)),
                    "lastdllerror" => Ok(Value::Long(self.err.last_dll_error)),
                    _ => Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Err object has no property '{name}'"),
                    )),
                }
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let lower = name.to_ascii_lowercase();
                if lower == "count" {
                    let Some(ObjectSlot::Collection(collection)) = self.objects.get(*id) else {
                        return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                    };
                    return Ok(Value::Long(collection.entries.len() as i32));
                }
                if bang {
                    return self.collection_get(*id, &Value::String(name.to_string()));
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Collection has no property '{name}'"),
                ))
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_ref = ObjectRef::Class(*id);
                // Field access first.
                let (field_info, module_idx) = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => {
                        let field = instance.fields.get(&name.to_ascii_lowercase()).map(|cell| {
                            (
                                Rc::clone(cell),
                                instance
                                    .field_types
                                    .get(&name.to_ascii_lowercase())
                                    .cloned(),
                                instance
                                    .field_visibility
                                    .get(&name.to_ascii_lowercase())
                                    .copied()
                                    .unwrap_or(Visibility::Private),
                            )
                        });
                        (field, instance.module_idx)
                    }
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                if bang {
                    if let Some((cell, _, _)) = &field_info {
                        return self.read_binding(
                            frame,
                            cell,
                            &name.to_ascii_lowercase(),
                            Some(module_idx),
                        );
                    }
                    if let Some(default_get) = self.default_property_getter(module_idx) {
                        let prepared = vec![PreparedArg {
                            name: None,
                            value: Some(Value::String(name.to_string())),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        }];
                        return self.invoke_procedure(default_get, &prepared, Some(object_ref));
                    }
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("object has no member '{name}'"),
                    ));
                }
                if let Some((cell, _ty, visibility)) = field_info {
                    if !self.class_member_accessible(frame, module_idx, visibility, *id) {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("field '{name}' is private"),
                        ));
                    }
                    return self.read_binding(
                        frame,
                        &cell,
                        &name.to_ascii_lowercase(),
                        Some(module_idx),
                    );
                }
                let lower = name.to_ascii_lowercase();
                let group = self.class_method_group_with_implements(module_idx, &lower);
                if let Some(group) = group {
                    if let Some(index) = group.getter().or_else(|| group.function()) {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, *id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("member '{name}' is private"),
                            ));
                        }
                        return self.invoke_procedure(index, &[], Some(object_ref));
                    }
                    if group.sub().is_some() {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("Sub '{name}' cannot be used as a value"),
                        ));
                    }
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no property or field '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let borrowed = udt.borrow();
                let field = borrowed
                    .fields
                    .get(&name.to_ascii_lowercase())
                    .ok_or_else(|| {
                        RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("UDT '{}' has no field '{}'", borrowed.type_name, name),
                        )
                    })?;
                Ok(field.value.clone())
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                format!("value has no member '{name}'"),
            )),
        }
    }

    fn class_method_group_with_implements(
        &self,
        module_idx: usize,
        lower: &str,
    ) -> Option<MethodGroup> {
        if let Some(group) = self.program.modules[module_idx].methods.get(lower) {
            return Some(group.clone());
        }
        let module = &self.program.modules[module_idx];
        module
            .interfaces
            .iter()
            .find_map(|name| module.methods.get(&format!("{name}_{lower}")).cloned())
    }

    fn default_property_getter(&self, module_idx: usize) -> Option<usize> {
        let module = &self.program.modules[module_idx];
        for indices in module.methods.values() {
            for index in &indices.property_get_indices {
                if let Some(proc) = self.program.procedures.get(*index)
                    && proc.is_default
                {
                    return Some(*index);
                }
            }
        }
        None
    }

    fn default_property_accessor(&self, module_idx: usize, set: bool) -> Option<usize> {
        let module = &self.program.modules[module_idx];
        for (name_lower, indices) in &module.methods {
            let has_default_getter = indices.property_get_indices.iter().any(|index| {
                self.program
                    .procedures
                    .get(*index)
                    .is_some_and(|proc| proc.is_default)
            });
            if has_default_getter {
                let group = module.methods.get(name_lower)?;
                return if set { group.setter() } else { group.letter() };
            }
        }
        None
    }

    fn class_member_accessible(
        &self,
        frame: &Frame,
        module_idx: usize,
        visibility: Visibility,
        object_id: usize,
    ) -> bool {
        if visibility != Visibility::Private {
            return true;
        }
        frame.module_idx == module_idx
            && matches!(&frame.this_obj, Some(ObjectRef::Class(id)) if *id == object_id)
    }

    fn proc_accessible(
        &self,
        frame: &Frame,
        module_idx: usize,
        visibility: Visibility,
        object_id: usize,
    ) -> bool {
        self.class_member_accessible(frame, module_idx, visibility, object_id)
    }

    fn try_lvalue(
        &mut self,
        frame: &mut Frame,
        expr: &Expr,
    ) -> Result<Option<LValue>, RuntimeError> {
        match &expr.kind {
            ExprKind::Name { name, .. } => {
                let lower = name.to_ascii_lowercase();
                if self.is_constant_name(frame, &lower) {
                    return Ok(None);
                }
                let Some(cell) = self.find_variable_cell(frame, &lower) else {
                    return Ok(None);
                };
                let ty = self.variable_type(frame, &lower);
                Ok(Some(LValue::Cell { cell, ty }))
            }
            ExprKind::Member { object, name, .. } => {
                if self.module_qualifier(frame, object).is_some() {
                    return Ok(None);
                }
                if !is_pure_member_base(object) {
                    return Ok(None);
                }
                let base = self.eval_expr(frame, object)?;
                self.member_lvalue(frame, &base, name)
            }
            ExprKind::WithMember { name, .. } => {
                let Some(base) = frame.with_stack.last().cloned() else {
                    return Ok(None);
                };
                self.member_lvalue(frame, &base, name)
            }
            ExprKind::Call { callee, args } => match &callee.kind {
                ExprKind::Name { name, .. } => {
                    let lower = name.to_ascii_lowercase();
                    let Some(cell) = self.find_variable_cell(frame, &lower) else {
                        return Ok(None);
                    };
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Some(Rc::clone(array)),
                        _ => None,
                    };
                    let Some(array_ref) = array_ref else {
                        return Ok(None);
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let _ = array_ref.borrow().offset(&indices)?;
                    Ok(Some(LValue::ArrayElem {
                        array: array_ref,
                        indices,
                    }))
                }
                ExprKind::Member { object, name, .. } if is_pure_member_base(object) => {
                    let base = self.eval_expr(frame, object)?;
                    let Some(LValue::Cell { cell, ty }) = self.member_lvalue(frame, &base, name)?
                    else {
                        return Ok(None);
                    };
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Some(Rc::clone(array)),
                        _ => None,
                    };
                    let _ = ty;
                    let Some(array_ref) = array_ref else {
                        return Ok(None);
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let _ = array_ref.borrow().offset(&indices)?;
                    Ok(Some(LValue::ArrayElem {
                        array: array_ref,
                        indices,
                    }))
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn member_lvalue(
        &mut self,
        frame: &Frame,
        base: &Value,
        name: &str,
    ) -> Result<Option<LValue>, RuntimeError> {
        match base {
            Value::Udt(udt) => {
                let lower = name.to_ascii_lowercase();
                let borrowed = udt.borrow();
                let Some(field) = borrowed.fields.get(&lower) else {
                    return Ok(None);
                };
                let ty = field.field_type.clone();
                drop(borrowed);
                Ok(Some(LValue::UdtField {
                    udt: Rc::clone(udt),
                    field_lower: lower,
                    ty,
                }))
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let lower = name.to_ascii_lowercase();
                let Some(ObjectSlot::Class(instance)) = self.objects.get(*id) else {
                    return Ok(None);
                };
                let Some(cell) = instance.fields.get(&lower) else {
                    return Ok(None);
                };
                let ty = instance
                    .field_types
                    .get(&lower)
                    .cloned()
                    .unwrap_or(VbaType::Variant);
                let visibility = instance
                    .field_visibility
                    .get(&lower)
                    .copied()
                    .unwrap_or(Visibility::Private);
                if !self.class_member_accessible(frame, instance.module_idx, visibility, *id) {
                    return Ok(None);
                }
                Ok(Some(LValue::Cell {
                    cell: Rc::clone(cell),
                    ty,
                }))
            }
            _ => Ok(None),
        }
    }

    fn prepare_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<PreparedArg>, RuntimeError> {
        let mut prepared = Vec::with_capacity(args.len());
        for arg in args {
            let Some(expr) = &arg.value else {
                prepared.push(PreparedArg {
                    name: arg.name.clone(),
                    value: None,
                    lvalue: None,
                    span: arg.span,
                });
                continue;
            };
            let mut lvalue = None;
            if is_pure_lvalue_expr(expr) {
                lvalue = self.try_lvalue(frame, expr)?;
            }
            if let Some(lvalue) = lvalue {
                let value = match (&lvalue, &expr.kind) {
                    (LValue::Cell { cell, .. }, ExprKind::Name { name, .. }) => {
                        self.read_binding(frame, cell, &name.to_ascii_lowercase(), None)?
                    }
                    _ => lvalue.get()?,
                };
                prepared.push(PreparedArg {
                    name: arg.name.clone(),
                    value: Some(value),
                    lvalue: Some(lvalue),
                    span: arg.span,
                });
            } else {
                let value = self.eval_expr(frame, expr)?;
                prepared.push(PreparedArg {
                    name: arg.name.clone(),
                    value: Some(value),
                    lvalue: None,
                    span: arg.span,
                });
            }
        }
        Ok(prepared)
    }

    fn eval_index_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<i32>, RuntimeError> {
        let mut indices = Vec::with_capacity(args.len());
        for arg in args {
            if arg.name.is_some() {
                return Err(RuntimeError::vba_error(
                    error_number::NAMED_ARGUMENT_NOT_FOUND,
                ));
            }
            let Some(expr) = &arg.value else {
                return Err(RuntimeError::vba_error(error_number::INVALID_CALL));
            };
            let value = self.eval_expr(frame, expr)?;
            let index = value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
            indices.push(index);
        }
        Ok(indices)
    }

    fn eval_call(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        match &callee.kind {
            ExprKind::Name { name, .. } => self.eval_name_call(frame, name, args, span, allow_sub),
            ExprKind::Member { object, name, bang } => {
                self.eval_member_call(frame, object, name, *bang, args, span, allow_sub)
            }
            ExprKind::WithMember { name, bang } => {
                let with_value = frame
                    .with_stack
                    .last()
                    .cloned()
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                self.eval_value_member_call(frame, &with_value, name, *bang, args, span, allow_sub)
            }
            _ => {
                let callee_value = self.eval_expr(frame, callee)?;
                self.apply_value_call(frame, &callee_value, args, span)
            }
        }
    }

    fn eval_name_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        if lower != "createobject"
            && lower != "getobject"
            && let Some((code, description)) = denied_builtin(&lower)
        {
            return Err(RuntimeError::Denied {
                code,
                construct: name.to_string(),
                detail: format!("{description} is blocked by the VBA sandbox"),
            });
        }
        // Recursive call to the current procedure (function return variable
        // has the same name, but call syntax targets the procedure).
        if lower == frame.code.name_lower {
            let proc_index = {
                let module = &self.program.modules[frame.module_idx];
                module
                    .methods
                    .get(&lower)
                    .and_then(|group| select_procedure_from_group(group, allow_sub))
            };
            if let Some(proc_index) = proc_index {
                let prepared = self.prepare_args(frame, args)?;
                let result =
                    self.invoke_procedure(proc_index, &prepared, frame.this_obj.clone())?;
                self.check_string_value(&result)?;
                return Ok(result);
            }
        }
        if let Some(cell) = self.find_variable_cell(frame, &lower) {
            let value = self.read_binding(frame, &cell, &lower, None)?;
            return self.apply_value_call(frame, &value, args, span);
        }
        if frame.const_names.contains(&lower) {
            let value = frame.consts.get(&lower).cloned().unwrap_or(Value::Empty);
            return self.apply_value_call(frame, &value, args, span);
        }
        if let Some(proc_index) = self.find_unqualified_procedure(frame, &lower, allow_sub)? {
            let proc = self.program.procedures[proc_index].clone();
            if !allow_sub && proc.kind == ProcedureKind::Sub {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Sub '{name}' cannot be used in an expression"),
                ));
            }
            let prepared = self.prepare_args(frame, args)?;
            let result = self.invoke_procedure(proc_index, &prepared, frame.this_obj.clone())?;
            self.check_string_value(&result)?;
            return Ok(result);
        }
        if let Some((proc_index, this_obj)) = self.find_class_own_member_procedure(frame, &lower) {
            let proc = self.program.procedures[proc_index].clone();
            if !allow_sub && proc.kind == ProcedureKind::Sub {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Sub '{name}' cannot be used in an expression"),
                ));
            }
            let prepared = self.prepare_args(frame, args)?;
            let result = self.invoke_procedure(proc_index, &prepared, this_obj)?;
            self.check_string_value(&result)?;
            return Ok(result);
        }
        if crate::stdlib::is_builtin_function(&lower) {
            let values = self.eval_builtin_args(frame, args)?;
            let result = self.dispatch_builtin(frame, name, &lower, values, span)?;
            self.check_string_value(&result)?;
            return Ok(result);
        }
        if matches!(
            lower.as_str(),
            "range" | "cells" | "sheets" | "worksheets" | "workbooks" | "names" | "load" | "unload"
        ) {
            return self.eval_host_name_call(frame, name, &lower, args, span);
        }
        if let Some(proc_index) = self.find_declared_procedure(&lower) {
            let _ = proc_index;
            return Err(RuntimeError::Denied {
                code: "vba.sandbox.declare_blocked",
                construct: name.to_string(),
                detail: "external Declare call is blocked in the sandbox".to_string(),
            });
        }
        if crate::symbols::is_host_placeholder(&lower) {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: name.to_string(),
                detail: "host/application object model is not implemented in this slice"
                    .to_string(),
            });
        }
        Err(RuntimeError::vba_error(
            error_number::SUB_OR_FUNCTION_NOT_DEFINED,
        ))
    }

    fn find_declared_procedure(&self, lower: &str) -> Option<String> {
        for parsed in &self.program.parsed {
            for decl in &parsed.module.declarations {
                if let ModuleDecl::Declare(external) = decl
                    && external.name.eq_ignore_ascii_case(lower)
                {
                    return Some(external.name.clone());
                }
            }
        }
        None
    }

    fn eval_builtin_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<Value>, RuntimeError> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            if arg.name.is_some() {
                return Err(RuntimeError::vba_error(
                    error_number::NAMED_ARGUMENT_NOT_FOUND,
                ));
            }
            match &arg.value {
                Some(expr) => values.push(self.eval_expr(frame, expr)?),
                None => values.push(Value::Missing),
            }
        }
        Ok(values)
    }

    /// Creates a sandbox-safe host object through the allowlisted factory
    /// registry or a host-provided `HostObject` capability.
    pub(crate) fn create_host_object(
        &mut self,
        prog_id: &str,
        args: &[Value],
    ) -> Result<Value, RuntimeError> {
        use crate::object_model::{AdoStreamState, DictionaryState, HostObject, XmlHttpState};
        let lower = prog_id.trim().to_ascii_lowercase();
        let factory_allowed = self.allowed_factories.contains(&lower);
        let object = match (lower.as_str(), factory_allowed) {
            ("scripting.dictionary", true) => HostObject::Dictionary(DictionaryState::default()),
            ("scripting.filesystemobject", true) => HostObject::FileSystemObject,
            ("adodb.stream", true) => HostObject::AdoStream(AdoStreamState::default()),
            (
                "msxml2.xmlhttp"
                | "msxml2.xmlhttp.6.0"
                | "msxml2.serverxmlhttp"
                | "msxml2.serverxmlhttp.6.0"
                | "winhttp.winhttprequest"
                | "winhttp.winhttprequest.5.1",
                true,
            ) => HostObject::XmlHttp(XmlHttpState::new(prog_id)),
            (
                "teburu.clipboard" | "clipboard" | "new:{1c3b4210-f441-11ce-b9ea-00aa006b1a69}",
                true,
            ) => HostObject::ClipboardObject,
            _ => {
                // Host-registered external object capability.
                let arguments: Vec<String> = args
                    .iter()
                    .map(|value| value.to_vba_string().unwrap_or_default())
                    .collect();
                let policy = crate::capability::CapabilityPolicy::allow([prog_id]);
                let description = format!("host object factory '{prog_id}'");
                match self.bridge_capability(
                    crate::capability::CapabilityKind::HostObject(
                        crate::capability::HostObjectRequest {
                            prog_id: prog_id.to_string(),
                            arguments,
                        },
                    ),
                    policy,
                    &description,
                )? {
                    crate::capability::CapabilityResult::HostObject { handle, properties } => {
                        HostObject::External {
                            prog_id: prog_id.to_string(),
                            handle,
                            properties,
                        }
                    }
                    crate::capability::CapabilityResult::Denied { code, detail } => {
                        return Err(RuntimeError::Denied {
                            code: "vba.sandbox.createobject_blocked",
                            construct: format!("CreateObject(\"{prog_id}\")"),
                            detail: format!(
                                "ProgID '{prog_id}' is not in the sandbox host-object allowlist ({code}: {detail})"
                            ),
                        });
                    }
                    crate::capability::CapabilityResult::Timeout { detail } => {
                        return Err(RuntimeError::Unsupported {
                            code: "vba.capability.timeout",
                            feature: format!("CreateObject({prog_id})"),
                            detail,
                        });
                    }
                    crate::capability::CapabilityResult::Failed { detail } => {
                        return Err(RuntimeError::Unsupported {
                            code: "vba.capability.factory_failed",
                            feature: format!("CreateObject({prog_id})"),
                            detail,
                        });
                    }
                    _ => {
                        return Err(RuntimeError::Unsupported {
                            code: "vba.capability.reply_mismatch",
                            feature: format!("CreateObject({prog_id})"),
                            detail: "host returned a non-host-object capability result".to_string(),
                        });
                    }
                }
            }
        };
        let count = self.model.count_creation();
        if count > 1024 {
            return Err(RuntimeError::vba(
                error_number::OUT_OF_MEMORY,
                "host object creation limit exceeded",
            ));
        }
        let index = self.model.alloc(object);
        Ok(Value::Object(Some(ObjectRef::HostObject(index))))
    }

    fn call_application_run(
        &mut self,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::object_model::CallArg;
        if args.is_empty() {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                "Application.Run requires a macro name",
            ));
        }
        let macro_name = match args[0].value.as_ref() {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_vba_string().map_err(RuntimeError::from)?,
            None => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    "Application.Run macro name is missing",
                ));
            }
        };
        let (qualifier, name) = match macro_name.split_once('.') {
            Some((module, name)) => (Some(module.trim_matches('\'')), name),
            None => (None, macro_name.as_str()),
        };
        let proc_index = self.program.find_run_procedure(qualifier, name)?;
        let prepared: Vec<PreparedArg> = args[1..]
            .iter()
            .map(|arg| PreparedArg {
                name: arg.name.clone(),
                value: Some(arg.value.clone().unwrap_or(Value::Missing)),
                lvalue: None,
                span: Span::new(0, 0, 1, 1, 1, 1),
            })
            .collect();
        let _ = CallArg::omitted;
        self.invoke_procedure(proc_index, &prepared, None)
    }

    fn call_application_picker(
        &mut self,
        lower: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let mode = if lower == "getsaveasfilename" {
            crate::capability::FilePickerMode::Save
        } else {
            crate::capability::FilePickerMode::Open
        };
        let title = args
            .iter()
            .find(|arg| {
                arg.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("Title"))
            })
            .or_else(|| {
                if mode == crate::capability::FilePickerMode::Save {
                    args.get(1)
                } else {
                    args.get(2)
                }
            })
            .and_then(|arg| arg.value.as_ref())
            .map(|value| value.to_vba_string().unwrap_or_default())
            .unwrap_or_default();
        let multi_select = args
            .iter()
            .find(|arg| {
                arg.name
                    .as_deref()
                    .is_some_and(|name| name.eq_ignore_ascii_case("MultiSelect"))
            })
            .or_else(|| {
                if mode == crate::capability::FilePickerMode::Save {
                    None
                } else {
                    args.get(4)
                }
            })
            .and_then(|arg| arg.value.as_ref())
            .and_then(|value| value.to_bool().ok())
            .unwrap_or(false);
        let request = crate::capability::FilePickerRequest {
            mode,
            title,
            initial_dir: None,
            media_types: Vec::new(),
            multi_select,
            max_bytes: Some(8 * 1024 * 1024),
        };
        match self.bridge_file_picker(request)? {
            crate::capability::CapabilityResult::FilePicker(selected) => {
                if mode == crate::capability::FilePickerMode::Open && multi_select {
                    let values: Vec<Value> = selected.into_iter().map(Value::String).collect();
                    Ok(crate::value::VbaArray::from_elements(
                        values,
                        VbaType::Variant,
                    ))
                    .map(|array| Value::Array(Rc::new(RefCell::new(array))))
                } else if let Some(first) = selected.into_iter().next() {
                    Ok(Value::String(first))
                } else if mode == crate::capability::FilePickerMode::Open {
                    Ok(Value::Bool(false))
                } else {
                    Ok(Value::String(String::new()))
                }
            }
            crate::capability::CapabilityResult::Cancelled => {
                if mode == crate::capability::FilePickerMode::Open {
                    Ok(Value::Bool(false))
                } else {
                    Ok(Value::String(String::new()))
                }
            }
            crate::capability::CapabilityResult::Denied { code, detail } => {
                Err(RuntimeError::Denied {
                    code: "vba.capability.picker_denied",
                    construct: "Application file picker".to_string(),
                    detail: format!("{code}: {detail}"),
                })
            }
            crate::capability::CapabilityResult::Timeout { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.capability.timeout",
                    feature: "file picker".to_string(),
                    detail,
                })
            }
            crate::capability::CapabilityResult::Failed { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.capability.picker_failed",
                    feature: "file picker".to_string(),
                    detail,
                })
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "file picker".to_string(),
                detail: "host returned a non-picker capability result".to_string(),
            }),
        }
    }

    fn call_application_range_set(
        &mut self,
        lower: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::object_model::{HostObject, RangeAxis, RangeObject};
        let mut ranges: Vec<(String, Vec<teburu_core::RangeRef>)> = Vec::new();
        for arg in args {
            let Some(id) = arg.value.as_ref().and_then(Self::host_object_from_value) else {
                return Err(RuntimeError::vba(
                    error_number::TYPE_MISMATCH,
                    format!("Application.{lower} arguments must be Range objects"),
                ));
            };
            match self.model.object(id).cloned() {
                Some(HostObject::Range(range)) => {
                    ranges.push((range.sheet.clone(), range.areas.clone()));
                }
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        format!("Application.{lower} arguments must be Range objects"),
                    ));
                }
            }
        }
        if ranges.len() < 2 {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                format!("Application.{lower} requires at least two ranges"),
            ));
        }
        let sheet = ranges[0].0.clone();
        if ranges.iter().any(|(candidate, _)| *candidate != sheet) {
            return Err(RuntimeError::vba(
                1004,
                "ranges on different worksheets cannot be combined".to_string(),
            ));
        }
        if lower == "union" {
            let areas: Vec<teburu_core::RangeRef> =
                ranges.into_iter().flat_map(|(_, areas)| areas).collect();
            let index = self.model.alloc(HostObject::Range(RangeObject {
                sheet,
                areas,
                axis: RangeAxis::None,
            }));
            return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
        }
        // Intersect: intersect primary areas sequentially.
        let mut current = ranges[0].1[0];
        for (_, areas) in &ranges[1..] {
            let other = areas[0];
            let top = current.top_left().row().max(other.top_left().row());
            let left = current.top_left().col().max(other.top_left().col());
            let bottom = current.bottom_right().row().min(other.bottom_right().row());
            let right = current.bottom_right().col().min(other.bottom_right().col());
            if top > bottom || left > right {
                return Ok(Value::Object(None));
            }
            let start = teburu_core::CellAddr::new(top, left)
                .map_err(|err| RuntimeError::vba(1004, err.to_string()))?;
            let end = teburu_core::CellAddr::new(bottom, right)
                .map_err(|err| RuntimeError::vba(1004, err.to_string()))?;
            current = teburu_core::RangeRef::from_addrs(start, end)
                .map_err(|err| RuntimeError::vba(1004, err.to_string()))?;
        }
        let index = self
            .model
            .alloc(HostObject::Range(RangeObject::new(&sheet, current)));
        Ok(Value::Object(Some(ObjectRef::HostObject(index))))
    }

    pub(crate) fn http_fetch(
        &mut self,
        request: crate::capability::HttpRequest,
    ) -> Result<crate::capability::HttpResponse, RuntimeError> {
        let timeout_ms = request
            .timeout_ms
            .unwrap_or(crate::network::DEFAULT_TIMEOUT_MS);
        let policy = crate::capability::CapabilityPolicy {
            allowlist: Vec::new(),
            require_consent: false,
            max_bytes: Some(crate::network::DEFAULT_MAX_RESPONSE_BYTES),
            timeout_ms: Some(timeout_ms),
            allow_redirects: true,
            max_redirects: crate::network::DEFAULT_MAX_REDIRECTS,
        };
        let description = format!("{} {}", request.method, request.url);
        match self.bridge_capability(
            crate::capability::CapabilityKind::Http(request),
            policy,
            &description,
        )? {
            crate::capability::CapabilityResult::Http(response) => Ok(response),
            crate::capability::CapabilityResult::Denied { code, detail } => {
                Err(RuntimeError::Denied {
                    code: "vba.capability.http_denied",
                    construct: "HTTP request".to_string(),
                    detail: format!("{code}: {detail}"),
                })
            }
            crate::capability::CapabilityResult::Timeout { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.network.timeout",
                    feature: "HTTP request".to_string(),
                    detail,
                })
            }
            crate::capability::CapabilityResult::Failed { detail } => {
                Err(RuntimeError::Unsupported {
                    code: "vba.network.transport_failed",
                    feature: "HTTP request".to_string(),
                    detail,
                })
            }
            crate::capability::CapabilityResult::Cancelled => {
                Err(RuntimeError::vba(1004, "HTTP request was cancelled"))
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.capability.reply_mismatch",
                feature: "HTTP request".to_string(),
                detail: "host returned a non-HTTP capability result".to_string(),
            }),
        }
    }

    fn vfs_call_for_host(
        &mut self,
        operation: crate::capability::VfsOperation,
    ) -> Result<crate::capability::VfsResult, RuntimeError> {
        self.vfs_call(operation, "FileSystemObject")
    }

    fn call_text_stream_close(
        &mut self,
        object: &mut crate::object_model::HostObject,
    ) -> Result<Value, RuntimeError> {
        let crate::object_model::HostObject::TextStream(stream) = object else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        if stream.closed {
            return Ok(Value::Empty);
        }
        if stream.dirty && stream.mode != 1 {
            let result = self.vfs_call_for_host(crate::capability::VfsOperation::Write {
                path: stream.path.clone(),
                data: stream.content.clone(),
            })?;
            if !matches!(result, crate::capability::VfsResult::Written(_)) {
                return Err(RuntimeError::vba(57, "TextStream flush failed"));
            }
            stream.dirty = false;
        }
        stream.closed = true;
        Ok(Value::Empty)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn call_fso_method(
        &mut self,
        object: &mut crate::object_model::HostObject,
        method: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::capability::{CapabilityResult, VfsOperation, VfsResult};
        use crate::object_model::{HostObject, TextStreamState};
        let lower = method.to_ascii_lowercase();
        let arg_string = |index: usize| -> Result<String, RuntimeError> {
            match args.get(index).and_then(|arg| arg.value.as_ref()) {
                Some(value) => value.to_vba_string().map_err(RuntimeError::from),
                None => Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    format!("FileSystemObject.{method} requires argument {}", index + 1),
                )),
            }
        };
        match lower.as_str() {
            "fileexists" | "folderexists" => {
                let path = arg_string(0)?;
                let want_dir = lower == "folderexists";
                match self.bridge_vfs(VfsOperation::Stat { path })? {
                    CapabilityResult::Vfs(VfsResult::Metadata { is_dir, .. }) => {
                        Ok(Value::Bool(is_dir == want_dir))
                    }
                    CapabilityResult::Denied { code, .. }
                        if code == "vba.vfs.not_found" || code == "vba.vfs.mount_not_found" =>
                    {
                        Ok(Value::Bool(false))
                    }
                    CapabilityResult::Denied { code, detail } => Err(
                        crate::file_ops::vfs_failure_for(&code, &detail, "FileSystemObject"),
                    ),
                    _ => Ok(Value::Bool(false)),
                }
            }
            "createfolder" => {
                let path = arg_string(0)?;
                let result = self.vfs_call_for_host(VfsOperation::CreateDir { path })?;
                if matches!(result, VfsResult::Ok) {
                    Ok(Value::Bool(true))
                } else {
                    Err(RuntimeError::vba(76, "CreateFolder failed"))
                }
            }
            "deletefile" => {
                let path = arg_string(0)?;
                let result = self.vfs_call_for_host(VfsOperation::Remove { path })?;
                if matches!(result, VfsResult::Ok) {
                    Ok(Value::Empty)
                } else {
                    Err(RuntimeError::vba(53, "DeleteFile failed"))
                }
            }
            "deletefolder" => {
                let path = arg_string(0)?;
                let result = self.vfs_call_for_host(VfsOperation::RemoveDir { path })?;
                if matches!(result, VfsResult::Ok) {
                    Ok(Value::Empty)
                } else {
                    Err(RuntimeError::vba(76, "DeleteFolder failed"))
                }
            }
            "copyfile" | "movefile" => {
                let source = arg_string(0)?;
                let destination = arg_string(1)?;
                let overwrite = args
                    .get(2)
                    .and_then(|arg| arg.value.as_ref())
                    .and_then(|value| value.to_bool().ok())
                    .unwrap_or(false);
                let VfsResult::Data(data) = self.vfs_call_for_host(VfsOperation::Read {
                    path: source.clone(),
                })?
                else {
                    return Err(RuntimeError::vba(
                        53,
                        format!("source '{source}' not found"),
                    ));
                };
                let exists = matches!(
                    self.vfs_call_for_host(VfsOperation::Exists {
                        path: destination.clone(),
                    })?,
                    VfsResult::Exists(true)
                );
                if exists && !overwrite {
                    return Err(RuntimeError::vba(
                        58,
                        format!("destination '{destination}' already exists"),
                    ));
                }
                let written = self.vfs_call_for_host(VfsOperation::Write {
                    path: destination.clone(),
                    data,
                })?;
                if !matches!(written, VfsResult::Written(_)) {
                    return Err(RuntimeError::vba(57, "FSO write failed"));
                }
                if lower == "movefile" {
                    let removed = self.vfs_call_for_host(VfsOperation::Remove { path: source })?;
                    if !matches!(removed, VfsResult::Ok) {
                        return Err(RuntimeError::vba(57, "FSO move remove failed"));
                    }
                }
                Ok(Value::Empty)
            }
            "buildpath" => {
                let base = arg_string(0)?;
                let name = arg_string(1)?;
                if name.is_empty() {
                    Ok(Value::String(base))
                } else if base.ends_with(['\\', '/']) {
                    Ok(Value::String(format!("{base}{name}")))
                } else {
                    Ok(Value::String(format!("{base}/{name}")))
                }
            }
            "getparentfoldername" => {
                let path = arg_string(0)?.replace('\\', "/");
                let trimmed = path.trim_end_matches('/');
                let parent = trimmed
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_string())
                    .unwrap_or_default();
                Ok(Value::String(parent))
            }
            "getfilename" => {
                let path = arg_string(0)?.replace('\\', "/");
                let file = path
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .to_string();
                Ok(Value::String(file))
            }
            "getbasename" => {
                let full = arg_string(0)?.replace('\\', "/");
                let file = full.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                let base = match file.rsplit_once('.') {
                    Some((base, _)) => base,
                    None => file,
                };
                Ok(Value::String(base.to_string()))
            }
            "getextensionname" => {
                let full = arg_string(0)?.replace('\\', "/");
                let file = full.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                let ext = match file.rsplit_once('.') {
                    Some((_, ext)) => ext,
                    None => "",
                };
                Ok(Value::String(ext.to_string()))
            }
            "getabsolutepathname" => {
                let path = arg_string(0)?.replace('\\', "/");
                if path.contains('/') {
                    Ok(Value::String(path))
                } else {
                    let cwd = match self.vfs_call_for_host(VfsOperation::CurrentDir)? {
                        VfsResult::Path(cwd) => cwd,
                        _ => String::new(),
                    };
                    if path.is_empty() || path == "." {
                        Ok(Value::String(cwd))
                    } else if cwd.is_empty() {
                        Ok(Value::String(path))
                    } else {
                        Ok(Value::String(format!("{cwd}/{path}")))
                    }
                }
            }
            "getdrivename" => {
                let path = arg_string(0)?.replace('\\', "/");
                let first = path.split('/').next().unwrap_or("").to_string();
                Ok(Value::String(first))
            }
            "opentextfile" | "createtextfile" => {
                let path = arg_string(0)?;
                let (mode, create, dirty_initial) = if lower == "createtextfile" {
                    let overwrite = args
                        .get(1)
                        .and_then(|arg| arg.value.as_ref())
                        .and_then(|value| value.to_bool().ok())
                        .unwrap_or(true);
                    if !overwrite {
                        let exists = matches!(
                            self.vfs_call_for_host(VfsOperation::Exists { path: path.clone() })?,
                            VfsResult::Exists(true)
                        );
                        if exists {
                            return Err(RuntimeError::vba(58, "file already exists"));
                        }
                    }
                    (2i32, true, true)
                } else {
                    let iomode = args
                        .get(1)
                        .and_then(|arg| arg.value.as_ref())
                        .map(|value| value.to_rounded_i64(1, 8))
                        .transpose()
                        .map_err(|_| RuntimeError::vba(5, "invalid IOMode"))?
                        .unwrap_or(1) as i32;
                    let create = args
                        .get(2)
                        .and_then(|arg| arg.value.as_ref())
                        .and_then(|value| value.to_bool().ok())
                        .unwrap_or(false);
                    let dirty = matches!(iomode, 2 | 8);
                    (iomode, create, dirty)
                };
                let content = if mode == 1 {
                    match self.bridge_vfs(VfsOperation::Read { path: path.clone() })? {
                        CapabilityResult::Vfs(VfsResult::Data(data)) => data,
                        CapabilityResult::Vfs(_) if create => Vec::new(),
                        CapabilityResult::Denied { code, .. } if create => {
                            let _ = code;
                            Vec::new()
                        }
                        CapabilityResult::Denied { code, detail } => {
                            return Err(crate::file_ops::vfs_failure_for(
                                &code,
                                &detail,
                                "OpenTextFile",
                            ));
                        }
                        _ => Vec::new(),
                    }
                } else if mode == 8 {
                    match self.bridge_vfs(VfsOperation::Read { path: path.clone() })? {
                        CapabilityResult::Vfs(VfsResult::Data(data)) => data,
                        _ => Vec::new(),
                    }
                } else {
                    Vec::new()
                };
                let position = if mode == 8 { content.len() } else { 0 };
                let index = self.model.alloc(HostObject::TextStream(TextStreamState {
                    path,
                    content,
                    position,
                    mode,
                    dirty: dirty_initial,
                    closed: false,
                }));
                let _ = object;
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            "driveexists" => {
                let _ = arg_string(0)?;
                // Virtual mounts are addressed by mount name, not drive
                // letters; drive-letter queries always report false.
                Ok(Value::Bool(false))
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.object.fso_member_unsupported",
                feature: format!("FileSystemObject.{method}"),
                detail: "FileSystemObject member is not supported by the VFS-backed sandbox bridge"
                    .to_string(),
            }),
        }
    }

    fn call_xmlhttp_send(
        &mut self,
        object: &mut crate::object_model::HostObject,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let crate::object_model::HostObject::XmlHttp(http) = object else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let http = http.clone();
        if http.url.is_empty() {
            return Err(RuntimeError::vba(
                5,
                "XMLHTTP.Open must be called before Send".to_string(),
            ));
        }
        let body = match args.first().and_then(|arg| arg.value.as_ref()) {
            None | Some(Value::Empty | Value::Missing) => http.body.clone(),
            Some(Value::String(text)) => Some(text.as_bytes().to_vec()),
            Some(Value::Array(_)) => {
                let cells = crate::object_model::array_to_bytes(
                    args.first()
                        .and_then(|arg| arg.value.as_ref())
                        .unwrap_or(&Value::Empty),
                )
                .map_err(crate::object_model::ObjectError::into_runtime)?;
                Some(cells)
            }
            Some(other) => Some(
                other
                    .to_vba_string()
                    .map_err(RuntimeError::from)?
                    .into_bytes(),
            ),
        };
        let request = crate::capability::HttpRequest {
            method: http.method.clone(),
            url: http.url.clone(),
            headers: http.headers.clone(),
            body,
            timeout_ms: http.timeout_ms,
            follow_redirects: true,
        };
        let response = self.http_fetch(request)?;
        if let crate::object_model::HostObject::XmlHttp(http) = object {
            http.status = response.status;
            http.response_headers = response.headers;
            http.response_body = response.body;
            http.status_text.clear();
        }
        Ok(Value::Empty)
    }

    fn call_ado_stream_file(
        &mut self,
        object: &mut crate::object_model::HostObject,
        method: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let crate::object_model::HostObject::AdoStream(stream) = object else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let path = match args.first().and_then(|arg| arg.value.as_ref()) {
            Some(value) => value.to_vba_string().map_err(RuntimeError::from)?,
            None => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    format!("ADODB.Stream.{method} requires a file name"),
                ));
            }
        };
        if method.eq_ignore_ascii_case("savetofile") {
            let data = stream.data.clone();
            let result = self.bridge_vfs(crate::capability::VfsOperation::Write {
                path: path.clone(),
                data,
            })?;
            match result {
                crate::capability::CapabilityResult::Vfs(
                    crate::capability::VfsResult::Written(_),
                ) => Ok(Value::Empty),
                crate::capability::CapabilityResult::Denied { code, detail } => {
                    Err(RuntimeError::Denied {
                        code: "vba.capability.vfs_denied",
                        construct: "ADODB.Stream.SaveToFile".to_string(),
                        detail: format!("{code}: {detail}"),
                    })
                }
                crate::capability::CapabilityResult::Timeout { detail } => {
                    Err(RuntimeError::Unsupported {
                        code: "vba.capability.timeout",
                        feature: "ADODB.Stream.SaveToFile".to_string(),
                        detail,
                    })
                }
                _ => Err(RuntimeError::Unsupported {
                    code: "vba.capability.vfs_unavailable",
                    feature: "ADODB.Stream.SaveToFile".to_string(),
                    detail: format!("VFS did not complete writing '{path}'"),
                }),
            }
        } else {
            let result =
                self.bridge_vfs(crate::capability::VfsOperation::Read { path: path.clone() })?;
            match result {
                crate::capability::CapabilityResult::Vfs(crate::capability::VfsResult::Data(
                    data,
                )) => {
                    stream.data = data;
                    stream.position = 0;
                    Ok(Value::Empty)
                }
                crate::capability::CapabilityResult::Denied { code, detail } => {
                    Err(RuntimeError::Denied {
                        code: "vba.capability.vfs_denied",
                        construct: "ADODB.Stream.LoadFromFile".to_string(),
                        detail: format!("{code}: {detail}"),
                    })
                }
                _ => Err(RuntimeError::Unsupported {
                    code: "vba.capability.vfs_unavailable",
                    feature: "ADODB.Stream.LoadFromFile".to_string(),
                    detail: format!("VFS did not return data for '{path}'"),
                }),
            }
        }
    }

    fn form_name_from_value(&mut self, value: Option<&Value>) -> Result<String, RuntimeError> {
        let Some(value) = value else {
            return Err(RuntimeError::vba(
                error_number::ARGUMENT_NOT_OPTIONAL,
                "form name is required".to_string(),
            ));
        };
        if let Some(id) = Self::host_object_from_value(value)
            && let Some(crate::object_model::HostObject::Form { name }) = self.model.object(id)
        {
            return Ok(name.clone());
        }
        if let Value::String(text) = value {
            return Ok(text.clone());
        }
        Err(RuntimeError::vba(
            error_number::TYPE_MISMATCH,
            "expected a UserForm object".to_string(),
        ))
    }

    fn invoke_form_handler(&mut self, form: &str, handler: &str) -> Result<(), RuntimeError> {
        if let Ok(proc_index) = self.program.find_run_procedure(Some(form), handler) {
            let _ = self.invoke_procedure(proc_index, &[], None)?;
        }
        Ok(())
    }

    pub(crate) fn load_form(&mut self, form: &str) -> Result<(), RuntimeError> {
        if self.model.form(form).is_none() {
            return Err(RuntimeError::vba(9, format!("UserForm '{form}' not found")));
        }
        let initialized = self
            .model
            .form_state(form)
            .is_some_and(|state| state.initialized);
        if !initialized {
            self.invoke_form_handler(form, "UserForm_Initialize")?;
            self.model.form_state_mut(form).initialized = true;
        }
        Ok(())
    }

    pub(crate) fn unload_form(&mut self, form: &str) -> Result<(), RuntimeError> {
        let initialized = self
            .model
            .form_state(form)
            .is_some_and(|state| state.initialized);
        if initialized {
            self.invoke_form_handler(form, "UserForm_Terminate")?;
        }
        let state = self.model.form_state_mut(form);
        state.initialized = false;
        state.visible = false;
        state.values.clear();
        Ok(())
    }

    fn call_form_show(&mut self, form: &str) -> Result<Value, RuntimeError> {
        let Some(spec) = self.model.form_spec(form) else {
            return Err(RuntimeError::vba(9, format!("UserForm '{form}' not found")));
        };
        self.load_form(form)?;
        self.model.form_state_mut(form).visible = true;
        let response = self.bridge_form_show(form, spec)?;
        let (_, changed) =
            self.model
                .apply_form_response(form, &response)
                .map_err(|(code, message)| RuntimeError::Unsupported {
                    code,
                    feature: format!("UserForm.{form}"),
                    detail: message,
                })?;
        if !response.cancelled {
            for field in changed {
                self.invoke_form_handler(form, &format!("{field}_Change"))?;
            }
            self.invoke_form_handler(form, "UserForm_Click")?;
        }
        Ok(Value::Empty)
    }

    fn call_clipboard_method(
        &mut self,
        method: &str,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        use crate::capability::{CapabilityResult, ClipboardData, ClipboardOperation};
        let lower = method.to_ascii_lowercase();
        let result = match lower.as_str() {
            "gettext" | "getfromclipboard" => {
                self.bridge_clipboard(ClipboardOperation::ReadText)?
            }
            "settext" => {
                let text = match args.first().and_then(|arg| arg.value.as_ref()) {
                    Some(value) => value.to_vba_string().map_err(RuntimeError::from)?,
                    None => String::new(),
                };
                self.bridge_clipboard(ClipboardOperation::WriteText(text))?
            }
            "putinclipboard" => self.bridge_clipboard(ClipboardOperation::ReadText)?,
            "getdata" => self.bridge_clipboard(ClipboardOperation::ReadBytes)?,
            "setdata" => {
                let value = args.first().and_then(|arg| arg.value.as_ref());
                let bytes = match value {
                    Some(Value::String(text)) => text.as_bytes().to_vec(),
                    Some(Value::Array(_)) => crate::object_model::array_to_bytes(
                        args.first()
                            .and_then(|arg| arg.value.as_ref())
                            .unwrap_or(&Value::Empty),
                    )
                    .map_err(crate::object_model::ObjectError::into_runtime)?,
                    Some(other) => other
                        .to_vba_string()
                        .map_err(RuntimeError::from)?
                        .into_bytes(),
                    None => Vec::new(),
                };
                self.bridge_clipboard(ClipboardOperation::WriteBytes(bytes))?
            }
            "clear" => self.bridge_clipboard(ClipboardOperation::WriteText(String::new()))?,
            _ => {
                return Err(RuntimeError::Unsupported {
                    code: "vba.object.unsupported_member",
                    feature: format!("Clipboard.{method}"),
                    detail: "Clipboard method is not supported by the sandbox bridge".to_string(),
                });
            }
        };
        match result {
            CapabilityResult::Clipboard(ClipboardData { text, bytes }) => match lower.as_str() {
                "gettext" | "getfromclipboard" | "putinclipboard" => {
                    Ok(Value::String(text.unwrap_or_default()))
                }
                "getdata" => {
                    if let Some(bytes) = bytes {
                        let elements: Vec<Value> = bytes.into_iter().map(Value::Byte).collect();
                        Ok(Value::Array(Rc::new(RefCell::new(
                            VbaArray::from_elements(elements, VbaType::Byte),
                        ))))
                    } else {
                        Ok(Value::Empty)
                    }
                }
                _ => Ok(Value::Empty),
            },
            CapabilityResult::Denied { code, detail } => Err(RuntimeError::Denied {
                code: "vba.capability.clipboard_denied",
                construct: "Clipboard".to_string(),
                detail: format!("{code}: {detail}"),
            }),
            CapabilityResult::Timeout { detail } => Err(RuntimeError::Unsupported {
                code: "vba.capability.timeout",
                feature: "Clipboard".to_string(),
                detail,
            }),
            _ => Ok(Value::Empty),
        }
    }

    fn eval_call_args(
        &mut self,
        frame: &mut Frame,
        args: &[crate::ast::Arg],
    ) -> Result<Vec<crate::object_model::CallArg>, RuntimeError> {
        let prepared = self.prepare_args(frame, args)?;
        Ok(prepared
            .into_iter()
            .map(|arg| crate::object_model::CallArg {
                name: arg.name,
                value: arg.value,
            })
            .collect())
    }

    fn host_object_from_value(value: &Value) -> Option<usize> {
        match value {
            Value::Object(Some(ObjectRef::HostObject(id))) => Some(*id),
            _ => None,
        }
    }

    fn call_host_object_method(
        &mut self,
        id: usize,
        name: Option<&str>,
        args: &[crate::object_model::CallArg],
    ) -> Result<Value, RuntimeError> {
        let Some(mut object) = self.model.object(id).cloned() else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let range_mutation: Option<(String, teburu_core::RangeRef)> = match (&object, name) {
            (crate::object_model::HostObject::Range(range), Some(method))
                if method.eq_ignore_ascii_case("clearcontents")
                    || method.eq_ignore_ascii_case("clear")
                    || method.eq_ignore_ascii_case("replace") =>
            {
                Some((range.sheet.clone(), range.primary()))
            }
            _ => None,
        };
        let calc_sheet: Option<String> = match (&object, name) {
            (crate::object_model::HostObject::Worksheet { name: sheet }, Some(method))
                if method.eq_ignore_ascii_case("calculate") =>
            {
                Some(sheet.clone())
            }
            (crate::object_model::HostObject::Application, Some(method))
                if method.eq_ignore_ascii_case("calculate")
                    || method.eq_ignore_ascii_case("calculatefull") =>
            {
                Some(self.model.active_sheet_name())
            }
            _ => None,
        };
        let result = match (&object, name) {
            (crate::object_model::HostObject::Application, Some(method)) => {
                let lower = method.to_ascii_lowercase();
                if lower == "run" {
                    let result = self.call_application_run(args);
                    if let Some(slot) = self.model.object_mut(id) {
                        *slot = object;
                    }
                    return result;
                }
                if lower == "getopenfilename" || lower == "getsaveasfilename" {
                    let result = self.call_application_picker(&lower, args);
                    if let Some(slot) = self.model.object_mut(id) {
                        *slot = object;
                    }
                    return result;
                }
                if lower == "intersect" || lower == "union" {
                    let result = self.call_application_range_set(&lower, args);
                    if let Some(slot) = self.model.object_mut(id) {
                        *slot = object;
                    }
                    return result;
                }
                crate::object_model::call_method(&mut self.model, &mut object, Some(method), args)
            }
            (crate::object_model::HostObject::FileSystemObject, Some(method)) => {
                let result = self.call_fso_method(&mut object, method, args);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                return result;
            }
            (crate::object_model::HostObject::TextStream(_), Some(method))
                if method.eq_ignore_ascii_case("close") =>
            {
                let result = self.call_text_stream_close(&mut object);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                return result;
            }
            (crate::object_model::HostObject::XmlHttp(_), Some(method))
                if method.eq_ignore_ascii_case("send") =>
            {
                let result = self.call_xmlhttp_send(&mut object, args);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                return result;
            }
            (crate::object_model::HostObject::AdoStream(_), Some(method))
                if method.eq_ignore_ascii_case("savetofile")
                    || method.eq_ignore_ascii_case("loadfromfile") =>
            {
                let result = self.call_ado_stream_file(&mut object, method, args);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                return result;
            }
            (crate::object_model::HostObject::Form { name }, Some(method))
                if method.eq_ignore_ascii_case("show") =>
            {
                let form_name = name.clone();
                let result = self.call_form_show(&form_name);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                return result;
            }
            (crate::object_model::HostObject::ClipboardObject, Some(method)) => {
                let result = self.call_clipboard_method(method, args);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                return result;
            }
            (crate::object_model::HostObject::Dictionary(_), None) => {
                crate::object_model::call_method(&mut self.model, &mut object, None, args)
            }
            _ => crate::object_model::call_method(&mut self.model, &mut object, name, args),
        };
        if let Some(slot) = self.model.object_mut(id) {
            *slot = object;
        }
        let mapped = result.map_err(crate::object_model::ObjectError::into_runtime)?;
        if let Some((sheet, range)) = range_mutation
            && !matches!(mapped, Value::Bool(false))
        {
            self.notify_sheet_change(&sheet, range);
        }
        if let Some(sheet) = calc_sheet {
            self.notify_sheet_calculate(&sheet);
        }
        Ok(mapped)
    }

    fn eval_host_name_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        lower: &str,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let _ = span;
        if !self.model.is_enabled() {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: name.to_string(),
                detail: "host/application object model is disabled; call Interpreter::enable_object_model".to_string(),
            });
        }
        match lower {
            "range" => {
                let values = self.eval_builtin_args(frame, args)?;
                let Some(Value::String(reference)) = values.first() else {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Range requires a reference string",
                    ));
                };
                let active = self.model.active_sheet_name();
                let areas = crate::object_model::parse_range_reference(&active, reference)
                    .map_err(crate::object_model::ObjectError::into_runtime)?;
                let mut sheet = active.clone();
                let mut ranges = Vec::new();
                for (area_sheet, range) in areas {
                    let resolved = self.model.resolve_sheet(&area_sheet).ok_or_else(|| {
                        RuntimeError::vba(1004, format!("worksheet '{area_sheet}' not found"))
                    })?;
                    if ranges.is_empty() {
                        sheet = resolved;
                    } else if resolved != sheet {
                        return Err(RuntimeError::vba(
                            1004,
                            "multi-sheet Range references are not supported".to_string(),
                        ));
                    }
                    ranges.push(range);
                }
                let object =
                    crate::object_model::HostObject::Range(crate::object_model::RangeObject {
                        sheet,
                        areas: ranges,
                        axis: crate::object_model::RangeAxis::None,
                    });
                let index = self.model.alloc(object);
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
            "cells" => {
                let values = self.eval_builtin_args(frame, args)?;
                if values.len() != 2 {
                    return Err(RuntimeError::vba(
                        error_number::WRONG_ARGUMENT_COUNT,
                        "Cells requires row and column arguments".to_string(),
                    ));
                }
                let row = values[0]
                    .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                    .map_err(RuntimeError::from)?;
                let col = values[1]
                    .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                    .map_err(RuntimeError::from)?;
                let sheet = self.model.active_sheet_name();
                let call_args = [
                    crate::object_model::CallArg::positional(Value::Long(row as i32)),
                    crate::object_model::CallArg::positional(Value::Long(col as i32)),
                ];
                let worksheet = self
                    .model
                    .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
                let result = self.call_host_object_method(worksheet, Some("cells"), &call_args)?;
                Ok(result)
            }
            "sheets" | "worksheets" | "workbooks" | "names" => {
                let Some(value) = self.allocate_builtin_object(lower) else {
                    return Err(RuntimeError::Unsupported {
                        code: "vba.runtime.unsupported_host_object",
                        feature: name.to_string(),
                        detail: "collection host object is unavailable".to_string(),
                    });
                };
                let Some(id) = Self::host_object_from_value(&value) else {
                    return Ok(value);
                };
                if args.is_empty() {
                    return Ok(value);
                }
                let call_args = self.eval_call_args(frame, args)?;
                self.call_host_object_method(id, None, &call_args)
            }
            "load" => {
                let values = self.eval_builtin_args(frame, args)?;
                let form_name = self.form_name_from_value(values.first())?;
                self.load_form(&form_name)?;
                Ok(Value::Empty)
            }
            "unload" => {
                let values = self.eval_builtin_args(frame, args)?;
                let form_name = self.form_name_from_value(values.first())?;
                self.unload_form(&form_name)?;
                Ok(Value::Empty)
            }
            _ => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: name.to_string(),
                detail: "host object call is not supported".to_string(),
            }),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    fn eval_member_call(
        &mut self,
        frame: &mut Frame,
        object_expr: &Expr,
        name: &str,
        bang: bool,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        if let Some(module_idx) = self.module_qualifier(frame, object_expr) {
            let lower = name.to_ascii_lowercase();
            let module = self.program.modules[module_idx].clone();
            if let Some(group) = module.methods.get(&lower)
                && let Some(index) = select_procedure_from_group(group, allow_sub)
            {
                let proc = self.program.procedures[index].clone();
                if module_idx != frame.module_idx && proc.visibility == Visibility::Private {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!(
                            "procedure '{}' is private to module '{}'",
                            name, module.name
                        ),
                    ));
                }
                let this_obj = if module_idx == frame.module_idx {
                    frame.this_obj.clone()
                } else {
                    None
                };
                let prepared = self.prepare_args(frame, args)?;
                let result = self.invoke_procedure(index, &prepared, this_obj)?;
                self.check_string_value(&result)?;
                return Ok(result);
            }
            // Module-qualified array/variable call.
            if let Some(global) = module
                .globals
                .iter()
                .find(|global| global.name_lower == lower)
            {
                if module_idx != frame.module_idx && global.visibility == Visibility::Private {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("member '{}' is private to module '{}'", name, module.name),
                    ));
                }
                if let Some(cell) = self
                    .module_state
                    .get(module_idx)
                    .and_then(|state| state.vars.get(&lower))
                {
                    let value = cell.borrow().clone();
                    return self.apply_value_call(frame, &value, args, span);
                }
            }
            if let Some(q) = module.constants.get(&lower) {
                let value = q.0.clone();
                return self.apply_value_call(frame, &value, args, span);
            }
            if let Some(sheet) = self.sheet_for_module(module_idx) {
                let worksheet = self
                    .model
                    .alloc(crate::object_model::HostObject::Worksheet { name: sheet });
                let call_args = self.eval_call_args(frame, args)?;
                return self.call_host_object_method(worksheet, Some(name), &call_args);
            }
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("module '{}' has no procedure '{}'", module.name, name),
            ));
        }
        let object_value = self.eval_expr(frame, object_expr)?;
        self.eval_value_member_call(frame, &object_value, name, bang, args, span, allow_sub)
    }

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn eval_value_member_call(
        &mut self,
        frame: &mut Frame,
        object: &Value,
        name: &str,
        bang: bool,
        args: &[crate::ast::Arg],
        span: Span,
        allow_sub: bool,
    ) -> Result<Value, RuntimeError> {
        match object {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let call_args = self.eval_call_args(frame, args)?;
                let _ = (bang, span, allow_sub);
                self.call_host_object_method(*id, Some(name), &call_args)
            }
            Value::Object(Some(ObjectRef::Err)) => self.err_object_call(frame, name, args),
            Value::Object(Some(ObjectRef::Collection(id))) => {
                self.collection_call(frame, *id, name, args)
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_ref = ObjectRef::Class(*id);
                let module_idx = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let lower = name.to_ascii_lowercase();
                if bang {
                    let field_value = match self.objects.get(*id) {
                        Some(ObjectSlot::Class(instance)) => instance
                            .fields
                            .get(&lower)
                            .map(|cell| cell.borrow().clone()),
                        _ => None,
                    };
                    if let Some(value) = field_value {
                        return self.apply_value_call(frame, &value, args, span);
                    }
                }
                let group = self.class_method_group_with_implements(module_idx, &lower);
                if let Some(group) = group {
                    let chosen = if allow_sub {
                        select_procedure_from_group(&group, true)
                    } else {
                        group.function().or_else(|| group.getter())
                    };
                    if let Some(index) = chosen {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, *id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("member '{name}' is private"),
                            ));
                        }
                        if !allow_sub && proc.kind == ProcedureKind::Sub {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("Sub '{name}' cannot be used in an expression"),
                            ));
                        }
                        let prepared = self.prepare_args(frame, args)?;
                        let result = self.invoke_procedure(index, &prepared, Some(object_ref))?;
                        self.check_string_value(&result)?;
                        return Ok(result);
                    }
                }
                // Field holding array/collection/class default property.
                let field_value = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => {
                        let field = instance.fields.get(&lower).map(|cell| {
                            (
                                Rc::clone(cell),
                                instance
                                    .field_visibility
                                    .get(&lower)
                                    .copied()
                                    .unwrap_or(Visibility::Private),
                            )
                        });
                        if let Some((cell, visibility)) = field {
                            if !self.class_member_accessible(frame, module_idx, visibility, *id) {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_UNSUPPORTED,
                                    format!("field '{name}' is private"),
                                ));
                            }
                            Some(self.read_binding(frame, &cell, &lower, Some(module_idx))?)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(value) = field_value {
                    return self.apply_value_call(frame, &value, args, span);
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no method or property '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let field = udt
                    .borrow()
                    .fields
                    .get(&name.to_ascii_lowercase())
                    .map(|f| f.value.clone());
                if let Some(value) = field {
                    return self.apply_value_call(frame, &value, args, span);
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("UDT has no method '{name}'"),
                ))
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                format!("value has no method '{name}'"),
            )),
        }
    }

    fn err_object_call(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "clear" => {
                if !args.is_empty() {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.err = ErrState::default();
                Ok(Value::Empty)
            }
            "raise" => {
                let values = self.eval_builtin_args(frame, args)?;
                if values.is_empty() || values.len() > 5 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                let number =
                    values[0].to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                let source = match values.get(1) {
                    Some(Value::Empty | Value::Missing) | None => None,
                    Some(value) => {
                        let text = value.to_vba_string()?;
                        if text.is_empty() { None } else { Some(text) }
                    }
                };
                let description = match values.get(2) {
                    Some(Value::Empty | Value::Missing) | None => None,
                    Some(value) => {
                        let text = value.to_vba_string()?;
                        if text.is_empty() { None } else { Some(text) }
                    }
                };
                if let Some(help_file) = values.get(3) {
                    self.err.help_file = help_file.to_vba_string()?;
                }
                if let Some(help_context) = values.get(4) {
                    self.err.help_context = help_context
                        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))?
                        as i32;
                }
                Err(RuntimeError::Vba {
                    number,
                    description: description.unwrap_or_else(|| vba_error_description(number)),
                    source,
                })
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("Err object has no method '{name}'"),
            )),
        }
    }

    fn collection_call(
        &mut self,
        frame: &mut Frame,
        id: usize,
        name: &str,
        args: &[crate::ast::Arg],
    ) -> Result<Value, RuntimeError> {
        let lower = name.to_ascii_lowercase();
        let values = self.eval_builtin_args(frame, args)?;
        match lower.as_str() {
            "item" => {
                if values.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_get(id, &values[0])
            }
            "add" => {
                if values.is_empty() || values.len() > 4 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_add(id, &values)
            }
            "remove" => {
                if values.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                let position = self.collection_position(id, &values[0])?;
                let Some(ObjectSlot::Collection(collection)) = self.objects.get_mut(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                collection.entries.remove(position);
                Ok(Value::Empty)
            }
            "count" => {
                if !values.is_empty() {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                let Some(ObjectSlot::Collection(collection)) = self.objects.get(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                Ok(Value::Long(collection.entries.len() as i32))
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("Collection has no method '{name}'"),
            )),
        }
    }

    fn collection_position(&self, id: usize, key: &Value) -> Result<usize, RuntimeError> {
        let Some(ObjectSlot::Collection(collection)) = self.objects.get(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        if let Value::String(text) = key {
            let lower = text.to_lowercase();
            collection
                .entries
                .iter()
                .position(|entry| {
                    entry
                        .key
                        .as_ref()
                        .is_some_and(|key| key.to_lowercase() == lower)
                })
                .ok_or_else(|| {
                    RuntimeError::vba(
                        error_number::SUBSCRIPT_OUT_OF_RANGE,
                        format!("Collection key '{text}' not found"),
                    )
                })
        } else {
            let index = key.to_rounded_i64(1, i128::from(i32::MAX))?;
            if index <= 0 || (index as usize) > collection.entries.len() {
                return Err(RuntimeError::vba_error(
                    error_number::SUBSCRIPT_OUT_OF_RANGE,
                ));
            }
            Ok(index as usize - 1)
        }
    }

    fn collection_get(&self, id: usize, key: &Value) -> Result<Value, RuntimeError> {
        let position = self.collection_position(id, key)?;
        let Some(ObjectSlot::Collection(collection)) = self.objects.get(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        Ok(collection.entries[position].item.clone())
    }

    fn collection_add(&mut self, id: usize, values: &[Value]) -> Result<Value, RuntimeError> {
        let item = values[0].clone();
        let key = match values.get(1) {
            Some(Value::Empty | Value::Missing) | None => None,
            Some(value) => {
                let text = value.to_vba_string()?;
                if text.is_empty() { None } else { Some(text) }
            }
        };
        if let Some(key) = &key
            && let Some(ObjectSlot::Collection(collection)) = self.objects.get(id)
            && collection.entries.iter().any(|entry| {
                entry
                    .key
                    .as_ref()
                    .is_some_and(|k| k.eq_ignore_ascii_case(key))
            })
        {
            return Err(RuntimeError::vba_error(error_number::COLLECTION_KEY_EXISTS));
        }
        let len = match self.objects.get(id) {
            Some(ObjectSlot::Collection(collection)) => collection.entries.len(),
            _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
        };
        let mut insert_at = len;
        if let Some(before) = values.get(2) {
            if !matches!(before, Value::Empty | Value::Missing) {
                insert_at = self.collection_position(id, before)?;
            }
        } else if let Some(after) = values.get(3)
            && !matches!(after, Value::Empty | Value::Missing)
        {
            insert_at = self.collection_position(id, after)? + 1;
        }
        if len >= self.limits.max_collection_items {
            return Err(RuntimeError::Unsupported {
                code: "vba.runtime.collection_limit_exceeded",
                feature: "Collection".to_string(),
                detail: format!(
                    "Collection exceeds limit {}",
                    self.limits.max_collection_items
                ),
            });
        }
        let Some(ObjectSlot::Collection(collection)) = self.objects.get_mut(id) else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        collection.entries.insert(
            insert_at.min(collection.entries.len()),
            CollectionEntry { key, item },
        );
        Ok(Value::Empty)
    }

    fn apply_value_call(
        &mut self,
        frame: &mut Frame,
        value: &Value,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match value {
            Value::Array(array) => {
                let indices = self.eval_index_args(frame, args)?;
                let array_ref = array.borrow();
                Ok(array_ref.get(&indices)?)
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let values = self.eval_builtin_args(frame, args)?;
                if values.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_get(*id, &values[0])
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let module_idx = match self.objects.get(*id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                if let Some(getter) = self.default_property_getter(module_idx) {
                    let prepared = self.prepare_args(frame, args)?;
                    return self.invoke_procedure(getter, &prepared, Some(ObjectRef::Class(*id)));
                }
                let _ = span;
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    "object has no default property",
                ))
            }
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_host_object",
                feature: host.clone(),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let call_args = self.eval_call_args(frame, args)?;
                let _ = span;
                self.call_host_object_method(id, None, &call_args)
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Error(_) => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "error value cannot be called",
            )),
            _ => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "value is not callable",
            )),
        }
    }

    pub(crate) fn assign_target(
        &mut self,
        frame: &mut Frame,
        target: &Expr,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match &target.kind {
            ExprKind::Name { name, suffix } => {
                let lower = name.to_ascii_lowercase();
                let cell = self.resolve_variable_cell(frame, name, *suffix, true)?;
                let ty = self.variable_type(frame, &lower);
                let old = cell.borrow().clone();
                let stored = self.convert_assignment_value(value, &ty, set)?;
                self.check_string_value(&stored)?;
                *cell.borrow_mut() = stored.clone();
                if set && !frame.locals.contains_key(&lower) {
                    let owner = match frame.this_obj {
                        Some(ObjectRef::Class(id)) => Some(id),
                        _ => None,
                    };
                    self.update_event_sink_for_variable(owner, frame.module_idx, &lower, &stored);
                }
                if set
                    && let Value::Object(Some(old_ref @ ObjectRef::Class(_))) = &old
                    && !matches!(&stored, Value::Object(Some(new_ref)) if new_ref == old_ref)
                {
                    self.maybe_terminate_object(old_ref, frame)?;
                }
                Ok(())
            }
            ExprKind::Member { object, name, bang } => {
                if let Some(module_idx) = self.module_qualifier(frame, object) {
                    match self.assign_module_member(frame, module_idx, name, value.clone(), set) {
                        Ok(()) => return Ok(()),
                        Err(error) => {
                            if let Some(sheet) = self.sheet_for_module(module_idx) {
                                let worksheet =
                                    self.model
                                        .alloc(crate::object_model::HostObject::Worksheet {
                                            name: sheet,
                                        });
                                let base = Value::Object(Some(ObjectRef::HostObject(worksheet)));
                                return self
                                    .assign_member_value(frame, &base, name, *bang, value, set);
                            }
                            return Err(error);
                        }
                    }
                }
                if !set && let Some(lvalue) = self.try_lvalue(frame, target)? {
                    if value.is_object() {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            "object assignment requires Set",
                        ));
                    }
                    let _ = bang;
                    return lvalue.set(value);
                }
                let base = self.eval_expr(frame, object)?;
                self.assign_member_value(frame, &base, name, *bang, value, set)
            }
            ExprKind::WithMember { name, bang } => {
                let base = frame
                    .with_stack
                    .last()
                    .cloned()
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                self.assign_member_value(frame, &base, name, *bang, value, set)
            }
            ExprKind::Call { callee, args } => self.assign_indexed(frame, callee, args, value, set),
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "invalid assignment target",
            )),
        }
    }

    fn convert_assignment_value(
        &self,
        value: Value,
        ty: &VbaType,
        set: bool,
    ) -> Result<Value, RuntimeError> {
        if set {
            match value {
                Value::Object(_) => {}
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_REQUIRED,
                        "Set requires an object or Nothing",
                    ));
                }
            }
            match ty {
                VbaType::Object | VbaType::Variant | VbaType::Empty => Ok(value),
                _ => Err(RuntimeError::vba(
                    error_number::OBJECT_REQUIRED,
                    "target variable is not an object variable",
                )),
            }
        } else {
            if value.is_object() {
                return Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    "object assignment requires Set",
                ));
            }
            convert_for_slot(value, ty)
        }
    }

    fn assign_module_member(
        &mut self,
        frame: &Frame,
        module_idx: usize,
        name: &str,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        let lower = name.to_ascii_lowercase();
        let module = self.program.modules[module_idx].clone();
        let Some(global) = module
            .globals
            .iter()
            .find(|global| global.name_lower == lower)
        else {
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("module '{}' has no variable '{}'", module.name, name),
            ));
        };
        if module_idx != frame.module_idx && global.visibility == Visibility::Private {
            return Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("variable '{}' is private to module '{}'", name, module.name),
            ));
        }
        if module.kind == ModuleKind::Class {
            return Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "class field assignment requires an object instance",
            ));
        }
        let ty = if global.is_array {
            VbaType::Array(Box::new(global.ty.clone()))
        } else {
            global.ty.clone()
        };
        let Some(cell) = self
            .module_state
            .get(module_idx)
            .and_then(|state| state.vars.get(&lower))
            .cloned()
        else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let stored = self.convert_assignment_value(value, &ty, set)?;
        *cell.borrow_mut() = stored.clone();
        if set {
            self.update_event_sink_for_variable(None, module_idx, &lower, &stored);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "long validation/dispatch flow is clearer kept together"
    )]
    fn assign_member_value(
        &mut self,
        frame: &mut Frame,
        object: &Value,
        name: &str,
        bang: bool,
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match object {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let Some(mut object) = self.model.object(id).cloned() else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                let range_mutation = if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "value" | "value2" | "formula" | "formula2"
                ) {
                    match &object {
                        crate::object_model::HostObject::Range(range) => {
                            Some((range.sheet.clone(), range.primary()))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let result =
                    crate::object_model::set_member(&mut self.model, &mut object, name, value)
                        .map_err(crate::object_model::ObjectError::into_runtime);
                if let Some(slot) = self.model.object_mut(id) {
                    *slot = object;
                }
                let _ = (bang, set);
                result?;
                if let Some((sheet, range)) = range_mutation {
                    self.notify_sheet_change(&sheet, range);
                }
                Ok(())
            }
            Value::Object(Some(ObjectRef::Err)) => {
                if set {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        "cannot Set a property on Err",
                    ));
                }
                match name.to_ascii_lowercase().as_str() {
                    "number" => {
                        self.err.number = value
                            .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))?
                            as i32;
                        Ok(())
                    }
                    "description" => {
                        self.err.description = value.to_vba_string()?;
                        Ok(())
                    }
                    "source" => {
                        self.err.source = value.to_vba_string()?;
                        Ok(())
                    }
                    "helpfile" => {
                        self.err.help_file = value.to_vba_string()?;
                        Ok(())
                    }
                    "helpcontext" => {
                        self.err.help_context = value
                            .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))?
                            as i32;
                        Ok(())
                    }
                    "lastdllerror" => {
                        self.err.last_dll_error = value
                            .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))?
                            as i32;
                        Ok(())
                    }
                    _ => Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Err has no writable property '{name}'"),
                    )),
                }
            }
            Value::Object(Some(ObjectRef::Collection(_))) => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "Collection properties are read-only; use Add/Remove",
            )),
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_id = *id;
                let module_idx = match self.objects.get(object_id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let lower = name.to_ascii_lowercase();
                let group = self.program.modules[module_idx]
                    .methods
                    .get(&lower)
                    .cloned();
                if let Some(group) = group {
                    let index = if set { group.setter() } else { group.letter() };
                    if let Some(index) = index {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, object_id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("property '{name}' is private"),
                            ));
                        }
                        let prepared = vec![PreparedArg {
                            name: None,
                            value: Some(value),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        }];
                        let _ = self.invoke_procedure(
                            index,
                            &prepared,
                            Some(ObjectRef::Class(object_id)),
                        )?;
                        return Ok(());
                    }
                    if !set && group.getter().is_some() {
                        return Err(RuntimeError::vba(
                            451,
                            format!("property '{name}' is read-only (Property Let not defined)"),
                        ));
                    }
                    if set && group.getter().is_some() {
                        return Err(RuntimeError::vba(
                            451,
                            format!("property '{name}' has no Property Set procedure"),
                        ));
                    }
                }
                let field = match self.objects.get(object_id) {
                    Some(ObjectSlot::Class(instance)) => instance
                        .fields
                        .get(&lower)
                        .map(|cell| {
                            (
                                Rc::clone(cell),
                                instance.field_types.get(&lower).cloned(),
                                instance.field_visibility.get(&lower).copied(),
                            )
                        })
                        .map(|(cell, ty, visibility)| {
                            let ty = ty.unwrap_or(VbaType::Variant);
                            let visibility = visibility.unwrap_or(Visibility::Private);
                            (cell, ty, visibility)
                        }),
                    _ => None,
                };
                if let Some((cell, ty, visibility)) = field {
                    if !self.class_member_accessible(frame, module_idx, visibility, object_id) {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("field '{name}' is private"),
                        ));
                    }
                    let old = cell.borrow().clone();
                    let stored = self.convert_assignment_value(value, &ty, set)?;
                    self.check_string_value(&stored)?;
                    *cell.borrow_mut() = stored.clone();
                    if set {
                        self.update_event_sink_for_variable(
                            Some(object_id),
                            module_idx,
                            &lower,
                            &stored,
                        );
                    }
                    if set
                        && let Value::Object(Some(old_ref @ ObjectRef::Class(_))) = &old
                        && !matches!(&stored, Value::Object(Some(new_ref)) if new_ref == old_ref)
                    {
                        self.maybe_terminate_object(old_ref, frame)?;
                    }
                    return Ok(());
                }
                let _ = bang;
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no writable member '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let lower = name.to_ascii_lowercase();
                let ty = {
                    let borrowed = udt.borrow();
                    let Some(field) = borrowed.fields.get(&lower) else {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("UDT '{}' has no field '{}'", borrowed.type_name, name),
                        ));
                    };
                    field.field_type.clone()
                };
                let stored = self.convert_assignment_value(value, &ty, set)?;
                if let Some(field) = udt.borrow_mut().fields.get_mut(&lower) {
                    field.value = stored;
                }
                Ok(())
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                format!("value has no writable member '{name}'"),
            )),
        }
    }

    fn assign_indexed(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        args: &[crate::ast::Arg],
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match &callee.kind {
            ExprKind::Name { name, .. } => {
                let lower = name.to_ascii_lowercase();
                let Some(cell) = self.find_variable_cell(frame, &lower) else {
                    if self.is_constant_name(frame, &lower)
                        || self.program.modules[frame.module_idx].options.explicit
                    {
                        return Err(RuntimeError::UndefinedName { name: name.clone() });
                    }
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        "invalid indexed assignment target",
                    ));
                };
                let array_ref = match &*cell.borrow() {
                    Value::Array(array) => Some(Rc::clone(array)),
                    _ => None,
                };
                let Some(array_ref) = array_ref else {
                    let cell_value = cell.borrow().clone();
                    match cell_value {
                        Value::Object(Some(ObjectRef::Collection(_))) => {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                "Collection items are read-only; use Add/Remove",
                            ));
                        }
                        Value::Object(Some(ObjectRef::Class(id))) => {
                            let module_idx = match self.objects.get(id) {
                                Some(ObjectSlot::Class(instance)) => instance.module_idx,
                                _ => {
                                    return Err(RuntimeError::vba_error(
                                        error_number::OBJECT_REQUIRED,
                                    ));
                                }
                            };
                            if let Some(index) = self.default_property_accessor(module_idx, set) {
                                let proc = self.program.procedures[index].clone();
                                if !self.proc_accessible(frame, module_idx, proc.visibility, id) {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        "default property is private",
                                    ));
                                }
                                let mut prepared = self.prepare_args(frame, args)?;
                                prepared.push(PreparedArg {
                                    name: None,
                                    value: Some(value),
                                    lvalue: None,
                                    span: Span::new(0, 0, 1, 1, 1, 1),
                                });
                                let _ = self.invoke_procedure(
                                    index,
                                    &prepared,
                                    Some(ObjectRef::Class(id)),
                                )?;
                                return Ok(());
                            }
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                "object has no default property for indexed assignment",
                            ));
                        }
                        Value::Object(Some(ObjectRef::HostObject(_))) => {
                            let call_args = self.eval_call_args(frame, args)?;
                            return self.assign_host_default_indexed(
                                &cell_value,
                                &call_args,
                                value,
                                set,
                            );
                        }
                        _ => {}
                    }
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        "indexed assignment target is not an array",
                    ));
                };
                let indices = self.eval_index_args(frame, args)?;
                let base_type = array_ref.borrow().base_type.clone();
                let stored = if set {
                    if !value.is_object() {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_REQUIRED,
                            "Set requires an object value",
                        ));
                    }
                    match base_type {
                        VbaType::Object | VbaType::Variant => value,
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_REQUIRED,
                                "array element is not an object",
                            ));
                        }
                    }
                } else if value.is_object() {
                    return Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        "object assignment requires Set",
                    ));
                } else if matches!(base_type, VbaType::Variant) {
                    value
                } else {
                    value.coerce_to(&base_type)?
                };
                self.check_string_value(&stored)?;
                array_ref.borrow_mut().set_raw(&indices, stored)?;
                Ok(())
            }
            ExprKind::Member { object, name, bang } => {
                if let Some(module_idx) = self.module_qualifier(frame, object) {
                    let lower = name.to_ascii_lowercase();
                    let module = self.program.modules[module_idx].clone();
                    let Some(global) = module
                        .globals
                        .iter()
                        .find(|global| global.name_lower == lower && global.is_array)
                    else {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("module '{}' has no array '{}'", module.name, name),
                        ));
                    };
                    if module_idx != frame.module_idx && global.visibility == Visibility::Private {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            "array is private",
                        ));
                    }
                    let Some(cell) = self
                        .module_state
                        .get(module_idx)
                        .and_then(|state| state.vars.get(&lower))
                        .cloned()
                    else {
                        return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                    };
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Rc::clone(array),
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                "module member is not an array",
                            ));
                        }
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let converted = if matches!(array_ref.borrow().base_type, VbaType::Variant) {
                        value
                    } else {
                        let base_type = array_ref.borrow().base_type.clone();
                        value.coerce_to(&base_type)?
                    };
                    self.check_string_value(&converted)?;
                    array_ref.borrow_mut().set_raw(&indices, converted)?;
                    return Ok(());
                }
                let base = self.eval_expr(frame, object)?;
                self.assign_value_member_indexed(frame, &base, name, *bang, args, value, set)
            }
            ExprKind::WithMember { name, bang } => {
                let base = frame
                    .with_stack
                    .last()
                    .cloned()
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_NOT_SET))?;
                self.assign_value_member_indexed(frame, &base, name, *bang, args, value, set)
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                "invalid indexed assignment target",
            )),
        }
    }

    fn assign_host_default_indexed(
        &mut self,
        base: &Value,
        args: &[crate::object_model::CallArg],
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        let Some(id) = Self::host_object_from_value(base) else {
            return Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "indexed assignment target is not a host object".to_string(),
            ));
        };
        let Some(mut object) = self.model.object(id).cloned() else {
            return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
        };
        let result =
            crate::object_model::set_default_indexed(&mut self.model, &mut object, args, value)
                .map_err(crate::object_model::ObjectError::into_runtime);
        if let Some(slot) = self.model.object_mut(id) {
            *slot = object;
        }
        let _ = set;
        result
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    fn assign_value_member_indexed(
        &mut self,
        frame: &mut Frame,
        base: &Value,
        name: &str,
        _bang: bool,
        args: &[crate::ast::Arg],
        value: Value,
        set: bool,
    ) -> Result<(), RuntimeError> {
        match base {
            Value::Object(Some(ObjectRef::Class(id))) => {
                let object_id = *id;
                let module_idx = match self.objects.get(object_id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let lower = name.to_ascii_lowercase();
                let group = self.program.modules[module_idx]
                    .methods
                    .get(&lower)
                    .cloned();
                if let Some(group) = group {
                    let index = if set { group.setter() } else { group.letter() };
                    if let Some(index) = index {
                        let proc = self.program.procedures[index].clone();
                        if !self.proc_accessible(frame, module_idx, proc.visibility, object_id) {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("property '{name}' is private"),
                            ));
                        }
                        let mut prepared = self.prepare_args(frame, args)?;
                        prepared.push(PreparedArg {
                            name: None,
                            value: Some(value),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        });
                        let _ = self.invoke_procedure(
                            index,
                            &prepared,
                            Some(ObjectRef::Class(object_id)),
                        )?;
                        return Ok(());
                    }
                }
                // Field array element assignment.
                let field = match self.objects.get(object_id) {
                    Some(ObjectSlot::Class(instance)) => instance.fields.get(&lower).map(|cell| {
                        (
                            Rc::clone(cell),
                            instance
                                .field_visibility
                                .get(&lower)
                                .copied()
                                .unwrap_or(Visibility::Private),
                        )
                    }),
                    _ => None,
                };
                if let Some((cell, visibility)) = field {
                    if !self.class_member_accessible(frame, module_idx, visibility, object_id) {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("field '{name}' is private"),
                        ));
                    }
                    let array_ref = match &*cell.borrow() {
                        Value::Array(array) => Rc::clone(array),
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                "field is not an array",
                            ));
                        }
                    };
                    let indices = self.eval_index_args(frame, args)?;
                    let base_type = array_ref.borrow().base_type.clone();
                    let stored = if set {
                        if !value.is_object() {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_REQUIRED,
                                "Set requires an object value",
                            ));
                        }
                        match base_type {
                            VbaType::Object | VbaType::Variant => value,
                            _ => {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_REQUIRED,
                                    "array element is not an object",
                                ));
                            }
                        }
                    } else if matches!(base_type, VbaType::Variant) {
                        value
                    } else {
                        value.coerce_to(&base_type)?
                    };
                    array_ref.borrow_mut().set_raw(&indices, stored)?;
                    return Ok(());
                }
                Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("object has no indexed property '{name}'"),
                ))
            }
            Value::Udt(udt) => {
                let lower = name.to_ascii_lowercase();
                let array_ref = {
                    let borrowed = udt.borrow();
                    let Some(field) = borrowed.fields.get(&lower) else {
                        return Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("UDT has no field '{name}'"),
                        ));
                    };
                    match &field.value {
                        Value::Array(array) => Rc::clone(array),
                        _ => {
                            return Err(RuntimeError::vba(
                                error_number::TYPE_MISMATCH,
                                "UDT field is not an array",
                            ));
                        }
                    }
                };
                let indices = self.eval_index_args(frame, args)?;
                let base_type = array_ref.borrow().base_type.clone();
                let stored = if matches!(base_type, VbaType::Variant) {
                    value
                } else {
                    value.coerce_to(&base_type)?
                };
                array_ref.borrow_mut().set_raw(&indices, stored)?;
                Ok(())
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                // Property-object default indexed assignment: `obj.Prop(args) = value`
                let Some(base_object) = self.model.object(*id).cloned() else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                let property = crate::object_model::get_member(&mut self.model, &base_object, name)
                    .map_err(crate::object_model::ObjectError::into_runtime)?;
                let call_args = self.eval_call_args(frame, args)?;
                let _ = (name, _bang);
                self.assign_host_default_indexed(&property, &call_args, value, set)
            }
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("value has no indexed member '{name}'"),
            )),
        }
    }

    fn execute_redim(
        &mut self,
        frame: &mut Frame,
        preserve: bool,
        decls: &[ReDimDecl],
        base: u8,
        _span: Span,
    ) -> Result<(), RuntimeError> {
        for decl in decls {
            let lower = decl.name.to_ascii_lowercase();
            let cell = self.resolve_variable_cell(frame, &decl.name, None, true)?;
            let mut new_bounds = Vec::with_capacity(decl.bounds.len());
            for bound in &decl.bounds {
                let lower_bound = match &bound.lower {
                    Some(expr) => {
                        let value = self.eval_expr(frame, expr)?;
                        value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32
                    }
                    None => i32::from(base),
                };
                let upper_value = self.eval_expr(frame, &bound.upper)?;
                let upper_bound =
                    upper_value.to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))? as i32;
                new_bounds.push(ArrayDim {
                    lower: lower_bound,
                    upper: upper_bound,
                });
            }
            // Array size limit check.
            let mut cells = 1usize;
            for dim in &new_bounds {
                if dim.upper < dim.lower {
                    return Err(RuntimeError::vba_error(
                        error_number::SUBSCRIPT_OUT_OF_RANGE,
                    ));
                }
                cells = cells
                    .checked_mul(dim.len())
                    .ok_or(RuntimeError::ArrayLimitExceeded {
                        cells: usize::MAX,
                        limit: self.limits.max_array_cells,
                    })?;
            }
            self.check_array_cells(cells)?;
            let is_fixed = frame.fixed_arrays.contains(&lower)
                || self.is_fixed_global(frame.module_idx, &lower);
            let current = cell.borrow().clone();
            match current {
                Value::Array(array_ref) => {
                    let base_type = array_ref.borrow().base_type.clone();
                    if array_ref.borrow().is_allocated() && is_fixed {
                        return Err(RuntimeError::vba_error(10));
                    }
                    if base_type != VbaType::Variant && false {
                        // no-op to keep clippy quiet about future type checks
                    }
                    let mut array = array_ref.borrow_mut();
                    if array.dims.is_empty() && preserve {
                        *array = VbaArray::new(new_bounds.clone(), array.base_type.clone())?;
                    } else {
                        array.redim(new_bounds.clone(), preserve, is_fixed)?;
                    }
                }
                Value::Empty => {
                    let ty = frame
                        .local_types
                        .get(&lower)
                        .cloned()
                        .unwrap_or(VbaType::Variant);
                    let base_type = match ty {
                        VbaType::Array(inner) => *inner,
                        VbaType::Variant => VbaType::Variant,
                        other => other,
                    };
                    let array = VbaArray::new(new_bounds, base_type)?;
                    *cell.borrow_mut() = array.pipe_array();
                }
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        format!("cannot ReDim '{}': not a dynamic array", decl.name),
                    ));
                }
            }
        }
        Ok(())
    }

    fn is_fixed_global(&self, module_idx: usize, lower: &str) -> bool {
        self.program.modules[module_idx]
            .globals
            .iter()
            .any(|global| {
                global.name_lower == lower && global.is_array && global.fixed_bounds.is_some()
            })
    }

    fn execute_erase(
        &mut self,
        frame: &mut Frame,
        targets: &[Expr],
        _span: Span,
    ) -> Result<(), RuntimeError> {
        for target in targets {
            let ExprKind::Name { name, .. } = &target.kind else {
                return Err(RuntimeError::vba(
                    error_number::TYPE_MISMATCH,
                    "Erase requires array variable names",
                ));
            };
            let lower = name.to_ascii_lowercase();
            let cell = self.resolve_variable_cell(frame, name, None, true)?;
            let is_fixed = frame.fixed_arrays.contains(&lower)
                || self.is_fixed_global(frame.module_idx, &lower);
            let current = cell.borrow().clone();
            match current {
                Value::Array(array_ref) => {
                    array_ref.borrow_mut().erase(is_fixed);
                }
                Value::Empty => {}
                _ => {
                    return Err(RuntimeError::vba(
                        error_number::TYPE_MISMATCH,
                        format!("Erase target '{name}' is not an array"),
                    ));
                }
            }
        }
        Ok(())
    }

    fn is_object_referenced(&self, target: &ObjectRef, frame: &Frame) -> bool {
        let matches_ref = |value: &Value| -> bool {
            matches!(value, Value::Object(Some(reference)) if reference == target)
        };
        for state in &self.module_state {
            for cell in state.vars.values() {
                if matches_ref(&cell.borrow()) {
                    return true;
                }
            }
        }
        for cell in self.static_locals.values() {
            if matches_ref(&cell.borrow()) {
                return true;
            }
        }
        for cell in frame.locals.values() {
            if matches_ref(&cell.borrow()) {
                return true;
            }
        }
        for value in &frame.with_stack {
            if matches_ref(value) {
                return true;
            }
        }
        for value in &frame.temps {
            if matches_ref(value) {
                return true;
            }
        }
        for slot in &self.objects {
            match slot {
                ObjectSlot::Class(instance) => {
                    for cell in instance.fields.values() {
                        if matches_ref(&cell.borrow()) {
                            return true;
                        }
                    }
                }
                ObjectSlot::Collection(collection) => {
                    for entry in &collection.entries {
                        if matches_ref(&entry.item) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn maybe_terminate_object(
        &mut self,
        object_ref: &ObjectRef,
        frame: &Frame,
    ) -> Result<(), RuntimeError> {
        let ObjectRef::Class(id) = object_ref else {
            return Ok(());
        };
        let (module_idx, already_terminated) = match self.objects.get(*id) {
            Some(ObjectSlot::Class(instance)) => (instance.module_idx, instance.terminated),
            _ => return Ok(()),
        };
        if already_terminated || self.is_object_referenced(&ObjectRef::Class(*id), frame) {
            return Ok(());
        }
        if let Some(ObjectSlot::Class(instance)) = self.objects.get_mut(*id) {
            instance.terminated = true;
            self.event_sinks
                .retain(|sink| sink.owner_instance != Some(*id) && sink.object_id != *id);
        }
        let group = self.program.modules[module_idx]
            .methods
            .get("class_terminate")
            .cloned();
        if let Some(group) = group
            && let Some(index) = group.sub().or_else(|| group.function())
        {
            let _ = self.invoke_procedure(index, &[], Some(ObjectRef::Class(*id)))?;
        }
        Ok(())
    }

    fn collect_iterable(&mut self, value: &Value) -> Result<Vec<Value>, RuntimeError> {
        match value {
            Value::Array(array) => Ok(array.borrow().elements.clone()),
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let Some(ObjectSlot::Collection(collection)) = self.objects.get(*id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                Ok(collection
                    .entries
                    .iter()
                    .map(|entry| entry.item.clone())
                    .collect())
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: host.clone(),
                detail: "For Each over host placeholders is not implemented".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let Some(object) = self.model.object(*id).cloned() else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                crate::object_model::collect_items(&mut self.model, &object)
                    .map_err(crate::object_model::ObjectError::into_runtime)
            }
            Value::Null => Err(RuntimeError::vba_error(error_number::INVALID_USE_OF_NULL)),
            Value::Empty | Value::Missing => Ok(Vec::new()),
            Value::Error(_) => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "cannot iterate over error value",
            )),
            _ => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "For Each requires an array or Collection",
            )),
        }
    }

    /// Implements `CallByName(Object, ProcName, CallType [, Args...])`.
    pub(crate) fn builtin_call_by_name(&mut self, args: &[Value]) -> Result<Value, RuntimeError> {
        use crate::object_model::{CallArg, ObjectError};
        if args.len() < 3 {
            return Err(RuntimeError::vba(
                error_number::WRONG_ARGUMENT_COUNT,
                "CallByName requires Object, ProcName, and CallType",
            ));
        }
        let proc_name = match &args[1] {
            Value::String(text) => text.clone(),
            Value::Empty | Value::Missing => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    "CallByName ProcName is missing",
                ));
            }
            other => other.to_vba_string()?,
        };
        let call_type = match &args[2] {
            Value::Empty | Value::Missing => {
                return Err(RuntimeError::vba(
                    error_number::ARGUMENT_NOT_OPTIONAL,
                    "CallByName CallType is missing",
                ));
            }
            other => other.to_rounded_i64(1, 8)?,
        };
        if !matches!(call_type, 1 | 2 | 4 | 8) {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("CallByName CallType {call_type} is not vbMethod/vbGet/vbLet/vbSet"),
            ));
        }
        let extra = &args[3..];
        let lower = proc_name.to_ascii_lowercase();
        let map_object_error = |error: ObjectError| match error {
            ObjectError::Unsupported {
                code: "vba.object.unsupported_member",
                feature,
                detail,
            } => RuntimeError::vba(
                error_number::OBJECT_UNSUPPORTED,
                format!("{feature}: {detail}"),
            ),
            other => other.into_runtime(),
        };
        match &args[0] {
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: format!("{host}.{proc_name}"),
                detail: "host object is not implemented in this slice".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let object = self
                    .model
                    .object(id)
                    .cloned()
                    .ok_or_else(|| RuntimeError::vba_error(error_number::OBJECT_REQUIRED))?;
                match call_type {
                    1 => {
                        let call_args: Vec<CallArg> = extra
                            .iter()
                            .map(|value| CallArg::positional(value.clone()))
                            .collect();
                        self.call_host_object_method(id, Some(&proc_name), &call_args)
                    }
                    2 => {
                        let mut object = object;
                        let value =
                            crate::object_model::get_member(&mut self.model, &object, &lower)
                                .map_err(map_object_error)?;
                        // Host member access may allocate handles internally;
                        // keep the object slot unchanged for read-only access.
                        let _ = &mut object;
                        Ok(value)
                    }
                    4 | 8 => {
                        let Some(value) = extra.first() else {
                            return Err(RuntimeError::vba(
                                error_number::ARGUMENT_NOT_OPTIONAL,
                                format!("CallByName {proc_name} requires a value argument"),
                            ));
                        };
                        let mut object = object;
                        let range_mutation = match &object {
                            crate::object_model::HostObject::Range(range)
                                if matches!(
                                    lower.as_str(),
                                    "value" | "value2" | "formula" | "formula2"
                                ) =>
                            {
                                Some((range.sheet.clone(), range.primary()))
                            }
                            _ => None,
                        };
                        crate::object_model::set_member(
                            &mut self.model,
                            &mut object,
                            &lower,
                            value.clone(),
                        )
                        .map_err(map_object_error)?;
                        if let Some(slot) = self.model.object_mut(id) {
                            *slot = object;
                        }
                        if let Some((sheet, range)) = range_mutation {
                            self.notify_sheet_change(&sheet, range);
                        }
                        Ok(Value::Empty)
                    }
                    _ => Err(RuntimeError::vba_error(error_number::INVALID_CALL)),
                }
            }
            Value::Object(Some(ObjectRef::Class(id))) => {
                let id = *id;
                let module_idx = match self.objects.get(id) {
                    Some(ObjectSlot::Class(instance)) => instance.module_idx,
                    _ => return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED)),
                };
                let field_info = match self.objects.get(id) {
                    Some(ObjectSlot::Class(instance)) => instance.fields.get(&lower).map(|cell| {
                        (
                            Rc::clone(cell),
                            instance
                                .field_types
                                .get(&lower)
                                .cloned()
                                .unwrap_or(VbaType::Variant),
                            instance
                                .field_visibility
                                .get(&lower)
                                .copied()
                                .unwrap_or(Visibility::Private),
                        )
                    }),
                    _ => None,
                };
                let group = self.class_method_group_with_implements(module_idx, &lower);
                let make_prepared = |values: &[Value]| -> Vec<PreparedArg> {
                    values
                        .iter()
                        .map(|value| PreparedArg {
                            name: None,
                            value: Some(value.clone()),
                            lvalue: None,
                            span: Span::new(0, 0, 1, 1, 1, 1),
                        })
                        .collect()
                };
                match call_type {
                    2 => {
                        if extra.is_empty()
                            && let Some((cell, _, visibility)) = &field_info
                        {
                            if *visibility == Visibility::Private {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_UNSUPPORTED,
                                    format!("member '{proc_name}' is private"),
                                ));
                            }
                            return Ok(cell.borrow().clone());
                        }
                        if let Some(group) = group {
                            let index = group.getter().or_else(|| group.function()).or_else(|| {
                                if extra.is_empty() {
                                    None
                                } else {
                                    group.getter().or_else(|| group.function())
                                }
                            });
                            if let Some(index) = index {
                                let proc = self.program.procedures[index].clone();
                                if proc.visibility == Visibility::Private {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        format!("member '{proc_name}' is private"),
                                    ));
                                }
                                return self.invoke_procedure(
                                    index,
                                    &make_prepared(extra),
                                    Some(ObjectRef::Class(id)),
                                );
                            }
                        }
                        if let Some((cell, _, visibility)) = &field_info {
                            if *visibility == Visibility::Private {
                                return Err(RuntimeError::vba(
                                    error_number::OBJECT_UNSUPPORTED,
                                    format!("member '{proc_name}' is private"),
                                ));
                            }
                            return self.apply_values_call(&cell.borrow().clone(), extra);
                        }
                        Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("object has no property or field '{proc_name}'"),
                        ))
                    }
                    1 => {
                        if let Some(group) = group {
                            let index = group
                                .function()
                                .or_else(|| group.sub())
                                .or_else(|| group.getter());
                            if let Some(index) = index {
                                let proc = self.program.procedures[index].clone();
                                if proc.visibility == Visibility::Private {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        format!("member '{proc_name}' is private"),
                                    ));
                                }
                                return self.invoke_procedure(
                                    index,
                                    &make_prepared(extra),
                                    Some(ObjectRef::Class(id)),
                                );
                            }
                        }
                        Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("object has no method '{proc_name}'"),
                        ))
                    }
                    4 | 8 => {
                        if let Some(group) = group {
                            let index = if call_type == 8 {
                                group.setter().or_else(|| group.letter())
                            } else {
                                group.letter().or_else(|| group.setter())
                            };
                            if let Some(index) = index {
                                let proc = self.program.procedures[index].clone();
                                if proc.visibility == Visibility::Private {
                                    return Err(RuntimeError::vba(
                                        error_number::OBJECT_UNSUPPORTED,
                                        format!("member '{proc_name}' is private"),
                                    ));
                                }
                                return self.invoke_procedure(
                                    index,
                                    &make_prepared(extra),
                                    Some(ObjectRef::Class(id)),
                                );
                            }
                        }
                        let Some((cell, ty, visibility)) = field_info else {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("object has no writable member '{proc_name}'"),
                            ));
                        };
                        if visibility == Visibility::Private {
                            return Err(RuntimeError::vba(
                                error_number::OBJECT_UNSUPPORTED,
                                format!("member '{proc_name}' is private"),
                            ));
                        }
                        let Some(value) = extra.first() else {
                            return Err(RuntimeError::vba(
                                error_number::ARGUMENT_NOT_OPTIONAL,
                                format!("CallByName {proc_name} requires a value argument"),
                            ));
                        };
                        let stored =
                            self.convert_assignment_value(value.clone(), &ty, call_type == 8)?;
                        *cell.borrow_mut() = stored.clone();
                        if call_type == 8 {
                            // Event sinks bind module-level variables only; class
                            // fields do not carry sink state.
                        }
                        Ok(Value::Empty)
                    }
                    _ => Err(RuntimeError::vba_error(error_number::INVALID_CALL)),
                }
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let id = *id;
                match call_type {
                    2 | 1 => match lower.as_str() {
                        "count" if extra.is_empty() => {
                            let Some(ObjectSlot::Collection(collection)) = self.objects.get(id)
                            else {
                                return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                            };
                            Ok(Value::Long(collection.entries.len() as i32))
                        }
                        "item" => {
                            if extra.len() != 1 {
                                return Err(RuntimeError::vba_error(
                                    error_number::WRONG_ARGUMENT_COUNT,
                                ));
                            }
                            self.collection_get(id, &extra[0])
                        }
                        _ => Err(RuntimeError::vba(
                            error_number::OBJECT_UNSUPPORTED,
                            format!("Collection has no member '{proc_name}'"),
                        )),
                    },
                    4 | 8 => Err(RuntimeError::vba(
                        error_number::OBJECT_UNSUPPORTED,
                        format!("Collection member '{proc_name}' is not assignable"),
                    )),
                    _ => Err(RuntimeError::vba_error(error_number::INVALID_CALL)),
                }
            }
            Value::Object(Some(ObjectRef::Err)) => match (call_type, lower.as_str()) {
                (2, "number") => Ok(Value::Long(self.err.number)),
                (2, "description") => Ok(Value::String(self.err.description.clone())),
                (2, "source") => Ok(Value::String(self.err.source.clone())),
                (1, "clear") if extra.is_empty() => {
                    self.err = ErrState::default();
                    Ok(Value::Empty)
                }
                _ => Err(RuntimeError::vba(
                    error_number::OBJECT_UNSUPPORTED,
                    format!("Err object has no callable member '{proc_name}'"),
                )),
            },
            _ => Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "CallByName requires an object",
            )),
        }
    }

    fn apply_values_call(&mut self, value: &Value, args: &[Value]) -> Result<Value, RuntimeError> {
        match value {
            Value::Array(array) => {
                let indices: Vec<i32> = args
                    .iter()
                    .map(|value| {
                        value
                            .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
                            .map(|number| number as i32)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(array.borrow().get(&indices)?)
            }
            Value::Object(Some(ObjectRef::Collection(id))) => {
                if args.len() != 1 {
                    return Err(RuntimeError::vba_error(error_number::WRONG_ARGUMENT_COUNT));
                }
                self.collection_get(*id, &args[0])
            }
            _ => Err(RuntimeError::vba_error(error_number::OBJECT_UNSUPPORTED)),
        }
    }

    fn dispatch_builtin(
        &mut self,
        frame: &Frame,
        original: &str,
        lower: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let compare = self.compare_mode(frame);
        crate::stdlib::dispatch_builtin(self, original, lower, args, span, compare)
    }

    pub(crate) fn class_name(&self, id: usize) -> Option<String> {
        match self.objects.get(id) {
            Some(ObjectSlot::Class(instance)) => Some(instance.class_name.clone()),
            _ => None,
        }
    }

    pub(crate) fn reseed_rng(&mut self, seed: u64) {
        self.rng.reseed(seed);
    }

    pub(crate) fn rng_next_single(&mut self) -> f32 {
        self.rng.next_single()
    }

    pub(crate) fn rng_last(&self) -> f32 {
        self.rng.last()
    }

    pub(crate) fn rng_negative_seed(&mut self, value: f32) -> f32 {
        self.rng.negative_seed(value)
    }
}

fn module_global_type(module: &CompiledModule, lower: &str) -> Option<VbaType> {
    module
        .globals
        .iter()
        .find(|global| global.name_lower == lower)
        .map(|global| {
            if global.is_array {
                VbaType::Array(Box::new(global.ty.clone()))
            } else {
                global.ty.clone()
            }
        })
}

fn select_procedure_from_group(group: &MethodGroup, allow_sub: bool) -> Option<usize> {
    if allow_sub {
        group
            .sub()
            .or_else(|| group.function())
            .or_else(|| group.getter())
    } else {
        group.function().or_else(|| group.getter())
    }
}

fn is_pure_member_base(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name { .. } | ExprKind::Me | ExprKind::WithMember { .. } => true,
        ExprKind::Member { object, .. } => is_pure_member_base(object),
        _ => false,
    }
}

fn is_pure_lvalue_expr(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name { .. } | ExprKind::WithMember { .. } => true,
        ExprKind::Member { object, .. } => is_pure_member_base(object),
        ExprKind::Call { callee, args } => {
            args.iter().all(|arg| {
                arg.name.is_none()
                    && arg
                        .value
                        .as_ref()
                        .is_some_and(|value| !contains_call_or_side_effect(value))
            }) && matches!(
                &callee.kind,
                ExprKind::Name { .. } | ExprKind::Member { .. } | ExprKind::WithMember { .. }
            )
        }
        _ => false,
    }
}

fn contains_call_or_side_effect(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Call { .. } | ExprKind::New { .. } | ExprKind::Temp(_) => true,
        ExprKind::Unary { operand, .. } | ExprKind::Paren(operand) => {
            contains_call_or_side_effect(operand)
        }
        ExprKind::Binary { left, right, .. } => {
            contains_call_or_side_effect(left) || contains_call_or_side_effect(right)
        }
        ExprKind::Member { object, .. } => contains_call_or_side_effect(object),
        ExprKind::TypeOfIs { expr, .. } => contains_call_or_side_effect(expr),
        _ => false,
    }
}
