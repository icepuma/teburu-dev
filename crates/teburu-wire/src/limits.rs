//! Default resource limits for the canonical codecs.
//!
//! Each constant mirrors the `DEFAULT` associated constant of the corresponding limits
//! type and can be used to construct custom limit values with struct update syntax.

use crate::base64::Base64Limits;
use crate::json::JsonLimits;
use crate::ndjson::NdjsonLimits;

/// Default JSON parser limits (`JsonLimits::DEFAULT`).
pub const JSON: JsonLimits = JsonLimits::DEFAULT;

/// Default NDJSON parser limits (`NdjsonLimits::DEFAULT`).
pub const NDJSON: NdjsonLimits = NdjsonLimits::DEFAULT;

/// Default Base64 decoding limits (`Base64Limits::DEFAULT`).
pub const BASE64: Base64Limits = Base64Limits::DEFAULT;
