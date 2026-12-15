//! Span-carrying abstract syntax tree for the VBA language slice.
//!
//! The AST models modules, declarations, procedures, statements, and
//! expressions parsed by [`crate::parser`]. Every node retains a source
//! [`Span`] so diagnostics can point at the offending construct. Identifiers
//! preserve original spelling; comparisons are ASCII case-insensitive while
//! Unicode identifiers are matched exactly.

use crate::lexer::{NumberLiteral, Span};
use crate::module::{ModuleOptions, PassMode, ProcedureKind, Visibility};

/// Parsed VBA module.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    /// Module name from `Attribute VB_Name`, if present.
    pub name: Option<String>,
    /// Module-level `Attribute` declarations in source order.
    pub attributes: Vec<AttributeDecl>,
    /// Module `Option` settings (`Option Explicit`, `Option Base`, ...).
    pub options: ModuleOptions,
    /// Declared DefType defaults keyed by lowercase ASCII initial.
    pub default_types: std::collections::BTreeMap<char, &'static str>,
    /// Module-level declarations in source order.
    pub declarations: Vec<ModuleDecl>,
}

impl Module {
    /// Returns module-level procedures of the given kind.
    pub fn procedures(&self) -> impl Iterator<Item = &Procedure> {
        self.declarations.iter().filter_map(|decl| match decl {
            ModuleDecl::Procedure(proc) => Some(proc),
            _ => None,
        })
    }

    /// Returns module-level variable declarations (`Dim`/`Public`/`Private`/`WithEvents`).
    pub fn variables(&self) -> impl Iterator<Item = &VarDecl> {
        self.declarations.iter().filter_map(|decl| match decl {
            ModuleDecl::Variable(var) => Some(var),
            _ => None,
        })
    }

    /// Returns module-level constants.
    pub fn constants(&self) -> impl Iterator<Item = &ConstDecl> {
        self.declarations.iter().filter_map(|decl| match decl {
            ModuleDecl::Const(decl) => Some(decl),
            _ => None,
        })
    }

    /// Returns module-level `Type` declarations.
    pub fn udts(&self) -> impl Iterator<Item = &UdtDecl> {
        self.declarations.iter().filter_map(|decl| match decl {
            ModuleDecl::Type(decl) => Some(decl),
            _ => None,
        })
    }

    /// Returns module-level `Enum` declarations.
    pub fn enums(&self) -> impl Iterator<Item = &EnumDecl> {
        self.declarations.iter().filter_map(|decl| match decl {
            ModuleDecl::Enum(decl) => Some(decl),
            _ => None,
        })
    }

    /// Returns module-level `Declare` statements (OS/DLL calls, denied at run time).
    pub fn declares(&self) -> impl Iterator<Item = &ExternalDecl> {
        self.declarations.iter().filter_map(|decl| match decl {
            ModuleDecl::Declare(decl) => Some(decl),
            _ => None,
        })
    }
}

/// A module-level `Attribute Name = Value` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeDecl {
    /// Attribute name (for example `VB_Name`).
    pub name: String,
    /// Attribute value with surrounding string quotes removed.
    pub value: String,
    /// Source span of the attribute line.
    pub span: Span,
}

/// A declaration at module level.
#[derive(Debug, Clone, PartialEq)]
pub enum ModuleDecl {
    /// Variable declaration (`Dim`, `Public`, `Private`, `Friend`, `WithEvents`).
    Variable(VarDecl),
    /// Constant declaration.
    Const(ConstDecl),
    /// User-defined `Type` declaration.
    Type(UdtDecl),
    /// `Enum` declaration.
    Enum(EnumDecl),
    /// Procedure (`Sub`, `Function`, `Property Get/Let/Set`).
    Procedure(Procedure),
    /// Event declaration (`Public Event Changed(...)`).
    Event(EventDecl),
    /// External `Declare` statement (statically denied in the sandbox).
    Declare(ExternalDecl),
    /// `Implements InterfaceName`.
    Implements {
        /// Implemented interface/class name.
        name: String,
        /// Source span.
        span: Span,
    },
}

/// Explicit type reference such as `As Long` or `As MyType`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRef {
    /// Type name without any type-declaration suffix.
    pub name: String,
    /// Type-declaration suffix (for example `%`), if present.
    pub suffix: Option<char>,
    /// Whether the type was written as an array type `T()`.
    pub is_array: bool,
    /// Whether the type was written as `As New TypeName`.
    pub is_new: bool,
    /// Source span.
    pub span: Span,
}

