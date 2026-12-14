//! Read-only VBA project parsing, MS-OVBA decompression, module metadata, and
//! VBA lexing for Teburu.
//!
//! This first slice implements the safe, read-only front end of the VBA
//! runtime:
//!
//! - **CFB container reader** ([`VbaContainer`]): opens `vbaProject.bin` bytes
//!   through the `cfb` plumbing crate with strict validation, bounded
//!   extraction, no filesystem access, and no mutation API.
//! - **MS-OVBA compression** ([`compression`]): in-house section 2.4.1
//!   compressed-container decompression with typed errors and bounds, plus a
//!   deterministic compressor for synthetic fixtures.
//! - **Metadata parsing** ([`dir`], [`project_text`], [`project`]): parses
//!   `PROJECT`, `PROJECTwm`, and decompressed `VBA/dir` records including
//!   project information, references, module records, protection state, and
//!   module source streams decoded with legacy code pages.
//! - **Module metadata** ([`module`]): header attributes (`VB_Name`,
//!   `VB_Base`, ...), module options, and a tolerant procedure/event index.
//! - **Lexer** ([`lexer`]): span-carrying VBA tokens, case-insensitive
//!   keywords, literals, comments, line continuations, labels, and errors.
//! - **Synthetic fixtures** ([`fixture`]): builder for valid synthetic
//!   `vbaProject.bin` projects and, with the `fixtures` feature, minimal
//!   macro-enabled `.xlsm` packages.
//!
//! Macro execution is intentionally not part of this slice. Protected or
//! hidden projects parse successfully, but [`VbaProject::ensure_executable`]
//! rejects execution until a host-supplied password verifier approves it.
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

#![forbid(unsafe_code)]

pub mod compression;
pub mod container;
pub mod dir;
mod encoding;
pub mod error;
pub mod fixture;
pub mod lexer;
pub mod module;
pub mod project;
pub mod project_text;
pub mod protection;
mod warning;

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
pub use lexer::{
    Keyword, LexError, LexErrorKind, LexOutput, Lexer, LexerLimits, NumberBase, NumberLiteral,
    Span, Token, TokenKind, lex, lex_checked,
};
pub use module::{
    ModuleHeader, ModuleKind, ModuleMetadata, ModuleOptions, OptionCompare, ParamDecl, PassMode,
    ProcedureDecl, ProcedureKind, Visibility, parse_module_header, parse_procedure_declarations,
};
pub use project::{ProjectMetadata, ProjectPasswordVerifier, VbaProject};
pub use project_text::{
    NameMap, ProjectDocument, ProjectText, parse_project_text, parse_project_wm,
};
pub use protection::{ProjectProtection, ProjectVisibility, ProtectionFlags, ProtectionState};
pub use warning::VbaWarning;
