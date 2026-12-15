//! Read-only VBA project parsing, MS-OVBA decompression, VBA language front
//! end, symbol index, value system, sandboxed interpreter core, and runtime
//! library slice for Teburu.
//!
//! # Implemented in this slice
//!
//! - **CFB container reader** ([`VbaContainer`]): opens `vbaProject.bin` bytes
//!   through the `cfb` plumbing crate with strict validation, bounded
//!   extraction, no filesystem access, and no mutation API.
//! - **MS-OVBA compression** ([`compression`]): in-house decompression with
//!   typed errors and bounds, plus a deterministic compressor for fixtures.
//! - **Metadata parsing** ([`dir`], [`project_text`], [`project`]): parses
//!   `PROJECT`, `PROJECTwm`, and decompressed `VBA/dir` records including
//!   project information, references, module records, protection state, and
//!   module source streams decoded with legacy code pages.
//! - **Module metadata** ([`module`]): header attributes (`VB_Name`,
//!   `VB_Base`, ...), module options, and a tolerant procedure/event index.
//! - **Lexer** ([`lexer`]): span-carrying VBA tokens, case-insensitive
//!   keywords, literals, comments, line continuations, labels, and errors.
//! - **Parser and AST** ([`parser`], [`ast`]): modules, `Option`, `Dim`/
//!   `Const`/`Type`/`Enum`, `Sub`/`Function`/`Property Get/Let/Set`
//!   (including parameterized properties and `Default`), parameters with
//!   `ByVal`/`ByRef`/`Optional`/`ParamArray` and defaults, `Declare` (parsed
//!   and denied), events, `Implements`, `WithEvents`, full expression
//!   precedence, `Like`/`Is`/`TypeOf`/`New`, array literals via `Array(...)`,
//!   `Let`/`Set`, `Call`, `ReDim [Preserve]`, `Erase`, `If`, `Select Case`,
//!   `For`/`For Each`/`Do`/`While`, `Exit`, `GoTo`/`GoSub`/`Return`,
//!   labels/line numbers, `With`, `On Error`/`Resume`, `Stop`/`End`, and
//!   basic `#If`/`#Const` conditional compilation. Parser limits cover source
//!   bytes, token count, nesting depth, and AST node count; errors carry
//!   spans and stable codes.
//! - **Symbol index** ([`symbols`]): case-insensitive procedure/event/UDF
//!   index integrated with [`VbaProject`], visibility rules, `Option
//!   Explicit` checks, duplicate/ambiguous-name diagnostics, and static
//!   sandbox denial diagnostics.
//! - **Value/type system** ([`value`]): `Boolean`, `Byte`, `Integer`, `Long`,
//!   `LongLong`, `LongPtr`, `Single`, `Double`, `Currency`, `Decimal`, `Date`,
//!   `String`, `Variant`, `Object`/`Nothing`, `Empty`, `Null`, `CVErr`, UDTs,
//!   fixed/dynamic multi-dimensional arrays with `Option Base` and
//!   `ReDim Preserve`, deterministic banker's rounding, and checked integer
//!   overflow rules.
//! - **Interpreter** ([`interpreter`]): flat-IR procedure execution with
//!   scopes, `ByRef`/`ByVal`, `Optional`/`IsMissing`/`ParamArray`, recursion,
//!   `Static` locals, persistent module state, class modules with
//!   `Class_Initialize`/`Class_Terminate` and properties, `With`, loops,
//!   `GoTo`/`GoSub`/`Return`, `Err` object with `On Error Resume Next`/
//!   `GoTo`/`0` and `Resume` variants, `Option Compare`, fuel/step metering,
//!   call-depth/array/string/object limits, and deterministic diagnostics.
//! - **Host boundary and runtime library** ([`host`], [`stdlib`]): injected
//!   clock/RNG seed/locale/message sink/input provider/environment map with
//!   deterministic defaults; conversion/type/info, string/formatting, math,
//!   financial, date/time, and misc functions (`IIf`, `Choose`, `Switch`,
//!   `Partition`, `Rnd`/`Randomize`, `Collection`, `RGB`/`QBColor`, ...).
//! - **Synthetic fixtures** ([`fixture`]): builder for valid synthetic
//!   `vbaProject.bin` projects and, with the `fixtures` feature, minimal
//!   macro-enabled `.xlsm` packages.
//!
//! # Sandbox and limitations
//!
//! OS-specific `Declare` (Win32/DLL), `Shell`, arbitrary
//! `CreateObject`/`GetObject`, registry helpers, and UI automation are denied
//! with typed diagnostics both statically ([`symbols`]) and at run time
//! ([`interpreter`]). No ambient I/O, clock, RNG, or locale is read. File
//! statements/functions, `Environ` without a host map, and `MsgBox`/`InputBox`
//! without a host response return explicit capability diagnostics.
//!
//! The Excel host/application object model (V2/V3), event sinking
//! (`WithEvents`/`Implements`/`RaiseEvent`), actual suspend/resume
//! checkpointing for pending host requests, and complete locale-sensitive
//! `Format` patterns are follow-up slices. Placeholder host objects such as
//! `Application`, `Range`, and `Cells` return typed unsupported diagnostics.
//! Real Excel VBA cross-validation remains deferred and unverified; semantics
//! are derived from documentation and synthetic tests and documented in
//! [`interpreter`] and [`value`].
//!
//! Protected or hidden projects parse successfully, but
//! [`VbaProject::ensure_executable`] rejects execution until a host-supplied
//! password verifier approves it.
//!
//! # Example
//!
//! ```
//! use teburu_vba::{FixtureModule, VbaProject, VbaProjectBuilder};
//!
//! let bytes = VbaProjectBuilder::new()
//!     .with_module(FixtureModule::standard(
//!         "Module1",
//!         "Attribute VB_Name = \"Module1\"\r\nOption Explicit\r\nPublic Sub Hello()\r\nEnd Sub\r\n",
//!     ))
//!     .build()
//!     .expect("fixture project");
//! let project = VbaProject::parse(&bytes).expect("valid project");
//! assert!(project.module("Module1").is_some());
//! assert!(project.ensure_executable().is_ok());
//! ```
//!
//! ```
//! use teburu_vba::{Interpreter, Program, Value};
//!
//! let program = Program::from_source(
//!     "Function Add(ByVal a As Long, ByVal b As Long) As Long\n    Add = a + b\nEnd Function\n",
//! )
//! .expect("parses");
//! let mut interpreter = Interpreter::new(program);
//! let result = interpreter
//!     .run("Add", &[Value::Long(2), Value::Long(3)])
//!     .expect("runs");
//! assert_eq!(result, Value::Long(5));
//! ```