/// Array dimension bound `[lower To] upper`.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrayBound {
    /// Explicit lower bound, if written (`1 To 10`).
    pub lower: Option<Expr>,
    /// Upper bound expression.
    pub upper: Expr,
    /// Source span.
    pub span: Span,
}

/// One variable in a `Dim`/`Public`/`Private`/`Static` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableSpec {
    /// Variable name without suffix.
    pub name: String,
    /// Type-declaration suffix, if present.
    pub suffix: Option<char>,
    /// Whether the variable is declared as an array (even if bounds omitted).
    pub is_array: bool,
    /// Explicit array bounds, or `None` for a non-array.
    ///
    /// `is_array == true` with `bounds == Some(vec![])` denotes a dynamic
    /// array (`Dim a()`).
    pub bounds: Option<Vec<ArrayBound>>,
    /// Declared `As` type, if any.
    pub type_name: Option<TypeRef>,
    /// Source span.
    pub span: Span,
}

/// Variable declaration statement/declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct VarDecl {
    /// Declared visibility (`Public`, `Private`, `Friend`), if explicit.
    pub visibility: Option<Visibility>,
    /// Whether `WithEvents` modified the declaration.
    pub is_with_events: bool,
    /// Whether `Static` modified the declaration.
    pub is_static: bool,
    /// Declared variables.
    pub decls: Vec<VariableSpec>,
    /// Source span.
    pub span: Span,
}

/// One name in a `Const` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstSpec {
    /// Constant name without suffix.
    pub name: String,
    /// Type-declaration suffix, if present.
    pub suffix: Option<char>,
    /// Declared type, if any.
    pub type_name: Option<TypeRef>,
    /// Constant value expression.
    pub value: Expr,
    /// Source span.
    pub span: Span,
}

/// `Const` declaration at module or procedure level.
#[derive(Debug, Clone, PartialEq)]
pub struct ConstDecl {
    /// Declared visibility.
    pub visibility: Option<Visibility>,
    /// Declared constants.
    pub decls: Vec<ConstSpec>,
    /// Source span.
    pub span: Span,
}

/// Field in a `Type ... End Type` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct UdtField {
    /// Field name without suffix.
    pub name: String,
    /// Type-declaration suffix, if present.
    pub suffix: Option<char>,
    /// Whether the field is an array.
    pub is_array: bool,
    /// Array bounds for fixed-size array fields.
    pub bounds: Option<Vec<ArrayBound>>,
    /// Declared field type.
    pub type_name: Option<TypeRef>,
    /// Source span.
    pub span: Span,
}

/// User-defined `Type` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct UdtDecl {
    /// Declared visibility.
    pub visibility: Option<Visibility>,
    /// Type name.
    pub name: String,
    /// Fields in declaration order.
    pub fields: Vec<UdtField>,
    /// Source span.
    pub span: Span,
}

/// Member of an `Enum` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumMember {
    /// Member name.
    pub name: String,
    /// Explicit value expression, if any.
    pub value: Option<Expr>,
    /// Source span.
    pub span: Span,
}

/// `Enum ... End Enum` declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    /// Declared visibility.
    pub visibility: Option<Visibility>,
    /// Enum name.
    pub name: String,
    /// Members in declaration order.
    pub members: Vec<EnumMember>,
    /// Source span.
    pub span: Span,
}

/// Procedure parameter declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// `ByVal`/`ByRef`, if written (default is `ByRef`).
    pub pass_mode: Option<PassMode>,
    /// Whether the parameter is `Optional`.
    pub optional: bool,
    /// Whether the parameter is a `ParamArray`.
    pub param_array: bool,
    /// Parameter name without suffix.
    pub name: String,
    /// Type-declaration suffix, if present.
    pub suffix: Option<char>,
    /// Whether declared as an array parameter.
    pub is_array: bool,
    /// Declared type, if any.
    pub type_name: Option<TypeRef>,
    /// Default value expression for `Optional` parameters.
    pub default: Option<Expr>,
    /// Source span.
    pub span: Span,
}

/// Parsed procedure definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Procedure {
    /// Procedure kind (`Sub`, `Function`, `PropertyGet`, ...).
    pub kind: ProcedureKind,
    /// Declared visibility (default `Public`).
    pub visibility: Visibility,
    /// Whether `Static` was specified (all locals become static).
    pub is_static: bool,
    /// Whether the procedure was marked `Default` (default property).
    pub is_default: bool,
    /// Procedure name without suffix.
    pub name: String,
    /// Type-declaration suffix on the name, if present.
    pub suffix: Option<char>,
    /// Parameters in declaration order.
    pub params: Vec<Parameter>,
    /// Return type for `Function`/`Property Get`.
    pub return_type: Option<TypeRef>,
    /// Body statements.
    pub body: Vec<Stmt>,
    /// Full declaration + body span.
    pub span: Span,
    /// Span of the body between header and `End ...`.
    pub body_span: Span,
}

