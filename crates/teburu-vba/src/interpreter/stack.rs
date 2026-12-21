//! Native stack budget for nested expressions and procedure calls.
//!
//! The evaluator recurses on the native stack. `max_call_depth` alone does not
//! bound that stack, because each call can sit inside a nested expression. The
//! interpreter therefore charges every nested expression and every procedure
//! call against one budget. The count depends only on the macro, so a macro
//! fails at the same depth on every target.
//!
//! One unit stands for 256 bytes. The costs come from measured frame sizes of
//! optimized builds. Unoptimized builds need about five times as much stack.

use super::{Interpreter, RuntimeError};

/// One nested expression.
pub(super) const EXPRESSION: usize = 4;
/// Argument or index evaluation around nested expressions.
pub(super) const ARGUMENTS: usize = 9;
/// Receiver of a member call, as in `a.b(1).c(1)`.
pub(super) const MEMBER_CALL: usize = 3;
/// One procedure call.
pub(super) const CALL: usize = 10;
/// Addition for a call to a class member.
pub(super) const CLASS_CALL: usize = 4;
/// File statement around nested expressions.
pub(super) const FILE_STATEMENT: usize = 3;
/// Call through `Application.Run` or a form event.
pub(super) const HOST_CALL: usize = 6;
/// Total budget. It fits in a 1 MiB stack, the default for WebAssembly, and
/// allows 256 plain recursive calls, the default `max_call_depth`.
const BUDGET: usize = 3640;

impl Interpreter {
    /// Runs `work` with `units` of the native stack budget reserved.
    ///
    /// The error is not a VBA error, so `On Error` cannot catch it.
    #[inline]
    pub(crate) fn with_stack<T>(
        &mut self,
        units: usize,
        work: impl FnOnce(&mut Self) -> Result<T, RuntimeError>,
    ) -> Result<T, RuntimeError> {
        if self.stack_units + units > BUDGET {
            return Err(stack_exceeded());
        }
        self.stack_units += units;
        let result = work(self);
        self.stack_units -= units;
        result
    }
}

#[cold]
#[inline(never)]
fn stack_exceeded() -> RuntimeError {
    RuntimeError::Unsupported {
        code: "vba.runtime.stack_depth_exceeded",
        feature: "nested expressions and procedure calls".to_string(),
        detail: format!("nesting exceeds the evaluator budget of {BUDGET} units"),
    }
}
