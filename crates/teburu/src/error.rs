//! Unified typed error for facade convenience APIs.

use std::fmt;

use teburu_calc::EvalError;
use teburu_core::document::DocumentError;
use teburu_core::workbook::WorkbookError;
use teburu_ooxml::OoxmlError;
use teburu_runtime::RuntimeError;
use teburu_vba::{ParseError as VbaParseError, RuntimeError as VbaRuntimeError, VbaError};
use teburu_wire::bundle::BundleError;
use teburu_wire::runtime::RuntimeWireError;

/// Error returned by the `teburu` facade convenience APIs.
///
/// The facade adds no business logic; it simply composes the typed errors of
/// the underlying crates into one enum so callers can use `?` across import,
/// bundle, runtime, validation, emission, and VBA operations.
#[derive(Debug)]
#[non_exhaustive]
pub enum FacadeError {
    /// OOXML import, patching, or emission failed.
    Ooxml(OoxmlError),
    /// Bundle encoding, decoding, validation, restoration, or emission failed.
    Bundle(BundleError),
    /// Runtime wire JSON codec failed.
    RuntimeWire(RuntimeWireError),
    /// Runtime construction or operation failed.
    Runtime(RuntimeError),
    /// Workbook document/model validation failed.
    Workbook(WorkbookError),
    /// Document construction or edit replay failed.
    Document(DocumentError),
    /// Formula evaluation failed (for example exhausted fuel/limits).
    Evaluation(EvalError),
    /// VBA project parsing failed.
    Vba(VbaError),
    /// VBA source/project compilation failed.
    VbaParse(VbaParseError),
    /// VBA macro execution failed.
    VbaRuntime(VbaRuntimeError),
}

impl fmt::Display for FacadeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ooxml(error) => write!(formatter, "OOXML error: {error}"),
            Self::Bundle(error) => write!(formatter, "bundle error: {error}"),
            Self::RuntimeWire(error) => write!(formatter, "runtime wire error: {error}"),
            Self::Runtime(error) => write!(formatter, "runtime error: {error}"),
            Self::Workbook(error) => write!(formatter, "workbook error: {error}"),
            Self::Document(error) => write!(formatter, "document error: {error}"),
            Self::Evaluation(error) => write!(formatter, "evaluation error: {error}"),
            Self::Vba(error) => write!(formatter, "VBA error: {error}"),
            Self::VbaParse(error) => write!(formatter, "VBA parse error: {error}"),
            Self::VbaRuntime(error) => write!(formatter, "VBA runtime error: {error}"),
        }
    }
}

impl std::error::Error for FacadeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Ooxml(error) => Some(error),
            Self::Bundle(error) => Some(error),
            Self::RuntimeWire(error) => Some(error),
            Self::Runtime(error) => Some(error),
            Self::Workbook(error) => Some(error),
            Self::Document(error) => Some(error),
            Self::Evaluation(error) => Some(error),
            Self::Vba(error) => Some(error),
            Self::VbaParse(error) => Some(error),
            Self::VbaRuntime(error) => Some(error),
        }
    }
}

impl From<OoxmlError> for FacadeError {
    fn from(error: OoxmlError) -> Self {
        Self::Ooxml(error)
    }
}

impl From<BundleError> for FacadeError {
    fn from(error: BundleError) -> Self {
        Self::Bundle(error)
    }
}

impl From<RuntimeWireError> for FacadeError {
    fn from(error: RuntimeWireError) -> Self {
        Self::RuntimeWire(error)
    }
}

impl From<RuntimeError> for FacadeError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

impl From<WorkbookError> for FacadeError {
    fn from(error: WorkbookError) -> Self {
        Self::Workbook(error)
    }
}

impl From<DocumentError> for FacadeError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<EvalError> for FacadeError {
    fn from(error: EvalError) -> Self {
        Self::Evaluation(error)
    }
}

impl From<VbaError> for FacadeError {
    fn from(error: VbaError) -> Self {
        Self::Vba(error)
    }
}

impl From<VbaParseError> for FacadeError {
    fn from(error: VbaParseError) -> Self {
        Self::VbaParse(error)
    }
}

impl From<VbaRuntimeError> for FacadeError {
    fn from(error: VbaRuntimeError) -> Self {
        Self::VbaRuntime(error)
    }
}