/// Procedure-level event declaration (`Public Event Changed(ByVal x As Long)`).
#[derive(Debug, Clone, PartialEq)]
pub struct EventDecl {
    /// Declared visibility.
    pub visibility: Visibility,
    /// Event name.
    pub name: String,
    /// Parameters.
    pub params: Vec<Parameter>,
    /// Source span.
    pub span: Span,
}

/// External declaration (`Declare Sub Foo Lib "kernel32" (...)`).
///
/// Parsed so the sandbox can produce precise denial diagnostics; never callable.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalDecl {
    /// Declared visibility.
    pub visibility: Visibility,
    /// Whether `PtrSafe` was present.
    pub is_ptr_safe: bool,
    /// Procedure kind (`Sub` or `Function`).
    pub kind: ProcedureKind,
    /// Declared procedure name.
    pub name: String,
    /// `Lib "..."` library name.
    pub lib: String,
    /// Optional `Alias "..."` entry point.
    pub alias: Option<String>,
    /// Parameters.
    pub params: Vec<Parameter>,
    /// Return type for `Function` declares.
    pub return_type: Option<TypeRef>,
    /// Source span.
    pub span: Span,
}

/// Statement with source span.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    /// Statement payload.
    pub kind: StmtKind,
    /// Source span.
    pub span: Span,
}

/// Statement kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    /// `Let`/`Set`/plain assignment.
    Assign {
        /// Assignment target expression (variable, member, or index).
        target: Expr,
        /// Value expression.
        value: Expr,
        /// Whether `Set` was used.
        set: bool,
        /// Whether an explicit `Let` keyword was used.
        explicit_let: bool,
    },
    /// Call statement (`Foo 1, 2`, `Call Foo(1)`, `obj.Method`).
    Call(Expr),
    /// Local `Dim` declaration.
    Dim {
        /// `Static` modifier.
        is_static: bool,
        /// Declared variables.
        decls: Vec<VariableSpec>,
    },
    /// Local `Const` declaration.
    Const(ConstDecl),
    /// `ReDim [Preserve] name(bounds), ...`.
    ReDim {
        /// Whether `Preserve` was present.
        preserve: bool,
        /// Re-dimensioned arrays.
        decls: Vec<ReDimDecl>,
    },
    /// `Erase array1, array2`.
    Erase {
        /// Targets to erase.
        targets: Vec<Expr>,
    },
    /// Block or single-line `If`.
    If(Box<IfStmt>),
    /// `Select Case`.
    SelectCase(Box<SelectCaseStmt>),
    /// `For` loop.
    For(Box<ForStmt>),
    /// `For Each` loop.
    ForEach(Box<ForEachStmt>),
    /// `Do ... Loop` loop.
    DoLoop(Box<DoLoopStmt>),
    /// `While ... Wend` loop.
    While(Box<WhileStmt>),
    /// `With ... End With`.
    With(Box<WithStmt>),
    /// `Exit For/Do/Sub/Function/Property`.
    Exit(ExitKind),
    /// `GoTo` label or line number.
    GoTo(JumpTarget),
    /// `GoSub` label or line number.
    GoSub(JumpTarget),
    /// `Return` from `GoSub`.
    Return,
    /// Statement label or numeric line number.
    Label(JumpTarget),
    /// `On Error ...`.
    OnError(OnErrorAction),
    /// `Resume [Next | label | 0]`.
    Resume(ResumeKind),
    /// `Stop` or `End` statement terminating macro execution.
    End,
    /// `Error <number>` statement raises a VBA runtime error.
    Error(Expr),
    /// Structured VFS-backed file/statement operation.
    File(FileStmt),
    /// `RaiseEvent EventName(args)` custom event raise.
    RaiseEvent {
        /// Event name.
        name: String,
        /// Event arguments.
        args: Vec<Arg>,
        /// Source span.
        span: Span,
    },
    /// A parsed but unsupported statement (for example file I/O statements).
    Unsupported {
        /// Stable category identifier.
        operation: String,
        /// Human-readable description.
        detail: String,
    },
}

