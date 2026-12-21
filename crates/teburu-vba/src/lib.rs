#![cfg_attr(docsrs, feature(doc_cfg))]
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
//!   `vbaProject.bin` projects, synthetic UserForm designer streams
//!   (`FixtureModule::with_designer`), synthetic MS-OVBA password hashes
//!   (`VbaProjectBuilder::with_password`), and, with the `fixtures` feature,
//!   minimal macro-enabled `.xlsm` packages.
//! - **Resumable input/capability bridge** ([`capability`], [`bridge`],
//!   [`resume`]): typed `CapabilityRequest`/`CapabilityResult` values for VFS,
//!   HTTP(S), environment, clipboard, file picker, forms, host-object
//!   factories, and external data; deterministic interaction journal;
//!   `VbaSession` with suspend/resume, pre-filled parity, in-memory
//!   `ExecutionSnapshot`/restore, decline/cancel/timeout handling, and
//!   structured `ExecutionReport` events/messages/effects.
//! - **Sandbox host** ([`sandbox`]): deterministic `SandboxHost` provider for
//!   VFS, mock HTTP transport, environment map, clipboard, pickers, forms, and
//!   allowlisted external host objects.
//! - **Virtual filesystem** ([`vfs`]): in-memory mount table with read-only and
//!   case rules, root confinement, traversal/device/stream rejection, file
//!   size/count/total quotas, snapshot/restore commit-discard policy, effects;
//!   VBA `Open`/`Close`/`Print #`/`Write #`/`Input #`/`Line Input #`/`Get`/
//!   `Put`/`Seek`/`Kill`/`MkDir`/`RmDir`/`ChDir`/`ChDrive`/`FileCopy`/`Name`/
//!   `Reset`, `Dir`/`FileLen`/`FileDateTime`/`FreeFile`/`EOF`/
//!   `LOF`/`Seek`/`Input`/`GetAttr`/`CurDir`, VFS-backed
//!   `Scripting.FileSystemObject`/`TextStream`, and blob-backed
//!   `ADODB.Stream`.
//! - **Network transport** ([`network`]): host-mediated HTTP(S) capability with
//!   domain allowlists, SSRF private/loopback/metadata blocking, method/port/
//!   header/body/response/timeout/redirect/rate/consent limits, deterministic
//!   `MockTransport`, VBA `WEBSERVICE` and `XMLHTTP`/`ServerXMLHTTP`/
//!   `WinHttpRequest` host objects, and async suspend/resume.
//! - **Environment, clipboard, pickers** ([`environment`]): bounded env map
//!   for `Environ`, bounded text/blob clipboard provider and host object,
//!   file-picker capability (`Application.GetOpenFilename`/
//!   `GetSaveAsFilename`), deterministic mocks.
//! - **Host object factories** ([`interpreter::Interpreter`],
//!   [`object_model`]): opt-in allowlisted `CreateObject` mappings
//!   (`Scripting.Dictionary`, `Scripting.FileSystemObject`, `ADODB.Stream`,
//!   `MSXML2.XMLHTTP`/`ServerXMLHTTP`, `WinHttp.WinHttpRequest.5.1`,
//!   `Teburu.Clipboard`) plus host-registered external object capabilities;
//!   arbitrary `CreateObject`/`GetObject` returns typed sandbox diagnostics.
//! - **UserForms/designer support** ([`forms`], [`capability::FormSpec`]):
//!   text and flat binary designer stream parser, structured form input specs
//!   with defaults/validation/control events, response validation,
//!   `Form.Show`/`Load`/`Unload`/`Hide` through the resumable capability
//!   protocol and form/control event handlers.
//! - **Events** ([`events`]): explicit-trigger `Workbook_Open`,
//!   `Workbook_BeforeClose`/`BeforeSave` (Cancel capture), `SheetChange`/
//!   `Worksheet_Change`, `SheetCalculate`/`Worksheet_Calculate`, application
//!   events, deterministic handler ordering, `EnableEvents`, non-reentrant
//!   automatic events, depth/handler limits, `WithEvents`/`RaiseEvent`
//!   custom event sinking, and `Implements` prefixed-method fallback.
//! - **Core V2/V3 object model** ([`object_model`]): COM-like host-object
//!   handles, `Application`, `Workbook(s)`, `Worksheet(s)`, `Sheets`,
//!   `Range`/`Cells`/`Areas`, `Names`, `ListObjects`/`ListColumns`/`ListRows`,
//!   `WorksheetFunction`, `Application.Run`, `Evaluate` hooks, array/scalar
//!   reads/writes, and fail-closed unsupported-member diagnostics. Backed by
//!   the [`WorkbookHost`] trait with [`MemoryWorkbook`], [`CoreWorkbookHost`]
//!   (`teburu-core::Workbook`), and [`DocumentWorkbookHost`]
//!   (`teburu-core::WorkbookDocument`).
//! - **Protected project execution** ([`protection`], [`VbaProject`]): MS-OVBA
//!   password hash decoding (`DPB`), in-house SHA-1 verification over
//!   project-codepage MBCS bytes, `MsOvbaPasswordVerifier`, and
//!   `ensure_executable_with_password`; wrong/missing passwords return typed
//!   errors without modifying project bytes.
//!
//! # Sandbox and limitations
//!
//! OS-specific `Declare` (Win32/DLL), `Shell`, arbitrary
//! `CreateObject`/`GetObject` activation, registry helpers, and UI automation
//! are denied with typed diagnostics both statically ([`symbols`]) and at run
//! time ([`interpreter`]). No ambient filesystem, network, environment,
//! clipboard, clock, RNG, locale, threads, or UI is used; the object model is
//! opt-in (`Interpreter::enable_object_model`/`set_workbook_host`) and the
//! built-in `CreateObject` allowlist is opt-in
//! (`Interpreter::enable_default_object_factories`), preserving legacy
//! placeholder diagnostics for default interpreters.
//!
//! Real Excel VBA cross-validation remains deferred and unverified; semantics
//! are derived from documentation and synthetic tests. Documented limitations:
//! binary forms support flat built-in sites only. `vbaProject.bin` is never modified and structural file
//! edits (sheet/row/column add/remove/rename) fail closed until F3. The memory
//! host can store formatting, validation, comments and drawing metadata.
//! Core and Document hosts can stage presentation edits for explicit export. Chart events
//! require explicit dispatch. Save and close need host grants. Range.Address can output R1C1.
//! FormulaR1C1 translates references at each destination before storing A1 text.
//! Range.Find searches one bounded rectangle with optional format filters.
//! `GetObject` is always denied (no shared-running-object model); resume uses
//! deterministic journal replay from the pre-run baseline (not native stack
//! capture), which is exact for deterministic hosts and journals clock/RNG/
//! prompts/messages/capabilities; `Formula`/`Value` date cells map through
//! numeric serials without style metadata; and `WithEvents` sinking covers
//! module variables and individual class fields. See
//! `docs/vba/runtime-capabilities.md` and `docs/vba/object-model-matrix.md`
//! for the detailed matrix and follow-ups.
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
pub mod bridge;
pub mod capability;
pub mod compression;
pub mod container;
pub mod coverage;
mod datetime;
pub mod dir;
mod encoding;
pub mod environment;
pub mod error;
pub mod events;
pub mod file_ops;
pub mod fixture;
pub mod forms;
pub mod host;
pub mod interpreter;
pub mod lexer;
pub mod module;
pub mod network;
pub mod object_model;
pub mod parser;
pub mod project;
pub mod project_text;
pub mod protection;
pub mod resume;
pub mod runtime_bridge;
pub mod runtime_host;
pub mod runtime_protocol;
pub mod sandbox;
pub mod stdlib;
pub mod symbols;
pub mod value;
pub mod vfs;
mod warning;

