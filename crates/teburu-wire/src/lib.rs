//! Canonical JSON/NDJSON bundle codecs and versioned wire schemas for Teburu.
//!
//! This crate owns wire serialization plumbing for Teburu's portable
//! `WorkbookBundle` encoding and related schemas. JSON and NDJSON are the normative
//! v1 encodings; any future compact binary format must decode to the identical
//! logical model. The crate has no database, storage-adapter, filesystem, clock, or
//! randomness dependencies.
//!
//! # Basic-crate policy
//!
//! Per [ADR-0013] and the workspace dependency policy, Teburu builds its
//! engine/runtime layers from scratch but delegates general-purpose infrastructure to
//! mature, AGPL-compatible crates. `teburu-wire` is the single home for JSON, NDJSON,
//! and Base64 serialization plumbing, implemented over `serde`, `serde_json`, and
//! `base64`:
//!
//! * Do not hand-roll JSON parsers/writers, Base64 codecs, or hashing code in
//!   `teburu-wire` or other crates.
//! * Other crates should consume these wire helpers (including the re-exported
//!   [`JsonValue`]/[`JsonNumber`]/[`JsonMap`] types) rather than duplicating JSON or
//!   Base64 plumbing.
//!
//! # Modules
//!
//! * [`json`] — serde_json-backed [`JsonValue`] model, input-size and nesting-depth
//!   limited parsers, typed `from_str`/`from_slice` helpers, and deterministic
//!   canonical serialization (including an exact float-zero variant for typed
//!   bundle values).
//! * [`ndjson`] — one canonical JSON value per line with streaming [`NdjsonReader`]
//!   and [`NdjsonWriter`] helpers, CRLF/LF handling, blank/oversized-line rejection,
//!   and line-numbered errors.
//! * [`base64`] — strict RFC 4648 standard padded Base64 encoding/decoding over the
//!   `base64` crate with configurable decode limits.
//! * [`bundle`] — lossless `WorkbookBundle` export/import: canonical single-file
//!   JSON, NDJSON tables + blob directory/ZIP container, graph-only projections,
//!   validation, schema versioning/migrations, and restoration to core domain
//!   types. See `docs/schema/bundle-v1.md` for the normative schema.
//! * [`runtime`] — versioned runtime manifest, input/capability request protocol,
//!   session snapshot, and validation/error-report schemas and canonical JSON
//!   codecs. See `docs/schema/runtime-v1.md` for the normative schema.
//! * [`limits`] — default limit constants for each codec.
//!
//! # Canonical encoding rules (JSON/NDJSON v1)
//!
//! Canonical output is deterministic and newline-free; equal logical values produce
//! identical bytes regardless of input key order or number spelling.
//!
//! * **Portable value model:** `null`, booleans, finite JSON numbers, UTF-8
//!   strings, arrays, and string-keyed objects, matching [`serde_json::Value`].
//!   Non-finite numbers (`NaN`, `±Infinity`) are rejected during canonical
//!   serialization; higher schema layers use explicit tagged encodings.
//! * **Duplicate keys:** parsing follows serde_json semantics — duplicate object keys
//!   are accepted and the **last value wins**. This differs from the earlier
//!   hand-rolled parser in this crate, which rejected duplicates. Schemas and DTO
//!   validation must reject duplicate IDs or entries where the wire contract requires
//!   uniqueness.
//! * **Whitespace:** none. No spaces or newlines appear except those inside JSON strings
//!   (and canonical strings escape raw line breaks, so canonical JSON itself is
//!   newline-free).
//! * **Object keys:** sorted by UTF-8 byte order via serde_json's default
//!   `BTreeMap`-backed `Map`. `serde_json`'s `preserve_order` feature is intentionally
//!   not enabled.
//! * **Strings and numbers:** parsed and emitted using serde_json's standard RFC 8259
//!   implementation (UTF-8 with standard minimal escapes; shortest round-tripping
//!   representation for finite binary64 floats). Numeric zero values, including
//!   `-0.0` and `-0`, are normalized to `0` recursively.
//! * **NDJSON:** each record is exactly one canonical JSON value followed by `\n`.
//!   Decoders also accept `\r\n` line endings, a missing final newline, and reject blank
//!   or whitespace-only lines as well as lines exceeding the configured byte limit.
//!   Errors report the one-based record line number.
//! * **Base64:** RFC 4648 standard alphabet with mandatory canonical `=` padding, no
//!   whitespace or line breaks, and strict rejection of invalid characters, misplaced
//!   or missing padding, and non-zero trailing bits.
//!
//! # Parsing and limits
//!
//! JSON parsing uses serde_json's strict RFC 8259 grammar (no comments, trailing
//! commas, leading zeros, or trailing data) and reports line/column errors. Every
//! codec has configurable resource limits exposed through [`JsonLimits`],
//! [`NdjsonLimits`], and [`Base64Limits`]; the [`limits`] module exports the defaults.
//! JSON parsing checks input size before parsing and container nesting depth after
//! parsing; serde_json's built-in recursion limit (128) also applies while parsing.
//!
//! Default limits: JSON input 256 MiB and nesting depth 128; NDJSON line 64 MiB with
//! the JSON limits per line; Base64 512 MiB encoded input and 384 MiB decoded output.
//! Bundle operations additionally use [`BundleLimits`] (single-file bytes, ZIP entry
//! and uncompressed sizes, graph node/edge counts, package entry/blob counts and
//! sizes, and `teburu_core::Limits`). Callers can raise or lower these per operation
//! with the corresponding limit types. Untrusted input is expected to fail with typed
//! errors rather than panic; the implementation is `forbid(unsafe_code)`.
//!
//! # Example
//!
//! ```
//! use teburu_wire::json::{JsonLimits, parse_str, to_canonical_string};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let value = parse_str(r#"{"b": 1.0, "a": [true, null, "x"]}"#, &JsonLimits::DEFAULT)?;
//! assert_eq!(to_canonical_string(&value)?, r#"{"a":[true,null,"x"],"b":1.0}"#);
//! assert!(parse_str("[1,]", &JsonLimits::DEFAULT).is_err());
//! # Ok(())
//! # }
//! ```
//!
//! [ADR-0013]: https://github.com/icepuma/teburu-dev/blob/main/docs/adr/0013-from-scratch-policy.md

#![forbid(unsafe_code)]

pub mod base64;
pub mod bundle;
pub mod json;
pub mod limits;
pub mod ndjson;
pub mod runtime;
pub mod vba;

pub use base64::{Base64Error, Base64Limits, Base64StreamError};
pub use bundle::{
    BundleBlob, BundleError, BundleFormat, BundleLimits, BundleManifestDto, GraphBundleMetadata,
    ImportedBundle, RestoredBundle, WorkbookBundle, decode_bundle, encode_bundle,
};
pub use json::{
    JsonError, JsonLimits, JsonMap, JsonNumber, JsonValue, canonicalize_value, from_slice,
    from_str, parse_bytes, parse_str, to_canonical_string, to_canonical_string_exact,
    write_canonical, write_canonical_exact,
};
pub use ndjson::{NdjsonError, NdjsonLimits, NdjsonReader, NdjsonWriter};
pub use runtime::{RuntimeWireError, RuntimeWireLimits};
pub use vba::{VBA_SCHEMA_VERSION, VbaInventoryDto, VbaRuntimeErrorDto, VbaSessionSnapshotDto};