/// VBA `Open` file mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMode {
    /// `For Input` (read-only text).
    Input,
    /// `For Output` (truncate/write text).
    Output,
    /// `For Append` (append text).
    Append,
    /// `For Binary`.
    Binary,
    /// `For Random`.
    Random,
}

impl FileMode {
    /// Returns the lowercase VBA keyword form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Append => "append",
            Self::Binary => "binary",
            Self::Random => "random",
        }
    }
}

/// VBA `Open` access mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAccess {
    /// `Access Read`.
    Read,
    /// `Access Write`.
    Write,
    /// `Access Read Write`.
    ReadWrite,
}

/// Separator following a `Print #` item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintSeparator {
    /// No trailing separator (newline only at the end of the statement).
    None,
    /// `;` — no space/newline inserted.
    Semicolon,
    /// `,` — tab/column zone separator.
    Comma,
}

/// One item in a `Print #` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintItem {
    /// Expression, or `None` for a bare separator (`Print #1, ;`).
    pub expr: Option<Expr>,
    /// Separator after the expression.
    pub separator: PrintSeparator,
}

/// Structured file statement payload.
#[derive(Debug, Clone, PartialEq)]
pub enum FileStmt {
    /// `Open path For mode [Access access] [lock] As #number [Len = record_len]`.
    Open {
        /// Path expression.
        path: Expr,
        /// File mode.
        mode: FileMode,
        /// Optional access mode.
        access: Option<FileAccess>,
        /// Optional lock clause (`Shared`, `Lock Read`, ...) preserved as text.
        lock: Option<String>,
        /// File number expression.
        number: Expr,
        /// Optional record length expression (`Len =`).
        record_len: Option<Expr>,
    },
    /// `Close [#number[, #number...]]` (`Close` with no numbers closes all).
    Close {
        /// File number expressions.
        numbers: Vec<Expr>,
    },
    /// `Print #number, items`.
    Print {
        /// File number expression.
        number: Expr,
        /// Printed items.
        items: Vec<PrintItem>,
    },
    /// `Write #number, items`.
    Write {
        /// File number expression.
        number: Expr,
        /// Written expressions.
        items: Vec<Expr>,
    },
    /// `Input #number, targets`.
    Input {
        /// File number expression.
        number: Expr,
        /// Target lvalue expressions.
        targets: Vec<Expr>,
    },
    /// `Line Input #number, target`.
    LineInput {
        /// File number expression.
        number: Expr,
        /// Target lvalue expression.
        target: Expr,
    },
    /// `Get #number, [record], target`.
    Get {
        /// File number expression.
        number: Expr,
        /// Optional record/position expression.
        record: Option<Expr>,
        /// Target lvalue expression.
        target: Expr,
    },
    /// `Put #number, [record], value`.
    Put {
        /// File number expression.
        number: Expr,
        /// Optional record/position expression.
        record: Option<Expr>,
        /// Value expression.
        value: Expr,
    },
    /// `Seek #number, position`.
    Seek {
        /// File number expression.
        number: Expr,
        /// Position expression.
        position: Expr,
    },
    /// `Kill path`.
    Kill {
        /// Path expression.
        path: Expr,
    },
    /// `MkDir path`.
    MkDir {
        /// Path expression.
        path: Expr,
    },
    /// `RmDir path`.
    RmDir {
        /// Path expression.
        path: Expr,
    },
    /// `ChDir path`.
    ChDir {
        /// Path expression.
        path: Expr,
    },
    /// `ChDrive drive`.
    ChDrive {
        /// Drive expression.
        drive: Expr,
    },
    /// `FileCopy source, destination`.
    FileCopy {
        /// Source path expression.
        source: Expr,
        /// Destination path expression.
        destination: Expr,
    },
    /// `Name old_path As new_path`.
    Name {
        /// Existing path expression.
        old_path: Expr,
        /// New path expression.
        new_path: Expr,
    },
    /// `Reset` (close all files).
    Reset,
    /// Parsed but not executable (`Lock`, `Unlock`).
    Unsupported {
        /// Lowercase operation name.
        operation: String,
        /// Explanation.
        detail: String,
    },
}

/// One array in a `ReDim` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct ReDimDecl {
    /// Array variable name.
    pub name: String,
    /// Type-declaration suffix, if present.
    pub suffix: Option<char>,
    /// New bounds.
    pub bounds: Vec<ArrayBound>,
    /// Source span.
    pub span: Span,
}