pub use ast::{
    Arg, ArrayBound, AttributeDecl, BinaryOp, CaseClause, CasePattern, ComparisonOp, ConstDecl,
    ConstSpec, DoLoopStmt, EnumDecl, EnumMember, EventDecl, ExitKind, Expr, ExprKind, ExternalDecl,
    FileAccess, FileMode, FileStmt, ForEachStmt, ForStmt, IfBranch, IfStmt, JumpTarget, Literal,
    Module, ModuleDecl, OnErrorAction, Parameter, PrintItem, PrintSeparator, Procedure, ReDimDecl,
    ResumeKind, SelectCaseStmt, Stmt, StmtKind, TypeRef, UdtDecl, UdtField, UnaryOp, VarDecl,
    VariableSpec, WhileStmt, WithStmt,
};
pub use capability::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardData,
    ClipboardOperation, ExecutionEvent, FilePickerMode, FilePickerRequest, FormFieldSpec,
    FormFieldType, FormFieldValidation, FormResponse, FormSpec, HostControlOperation,
    HostObjectRequest, HttpRequest, HttpResponse, InteractionReply, NetworkEffect,
    PendingInteraction, PendingInteractionKind, VfsOperation, VfsResult,
};
pub use compression::{
    CONTAINER_SIGNATURE, CompressionError, MAX_CHUNK_DECOMPRESSED, MAX_CHUNK_ENCODED,
    MIN_CHUNK_ENCODED, compress, decompress,
};
pub use container::{
    CFB_MAGIC, DIR_STREAM, PROJECT_STREAM, PROJECT_WM_STREAM, StreamInfo, VBA_STORAGE, VbaContainer,
};
pub use coverage::{
    CoverageAudit, CoverageAuditSample, CoverageCounts, CoverageError, CoverageStatus,
    CoverageSummary, InventoryDocument, InventoryEntry, InventorySource, RepresentabilityRow,
    audit_embedded_inventories, check_checked_in_dashboards, expected_language_dashboard,
    expected_object_model_dashboard, expected_runtime_dashboard, language_inventory,
    object_model_inventory, object_model_representability_matrix, render_dashboard,
    runtime_builtin_names, runtime_inventory, validate_embedded_inventories,
    validate_runtime_inventory,
};
pub use dir::{
    DirModule, DirModuleType, DirStream, Libid, ProjectInfo, ProjectVersion, Reference,
    ReferenceKind, parse_dir_stream,
};
pub use environment::{
    ClipboardLimits, ClipboardStore, EnvironmentMap, EnvironmentPolicy, FilePickerPolicy,
};
pub use error::{VbaError, VbaProjectError, VbaResult};
pub use events::{
    DEFAULT_MAX_EVENT_DEPTH, DEFAULT_MAX_HANDLERS, EventDispatchReport, EventLimits, WorkbookEvent,
};
pub use file_ops::vfs_code_vba_number;
#[cfg(feature = "fixtures")]
#[cfg_attr(docsrs, doc(cfg(feature = "fixtures")))]
pub use fixture::build_minimal_xlsm;
pub use fixture::{
    FixtureError, FixtureModule, FixtureProtection, FixtureReference, VbaProjectBuilder,
};
pub use forms::{
    FormControl, FormDefinition, FormDesignerError, ValidatedFormSubmission, parse_form_designer,
    parse_project_forms, validate_form_response,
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
pub use network::{
    MockResponse, MockTransport, NetworkError, NetworkPolicy, NetworkRuntime, ParsedUrl, Transport,
    host_matches_pattern, is_private_address, parse_http_url, validate_request,
};
pub use object_model::{
    ApplicationState, AutoFilterCriterion, AutoFilterInfo, BorderFormat, CallArg, CellSnapshot,
    ChartInfo, CollectionKind, CommentInfo, ConditionalFormatRule, CoreWorkbookHost,
    DictionaryState, DocumentWorkbookHost, FontFormat, FormRuntimeState, HostError, HostObject,
    InteriorFormat, MemoryWorkbook, NameInfo, ObjectEffect, ObjectError, ObjectModelState,
    RangeAxis, RangeObject, ShapeInfo, SheetProtection, SortKeySpec, TableColumnInfo, TableInfo,
    ValidationRule, WindowInfo, WorkbookHost, WorkbookProtection, bind_args, cell_to_value,
    excel_error_to_vba, parse_range_reference,
};
pub use parser::{
    ParseError, ParseErrorKind, ParserLimits, parse_module, parse_module_named,
    parse_module_named_structured, parse_module_structured, parse_module_with_limits,
    split_identifier_suffix,
};
pub use project::{MsOvbaPasswordVerifier, ProjectMetadata, ProjectPasswordVerifier, VbaProject};
pub use project_text::{
    NameMap, ProjectDocument, ProjectText, parse_project_text, parse_project_wm,
};
pub use protection::{
    PasswordHashData, ProjectProtection, ProjectVisibility, ProtectionFlags, ProtectionState,
    encode_password_hash, parse_password_hash, sha1, verify_password_hash,
};
pub use resume::{
    ExecutionReport, ExecutionSnapshot, InteractionRequestSnapshot, JournalOutcomeSnapshot,
    JournalRecordSnapshot, RuntimeSnapshot, SessionError, SessionOutcome, SessionState,
    SessionStateSnapshot, SessionTaskSnapshot, VbaSession,
};
pub use runtime_bridge::{
    VBA_MACRO_WORKFLOW, VbaAttachError, VbaAttachOptions, VbaDiagnosticInfo, VbaDiagnosticSeverity,
    VbaEventProcedureInfo, VbaFormInfo, VbaInventory, VbaModuleInfo, VbaParameterInfo,
    VbaProcedureInfo, VbaRunOptions, VbaRuntimeBridge, VbaWarningInfo,
};
pub use runtime_host::{RuntimeWorkbookHost, calc_value_to_cell_value};
pub use runtime_protocol::{
    CUSTOM_FILE_PICKER, CUSTOM_HOST_CONTROL, CUSTOM_VFS_APPEND, CUSTOM_VFS_CHDIR,
    CUSTOM_VFS_CURDIR, CUSTOM_VFS_RMDIR, CUSTOM_VFS_STAT, DeferAllHost, RuntimePendingRequest,
    VbaProtocolError, capability_request_to_runtime, capability_result_from_runtime,
    execution_event_message, form_spec_to_runtime, input_response_to_reply,
    input_value_to_vba_value, pending_to_runtime_request, report_diagnostics,
    runtime_error_to_diagnostic, vba_message_to_event, vba_value_to_output,
};
pub use sandbox::SandboxHost;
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
pub use vfs::{
    FileEffect, FileEffectKind, VfsError, VfsMetadata, VfsMountConfig, VfsQuotas, VirtualFileSystem,
};
pub use warning::VbaWarning;
