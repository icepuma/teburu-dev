//! File statement syntax, open modes and print items.

use super::Expr;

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
    /// Lock or unlock a one-based inclusive range on an open file.
    Lock {
        /// File handle.
        number: Expr,
        /// First record or byte. Omitted for the whole file or `To end`.
        start: Option<Expr>,
        /// Last record or byte.
        end: Option<Expr>,
        /// Release an existing lock.
        unlock: bool,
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