#![forbid(unsafe_code)]

pub mod ast;
pub mod compression;
pub mod container;
mod datetime;
pub mod dir;
mod encoding;
pub mod error;
pub mod fixture;
pub mod host;
pub mod interpreter;
pub mod lexer;
pub mod module;
pub mod parser;
pub mod project;
pub mod project_text;
pub mod protection;
pub mod stdlib;
pub mod symbols;
pub mod value;
mod warning;

pub use ast::{
    Arg, ArrayBound, AttributeDecl, BinaryOp, CaseClause, CasePattern, ComparisonOp, ConstDecl,
    ConstSpec, DoLoopStmt, EnumDecl, EnumMember, EventDecl, ExitKind, Expr, ExprKind, ExternalDecl,
    ForEachStmt, ForStmt, IfBranch, IfStmt, JumpTarget, Literal, Module, ModuleDecl, OnErrorAction,
    Parameter, Procedure, ReDimDecl, ResumeKind, SelectCaseStmt, Stmt, StmtKind, TypeRef, UdtDecl,
    UdtField, UnaryOp, VarDecl, VariableSpec, WhileStmt, WithStmt,
};
pub use compression::{
    CONTAINER_SIGNATURE, CompressionError, MAX_CHUNK_DECOMPRESSED, MAX_CHUNK_ENCODED,
    MIN_CHUNK_ENCODED, compress, decompress,
};
pub use container::{
    CFB_MAGIC, DIR_STREAM, PROJECT_STREAM, PROJECT_WM_STREAM, StreamInfo, VBA_STORAGE, VbaContainer,
};
pub use dir::{
    DirModule, DirModuleType, DirStream, Libid, ProjectInfo, ProjectVersion, Reference,
    ReferenceKind, parse_dir_stream,
};
pub use error::{VbaError, VbaProjectError, VbaResult};
#[cfg(feature = "fixtures")]
pub use fixture::build_minimal_xlsm;
pub use fixture::{
    FixtureError, FixtureModule, FixtureProtection, FixtureReference, VbaProjectBuilder,
};
pub use host::{
    DefaultHost, FixedHost, HostReply, HostServices, PendingRequest, RequestKind, VbaInputRequest,
    VbaMessage, VbaRng,
};
pub use interpreter::{ExecutionLimits, Interpreter, Program, RuntimeError};
pub use lexer::{
    Keyword, LexError, LexErrorKind, LexOutput, Lexer, LexerLimits, NumberBase, NumberLiteral,
    Span, Token, TokenKind, lex, lex_checked,
};
pub use module::{
    ModuleHeader, ModuleKind, ModuleMetadata, ModuleOptions, OptionCompare, ParamDecl, PassMode,
    ProcedureDecl, ProcedureKind, Visibility, parse_module_header, parse_procedure_declarations,
};
pub use parser::{
    ParseError, ParseErrorKind, ParserLimits, parse_module, parse_module_named,
    parse_module_with_limits, split_identifier_suffix,
};
pub use project::{ProjectMetadata, ProjectPasswordVerifier, VbaProject};
pub use project_text::{
    NameMap, ProjectDocument, ProjectText, parse_project_text, parse_project_wm,
};
pub use protection::{ProjectProtection, ProjectVisibility, ProtectionFlags, ProtectionState};
pub use symbols::{
    ConstSymbol, EnumMemberSymbol, EventDeclarationSymbol, EventProcedureSymbol, ModuleSummary,
    ParameterSymbol, ParsedModule, ProcedureSymbol, ProjectModules, Resolution, SymbolDiagnostic,
    SymbolIndex, SymbolSeverity, TypeSymbol, UdfCandidate, VariableSymbol, denied_builtin,
    parse_project_module, parse_project_modules,
};
pub use value::{
    ArrayDim, Decimal, ObjectRef, UdtFieldValue, UdtValue, Value, ValueError, VbaArray, VbaType,
    error_number, vba_error_description,
};
pub use warning::VbaWarning;
