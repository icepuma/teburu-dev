//! WebAssembly and TypeScript facade for the Teburu runtime.
//!
//! `teburu-wasm` is a thin `wasm-bindgen` facade over the native `teburu`
//! Rust facade. It contains no business logic: every operation delegates to
//! the existing import, graph, calculation, runtime, bundle, VBA, and wire
//! APIs. See `docs/WASM.md` for the JavaScript/TypeScript design guide and
//! `docs/adr/0024-wasm-ts-facade-and-target-matrix.md` for the target matrix.
//!
//! # Exports
//!
//! - [`WorkbookHandle`] (`js_name = "Workbook"`) — import, inspect, edit,
//!   recalculate, query the property graph, export/import lossless bundles,
//!   and emit workbook bytes.
//! - [`runtime::WorkbookRuntimeHandle`] (`js_name = "WorkbookRuntime"`) —
//!   binding manifest validation, typed inputs/outputs, suspend/resume
//!   workflows, host capability callbacks, validation, error explanation, and
//!   session introspection (feature `runtime`, enabled by default).
//! - [`vba::VbaProjectHandle`] (`js_name = "VbaProject"`) and
//!   [`vba::VbaSessionHandle`] (`js_name = "VbaSession"`) — read-only project
//!   inspection, explicit macro invocation, resumable prompts/messages/forms/
//!   capabilities, events, and effect reporting (feature `vba`, enabled by
//!   default).
//!
//! Every fallible export throws a JS `Error` (`name = "TeburuError"`) carrying
//! `code`, `message`, and structured `details` (see the error section in
//! `docs/WASM.md`).
//!
//! # Lifecycle
//!
//! wasm-bindgen generates an explicit `free()` method for every exported
//! class (and `wasm-bindgen` releases support `using`/`Symbol.dispose` where
//! available). Call `free()` when finished or wrap handles in a scope; see
//! `docs/WASM.md` for memory guidance.

#![forbid(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod error;
mod host_json;
#[cfg(feature = "runtime")]
mod runtime;
mod util;
#[cfg(feature = "vba")]
mod vba;
mod workbook;

#[cfg(feature = "runtime")]
#[cfg_attr(docsrs, doc(cfg(feature = "runtime")))]
pub use runtime::WorkbookRuntimeHandle;
#[cfg(feature = "vba")]
#[cfg_attr(docsrs, doc(cfg(feature = "vba")))]
pub use vba::{VbaProjectHandle, VbaSessionHandle};
pub use workbook::WorkbookHandle;

#[cfg(feature = "runtime")]
use error::WasmError;
#[cfg(feature = "runtime")]
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::*;

/// Workspace package version string.
#[wasm_bindgen(js_name = "VERSION")]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Enables the development-only console panic hook (`panic-hook` feature).
///
/// Not enabled in release builds by default; panics in production are trapped
/// as WebAssembly runtime errors, while ordinary validation/API failures are
/// returned as typed `TeburuError` objects.
#[wasm_bindgen(js_name = "initPanicHook")]
#[cfg_attr(docsrs, doc(cfg(feature = "panic-hook")))]
pub fn init_panic_hook() {
    #[cfg(feature = "panic-hook")]
    console_error_panic_hook::set_once();
}

/// Parses a versioned binding manifest JSON document or JS object into a
/// canonical `BindingManifestDto` JS object.
#[cfg(feature = "runtime")]
#[cfg_attr(docsrs, doc(cfg(feature = "runtime")))]
#[wasm_bindgen(js_name = "parseManifest")]
pub fn parse_manifest(manifest: JsValue) -> Result<JsValue, JsValue> {
    let result = (|| -> Result<JsValue, WasmError> {
        let parsed = util::manifest_from_js(manifest)?;
        let dto = util::manifest_dto(&parsed)?;
        util::to_js_serializable(&dto)
    })();
    result.map_err(|error| error.to_js())
}

/// Encodes a JS manifest object/string as canonical `teburu.runtime.manifest.v1`
/// JSON.
#[cfg(feature = "runtime")]
#[cfg_attr(docsrs, doc(cfg(feature = "runtime")))]
#[wasm_bindgen(js_name = "encodeManifestJson")]
pub fn encode_manifest_json(manifest: JsValue) -> Result<String, JsValue> {
    let result = (|| -> Result<String, WasmError> {
        let parsed = util::manifest_from_js(manifest)?;
        teburu::runtime::manifest_to_json(&parsed).map_err(error::map_facade)
    })();
    result.map_err(|error| error.to_js())
}

/// Returns the versioned bundle/schema summary for diagnostics.
#[wasm_bindgen(js_name = "schemaInfo")]
pub fn schema_info() -> Result<JsValue, JsValue> {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct SchemaInfo<'a> {
        version: &'a str,
        manifest_schema: &'a str,
        runtime_schema_version: u32,
        bundle_schema: &'a str,
        bundle_schema_version: u32,
        request_protocol_version: u32,
    }
    let value = SchemaInfo {
        version: env!("CARGO_PKG_VERSION"),
        manifest_schema: teburu::teburu_wire::runtime::MANIFEST_SCHEMA_ID,
        runtime_schema_version: teburu::teburu_wire::runtime::RUNTIME_SCHEMA_VERSION,
        bundle_schema: teburu::teburu_wire::bundle::SCHEMA_ID,
        bundle_schema_version: teburu::teburu_wire::bundle::SCHEMA_VERSION,
        request_protocol_version: teburu::teburu_runtime::REQUEST_PROTOCOL_VERSION,
    };
    util::to_js_serializable(&value).map_err(|error| error.to_js())
}
