//! Compiled instructions for the VBA interpreter.

use super::{Expr, OnErrorAction, ReDimDecl, ResumeKind, Span};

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
