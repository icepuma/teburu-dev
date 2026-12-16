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

mod application;
mod arguments;
mod arrays;
mod assignment;
mod bindings;
mod builtins;
mod calls;
mod collections;
mod constants;
mod error;
mod events;
mod execution;
mod expressions;
mod forms;
mod host_io;
mod indexed;
mod instructions;
mod lifetime;
mod members;
mod procedures;
mod program;
mod resolution;
mod statements;

pub use error::RuntimeError;

pub(crate) use constants::number_literal_to_value;
use constants::{COMPILE_MAX_ARRAY_CELLS, const_eval_expr, eval_bounds_const, fixed_bounds_cells};
use procedures::compile_procedure;
use resolution::{
    auto_new_class, compile_diag, pick_procedure, resolve_const_type, resolve_type_from_parts,
    resolve_type_ref_simple, resolve_variable_type,
};
use statements::compile_block;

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
