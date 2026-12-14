//! Primary Rust facade for Teburu.
//!
//! Re-exports the stable API of the lossless OOXML, graph, calculation, runtime, VBA, and wire crates.

pub use teburu_calc;
pub use teburu_core;
pub use teburu_formula;
pub use teburu_functions;
pub use teburu_graph;
pub use teburu_ooxml;
pub use teburu_runtime;
pub use teburu_vba;
pub use teburu_wire;

/// Workspace package version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