/// Branch of an `If` statement.
#[derive(Debug, Clone, PartialEq)]
pub struct IfBranch {
    /// Branch condition.
    pub condition: Expr,
    /// Branch body.
    pub body: Vec<Stmt>,
    /// Span of the branch condition.
    pub span: Span,
}

/// `If` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct IfStmt {
    /// Primary condition and body.
    pub condition: Expr,
    /// Primary branch statements.
    pub then_branch: Vec<Stmt>,
    /// `ElseIf` branches.
    pub else_ifs: Vec<IfBranch>,
    /// `Else` branch statements.
    pub else_branch: Vec<Stmt>,
    /// Whether this was a single-line `If`.
    pub single_line: bool,
}

/// `Select Case` clause patterns.
#[derive(Debug, Clone, PartialEq)]
pub enum CasePattern {
    /// Equality with a value expression.
    Value(Expr),
    /// Inclusive range `lower To upper`.
    Range {
        /// Range lower bound.
        lower: Expr,
        /// Range upper bound.
        upper: Expr,
    },
    /// Comparison `Is <op> expr`.
    Is {
        /// Comparison operator.
        op: ComparisonOp,
        /// Right-hand operand.
        operand: Expr,
    },
}

/// `Select Case` clause.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseClause {
    /// Whether this is `Case Else`.
    pub is_else: bool,
    /// Match patterns (empty for `Case Else`).
    pub patterns: Vec<CasePattern>,
    /// Statements executed when matched.
    pub body: Vec<Stmt>,
    /// Source span.
    pub span: Span,
}

/// `Select Case` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectCaseStmt {
    /// Selector expression.
    pub expr: Expr,
    /// Clauses in source order.
    pub cases: Vec<CaseClause>,
}

/// `For` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct ForStmt {
    /// Loop counter variable name.
    pub variable: String,
    /// Initial value expression.
    pub start: Expr,
    /// Final value expression.
    pub end: Expr,
    /// Step expression, if present (default 1).
    pub step: Option<Expr>,
    /// Loop body.
    pub body: Vec<Stmt>,
    /// Span of the `For` header.
    pub span: Span,
}

/// `For Each` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct ForEachStmt {
    /// Iteration variable name.
    pub variable: String,
    /// Iterable expression (array, collection, or object).
    pub collection: Expr,
    /// Loop body.
    pub body: Vec<Stmt>,
    /// Span of the header.
    pub span: Span,
}

/// Loop condition kind (`While` or `Until`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopConditionKind {
    /// Continue while the condition is true.
    While,
    /// Continue until the condition becomes true.
    Until,
}

/// `Do ... Loop` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct DoLoopStmt {
    /// Condition evaluated before the body (`Do While/Until ...`).
    pub pre_condition: Option<(LoopConditionKind, Expr)>,
    /// Condition evaluated after the body (`Loop While/Until ...`).
    pub post_condition: Option<(LoopConditionKind, Expr)>,
    /// Loop body.
    pub body: Vec<Stmt>,
}

/// `While ... Wend` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct WhileStmt {
    /// Loop condition.
    pub condition: Expr,
    /// Loop body.
    pub body: Vec<Stmt>,
}

/// `With` statement payload.
#[derive(Debug, Clone, PartialEq)]
pub struct WithStmt {
    /// Target expression or object.
    pub expr: Expr,
    /// Body statements.
    pub body: Vec<Stmt>,
}

/// Target of `Exit For/Do/Sub/Function/Property`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitKind {
    /// Exit the innermost `For`/`For Each` loop.
    For,
    /// Exit the innermost `Do` loop.
    Do,
    /// Exit the current procedure.
    Sub,
    /// Exit the current function.
    Function,
    /// Exit the current property procedure.
    Property,
}

/// Jump target (label or numeric line number).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpTarget {
    /// Named label (original spelling).
    Label(String),
    /// Numeric line number.
    Line(u64),
}

impl JumpTarget {
    /// Returns the case-insensitive lookup key for this target.
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Label(name) => name.to_ascii_lowercase(),
            Self::Line(number) => number.to_string(),
        }
    }
}

/// `On Error` action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnErrorAction {
    /// `On Error Resume Next`.
    ResumeNext,
    /// `On Error GoTo 0` (disables the current handler).
    GoToZero,
    /// `On Error GoTo -1` clears the active exception and its resume location.
    GoToMinusOne,
    /// `On Error GoTo label` / line number.
    GoTo(JumpTarget),
}

/// `Resume` statement form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeKind {
    /// `Resume` (retry the failing statement).
    Retry,
    /// `Resume Next`.
    Next,
    /// `Resume label` / `Resume line`.
    Label(JumpTarget),
}

/// Expression with source span.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    /// Expression payload.
    pub kind: ExprKind,
    /// Source span.
    pub span: Span,
}

impl Expr {
    /// Creates an expression node.
    #[must_use]
    pub const fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// Argument in a call expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    /// Named argument name (for `name:=value`), if any.
    pub name: Option<String>,
    /// Argument value; `None` for an omitted argument.
    pub value: Option<Expr>,
    /// Source span.
    pub span: Span,
}

/// Literal expression kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    /// Numeric literal from the lexer.
    Number(NumberLiteral),
    /// String literal with decoded escapes.
    String(String),
    /// Date literal contents between `#` delimiters.
    DateLiteral(String),
    /// Boolean literal.
    Bool(bool),
    /// `Empty`.
    Empty,
    /// `Null`.
    Null,
    /// `Nothing`.
    Nothing,
}

/// Unary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    /// Unary plus.
    Plus,
    /// Unary minus.
    Minus,
    /// Logical/bitwise complement.
    Not,
}

/// Binary operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryOp {
    /// `+`.
    Add,
    /// `-`.
    Sub,
    /// `*`.
    Mul,
    /// Floating-point division `/`.
    Div,
    /// Integer division `\`.
    IntDiv,
    /// Modulo `Mod`.
    Mod,
    /// Exponentiation `^`.
    Pow,
    /// String concatenation `&`.
    Concat,
    /// `=`.
    Eq,
    /// `<>`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
    /// `Like` pattern match.
    Like,
    /// `Is` object identity.
    Is,
    /// `IsNot` object identity negation.
    IsNot,
    /// `And` (eager, bitwise/three-valued).
    And,
    /// `Or` (eager, bitwise/three-valued).
    Or,
    /// `Xor`.
    Xor,
    /// `Eqv`.
    Eqv,
    /// `Imp`.
    Imp,
    /// Short-circuit `AndAlso` extension.
    AndAlso,
    /// Short-circuit `OrElse` extension.
    OrElse,
}

/// Comparison operator used by `Case Is`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparisonOp {
    /// `=`.
    Eq,
    /// `<>`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
}

impl ComparisonOp {
    /// Converts the comparison operator into the equivalent binary operator.
    #[must_use]
    pub const fn as_binary(self) -> BinaryOp {
        match self {
            Self::Eq => BinaryOp::Eq,
            Self::Ne => BinaryOp::Ne,
            Self::Lt => BinaryOp::Lt,
            Self::Le => BinaryOp::Le,
            Self::Gt => BinaryOp::Gt,
            Self::Ge => BinaryOp::Ge,
        }
    }
}

/// Expression kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    /// Literal value.
    Literal(Literal),
    /// Identifier reference (with optional type-declaration suffix).
    Name {
        /// Identifier without suffix (original spelling).
        name: String,
        /// Type-declaration suffix, if present.
        suffix: Option<char>,
    },
    /// `Me` reference inside a class module.
    Me,
    /// Member access `object.name` or `object!name` (bang).
    Member {
        /// Base expression.
        object: Box<Expr>,
        /// Member name (original spelling).
        name: String,
        /// Whether this was a bang `!` access.
        bang: bool,
    },
    /// Leading-dot member access inside a `With` block.
    WithMember {
        /// Member name (original spelling).
        name: String,
        /// Whether this was `.!name`.
        bang: bool,
    },
    /// Postfix call/index expression `callee(args)`.
    Call {
        /// Callee expression.
        callee: Box<Expr>,
        /// Arguments.
        args: Vec<Arg>,
    },
    /// `New ClassName` object creation expression.
    New {
        /// Class name.
        class_name: String,
    },
    /// Parenthesized expression (forces by-value argument passing).
    Paren(Box<Expr>),
    /// Omitted argument in a call.
    Missing,
    /// Unary operator application.
    Unary {
        /// Operator.
        op: UnaryOp,
        /// Operand.
        operand: Box<Expr>,
    },
    /// Binary operator application.
    Binary {
        /// Operator.
        op: BinaryOp,
        /// Left operand.
        left: Box<Expr>,
        /// Right operand.
        right: Box<Expr>,
    },
    /// `TypeOf expr Is TypeName`.
    TypeOfIs {
        /// Expression being tested.
        expr: Box<Expr>,
        /// Type name to test.
        type_name: String,
    },
    /// Compiler temporary slot reference (never produced by the parser).
    Temp(usize),
}
