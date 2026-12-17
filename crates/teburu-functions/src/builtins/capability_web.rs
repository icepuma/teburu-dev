//! Web, XML, and external capability worksheet functions (M6-14).
//!
//! * `ENCODEURL`: pure deterministic RFC 3986 percent-encoding of UTF-8 bytes.
//! * `FILTERXML`: bounded in-house XML parser (no DTD/entity expansion) and
//!   XPath subset (element axes, nested scalar functions, wildcards, indexed/last and
//!   numeric, string and bounded boolean predicates, namespace tests, attribute selection).
//! * `WEBSERVICE`: requires the injected `network` host capability with
//!   deterministic URL validation, allowlist, request/response size, and
//!   simulated latency/timeout limits. No ambient network access is performed.
//! * `STOCKHISTORY`, `IMAGE`, `RTD`, `FIELDVALUE`, `ENTITY`, `GETPIVOTDATA`:
//!   capability-gated external functions returning Excel-compatible
//!   unavailable results (`#N/A`, `#REF!`, `#GETTING_DATA`) and diagnostics
//!   when host capabilities are absent, or deterministic mock payloads when
//!   supplied (see [`super::capability_helpers`]).
//! * `HYPERLINK`: pure link/friendly-name value helper (no navigation side
//!   effect, as no host UI capability exists in the calculation engine).

mod xml;

use xml::fn_filterxml;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use teburu_core::value::ExcelError;

use teburu_calc::coerce::Locale;
use teburu_calc::error::{EvalError, FunctionError, FunctionResult};
use teburu_calc::registry::{
    ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry, RegistryError,
};
use teburu_calc::value::Value;

use super::capability_helpers::{
    CapabilityLookup, argument_key_from_values, lookup_capability, parse_payload,
};
use super::{meta, register_native};
use teburu_calc::helpers::{arg_text, arg_value, is_missing_slot};

const MAX_XML_BYTES: usize = 65_536;
const MAX_XML_DEPTH: usize = 64;
const MAX_XML_NODES: usize = 8_192;
const MAX_XML_ATTRS: usize = 64;
const MAX_XPATH_CHARS: usize = 1_024;
const DEFAULT_MAX_REQUEST_BYTES: u64 = 2_048;
const DEFAULT_MAX_RESPONSE_BYTES: u64 = 65_536;
const DEFAULT_TIMEOUT_MS: u64 = 5_000;

pub(crate) fn register(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    let web = FunctionCategory::Web;
    let info = FunctionCategory::Information;
    let lookup = FunctionCategory::Lookup;
    register_native(
        registry,
        meta("ENCODEURL", 1, Some(1), web).with_array_behavior(ArrayBehavior::ElementwiseLifted),
        "ENCODEURL",
        fn_encodeurl,
    )?;
    register_native(
        registry,
        meta("FILTERXML", 2, Some(2), web).with_array_behavior(ArrayBehavior::ArrayAware),
        "FILTERXML",
        fn_filterxml,
    )?;
    register_native(
        registry,
        meta("WEBSERVICE", 1, Some(1), web).with_capability("network"),
        "WEBSERVICE",
        fn_webservice,
    )?;
    register_native(
        registry,
        meta("STOCKHISTORY", 2, None, info)
            .with_prefix("_xlfn.")
            .with_capability("linked-data")
            .with_capability("network")
            .with_array_behavior(ArrayBehavior::ArrayAware),
        "STOCKHISTORY",
        fn_stockhistory,
    )?;
    register_native(
        registry,
        meta("IMAGE", 1, Some(5), lookup)
            .with_prefix("_xlfn.")
            .with_capability("image"),
        "IMAGE",
        fn_image,
    )?;
    register_native(
        registry,
        meta("RTD", 3, None, lookup).with_capability("rtd"),
        "RTD",
        fn_rtd,
    )?;
    register_native(
        registry,
        meta("FIELDVALUE", 2, Some(2), lookup).with_capability("linked-data"),
        "FIELDVALUE",
        fn_fieldvalue,
    )?;
    register_native(
        registry,
        meta("ENTITY", 1, Some(1), lookup).with_capability("linked-data"),
        "ENTITY",
        fn_entity,
    )?;
    register_native(
        registry,
        meta("GETPIVOTDATA", 2, None, lookup).with_capability("pivot"),
        "GETPIVOTDATA",
        fn_getpivotdata,
    )?;
    register_native(
        registry,
        meta("HYPERLINK", 1, Some(2), lookup).with_array_behavior(ArrayBehavior::Scalar),
        "HYPERLINK",
        fn_hyperlink,
    )?;
    Ok(())
}

fn excel_from(result: Result<Value, ExcelError>) -> FunctionResult<Value> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Ok(Value::Error(error)),
    }
}

fn encode_url_component(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        let ch = *byte;
        let unreserved = ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            output.push(ch as char);
        } else {
            output.push('%');
            output.push(HEX[(ch >> 4) as usize] as char);
            output.push(HEX[(ch & 0x0F) as usize] as char);
        }
    }
    output
}

fn fn_encodeurl(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let raw = arg_value(ctx, args, 0).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Value,
        })?;
        let locale = ctx.locale().clone();
        match raw {
            Value::Error(error) => Err(error),
            Value::Array(array) => {
                let mut values = Vec::with_capacity(array.len());
                for value in array.values() {
                    values.push(match value {
                        Value::Error(error) => Value::Error(*error),
                        other => match teburu_calc::coerce::coerce_to_text(other, &locale) {
                            Ok(text) => Value::Text(encode_url_component(&text)),
                            Err(error) => Value::Error(error),
                        },
                    });
                }
                let array = ctx
                    .make_array(array.rows(), array.cols(), values)
                    .map_err(|_| ExcelError::Value)?;
                Ok(Value::Array(array))
            }
            Value::Reference(reference) => {
                let array = ctx
                    .reference_to_array(&reference)
                    .map_err(|_| ExcelError::Value)?;
                let mut values = Vec::with_capacity(array.len());
                for value in array.values() {
                    values.push(match value {
                        Value::Error(error) => Value::Error(*error),
                        other => match teburu_calc::coerce::coerce_to_text(other, &locale) {
                            Ok(text) => Value::Text(encode_url_component(&text)),
                            Err(error) => Value::Error(error),
                        },
                    });
                }
                let array = ctx
                    .make_array(array.rows(), array.cols(), values)
                    .map_err(|_| ExcelError::Value)?;
                Ok(Value::Array(array))
            }
            other => Ok(Value::Text(encode_url_component(
                &teburu_calc::coerce::coerce_to_text(&other, &locale)?,
            ))),
        }
    })();
    excel_from(result)
}

#[derive(Debug, Default)]
struct XmlNode {
    offset: usize,
    // Source order and byte spans of direct text nodes in the element string value.
    parts: Vec<(usize, std::ops::Range<usize>)>,
    id: usize,
    last: usize,
    name: String,
    namespace: Option<Rc<str>>,
    declarations: Vec<(String, String)>,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<XmlNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum XmlError {
    Invalid,
    Limit(&'static str, u64),
}

struct XmlParser {
    chars: Vec<char>,
    pos: usize,
    node_count: usize,
}

#[derive(Debug, Clone)]
enum Predicate {
    Position(Comparison, Position),
    Test(Field, Test),
    Or(Box<Self>, Box<Self>),
    And(Box<Self>, Box<Self>),
    Not(Box<Self>),
}

#[derive(Debug, Clone)]
enum Field {
    Element,
    Name,
    LocalName,
    Namespace,
    Normalized,
    Text,
    Attribute(String),
    Child(String),
}

#[derive(Debug, Clone)]
enum Test {
    Exists,
    Equal(String, bool),
    Numeric(Comparison, f64),
    Contains(String),
    StartsWith(String),
}

#[derive(Debug, Clone, Copy)]
enum Position {
    Index(usize),
    FromLast(usize),
}

#[derive(Debug, Clone, Copy)]
enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepName {
    Wildcard,
    Namespace,
    Element,
    Attribute,
    Text,
}

#[derive(Debug, Clone)]
struct XPathStep {
    axis: xml::Axis,
    descendant: bool,
    kind: StepName,
    name: String,
    predicates: Vec<Predicate>,
}

fn parse_http_url(url: &str) -> Option<(String, String)> {
    if url.is_empty() || url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let rest = if lower.starts_with("http://") {
        &url[7..]
    } else if lower.starts_with("https://") {
        &url[8..]
    } else {
        return None;
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host_port = authority;
    let host = if host_port.starts_with('[') {
        let end = host_port.find(']')?;
        &host_port[..=end]
    } else if let Some((host, port)) = host_port.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        host
    } else {
        host_port
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), lower))
}

fn host_allowed(host: &str, allowlist: &str) -> bool {
    for entry in allowlist.split(',') {
        let entry = entry.trim().to_ascii_lowercase();
        if entry.is_empty() {
            continue;
        }
        if entry == "*" || entry == host {
            return true;
        }
        if let Some(suffix) = entry.strip_prefix("*.")
            && host.ends_with(&format!(".{suffix}"))
        {
            return true;
        }
    }
    false
}

fn fn_webservice(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let url = match arg_text(ctx, args, 0) {
        Ok(url) => url,
        Err(FunctionError::Excel(error)) => return Ok(Value::Error(error)),
        Err(FunctionError::Eval(error)) => return Err(FunctionError::Eval(error)),
    };
    let Some((host, _lower_url)) = parse_http_url(&url) else {
        return Ok(Value::Error(ExcelError::Value));
    };
    if ctx.capability("network").is_none() {
        ctx.record_capability_issue("WEBSERVICE", "network");
        return Ok(Value::Error(ExcelError::Na));
    }
    if let Some(allowlist) = ctx.capability("network.allowlist")
        && !host_allowed(&host, &allowlist)
    {
        ctx.record_capability_issue("WEBSERVICE", "network.allowlist");
        return Ok(Value::Error(ExcelError::Value));
    }
    let max_request = capability_u64(ctx, "network.max_request_bytes", DEFAULT_MAX_REQUEST_BYTES);
    if url.len() as u64 > max_request {
        return Ok(Value::Error(ExcelError::Value));
    }
    let max_response = capability_u64(
        ctx,
        "network.max_response_bytes",
        DEFAULT_MAX_RESPONSE_BYTES,
    );
    let timeout = capability_u64(ctx, "network.timeout_ms", DEFAULT_TIMEOUT_MS);
    let latency_key = format!("network.latency.{url}");
    if let Some(latency) = ctx
        .capability(&latency_key)
        .and_then(|value| value.trim().parse::<u64>().ok())
        && latency >= timeout
    {
        return Ok(Value::Error(ExcelError::Value));
    }
    let response_key = format!("network.response.{url}");
    if let Some(payload) = ctx.capability(&response_key) {
        let trimmed = payload.trim();
        let lower = trimmed.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "timeout" | "#timeout" | "denied" | "blocked"
        ) {
            return Ok(Value::Error(ExcelError::Value));
        }
        let value = parse_payload(&payload);
        if let Value::Text(body) = &value
            && body.len() as u64 > max_response
        {
            return Ok(Value::Error(ExcelError::Value));
        }
        return Ok(value);
    }
    match lookup_capability(ctx, "WEBSERVICE", &["network"], &url) {
        CapabilityLookup::Missing => Ok(Value::Error(ExcelError::Na)),
        CapabilityLookup::Pending => Ok(Value::Error(ExcelError::GettingData)),
        CapabilityLookup::Value(Value::Text(body)) => {
            if body.len() as u64 > max_response {
                Ok(Value::Error(ExcelError::Value))
            } else {
                Ok(Value::Text(body))
            }
        }
        CapabilityLookup::Value(value) => Ok(value),
    }
}

fn evaluated_text_values(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> Result<Vec<Value>, ExcelError> {
    let mut values = Vec::with_capacity(args.len());
    for index in 0..args.len() {
        let value = arg_value(ctx, args, index).map_err(|error| match error {
            FunctionError::Excel(error) => error,
            FunctionError::Eval(_) => ExcelError::Value,
        })?;
        if let Value::Error(error) = value {
            return Err(error);
        }
        values.push(value);
    }
    Ok(values)
}

fn external_call(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    function: &str,
    required: &[&str],
    absent_error: ExcelError,
) -> FunctionResult<Value> {
    let locale: Locale = ctx.locale().clone();
    let values = match evaluated_text_values(ctx, args) {
        Ok(values) => values,
        Err(error) => return Ok(Value::Error(error)),
    };
    let key = match argument_key_from_values(&values, &locale) {
        Ok(key) => key,
        Err(error) => return Ok(Value::Error(error)),
    };
    Ok(match lookup_capability(ctx, function, required, &key) {
        CapabilityLookup::Missing => Value::Error(absent_error),
        CapabilityLookup::Pending => Value::Error(ExcelError::GettingData),
        CapabilityLookup::Value(value) => value,
    })
}

fn fn_stockhistory(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    // Validate the first two arguments are present even when capability is absent.
    if let Err(error) = evaluated_text_values(ctx, &args[..args.len().min(2)]) {
        return Ok(Value::Error(error));
    }
    external_call(
        ctx,
        args,
        "STOCKHISTORY",
        &["linked-data", "network"],
        ExcelError::Na,
    )
}

fn fn_image(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let source = match arg_value(ctx, args, 0) {
        Ok(value) => value,
        Err(FunctionError::Excel(error)) => return Ok(Value::Error(error)),
        Err(FunctionError::Eval(error)) => return Err(FunctionError::Eval(error)),
    };
    let locale = ctx.locale().clone();
    match teburu_calc::coerce::coerce_to_text(&source, &locale) {
        Ok(text) if text.is_empty() => return Ok(Value::Error(ExcelError::Value)),
        Ok(_) => {}
        Err(error) => return Ok(Value::Error(error)),
    }
    external_call(ctx, args, "IMAGE", &["image"], ExcelError::Na)
}

fn fn_rtd(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    external_call(ctx, args, "RTD", &["rtd"], ExcelError::Na)
}

fn fn_fieldvalue(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let values = match evaluated_text_values(ctx, args) {
        Ok(values) => values,
        Err(error) => return Ok(Value::Error(error)),
    };
    let locale = ctx.locale().clone();
    let key = match argument_key_from_values(&values, &locale) {
        Ok(key) => key,
        Err(error) => return Ok(Value::Error(error)),
    };
    if ctx.capability("linked-data").is_none() {
        ctx.record_capability_issue("FIELDVALUE", "linked-data");
        return Ok(Value::Error(ExcelError::Na));
    }
    let field_key = values
        .get(1)
        .and_then(|value| teburu_calc::coerce::coerce_to_text(value, &locale).ok())
        .unwrap_or_default();
    for candidate in [key.as_str(), field_key.as_str()] {
        if candidate.is_empty() {
            continue;
        }
        if let Some(payload) = ctx.capability(&format!("linked-data.FIELDVALUE.{candidate}")) {
            return Ok(parse_payload(&payload));
        }
    }
    if let Some(payload) = ctx.capability("linked-data.FIELDVALUE") {
        return Ok(parse_payload(&payload));
    }
    match lookup_capability(ctx, "FIELDVALUE", &["linked-data"], &key) {
        CapabilityLookup::Missing => Ok(Value::Error(ExcelError::Na)),
        CapabilityLookup::Pending => Ok(Value::Error(ExcelError::GettingData)),
        CapabilityLookup::Value(value) => Ok(value),
    }
}

fn fn_entity(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    external_call(ctx, args, "ENTITY", &["linked-data"], ExcelError::Na)
}

fn fn_getpivotdata(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    if args.len() > 2 && !(args.len() - 2).is_multiple_of(2) {
        return Ok(Value::Error(ExcelError::Value));
    }
    external_call(ctx, args, "GETPIVOTDATA", &["pivot"], ExcelError::Ref)
}

fn fn_hyperlink(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let location = arg_text(ctx, args, 0).map_err(|error| match error {
            FunctionError::Excel(error) => error,
            FunctionError::Eval(_) => ExcelError::Value,
        })?;
        if !is_missing_slot(args, 1) {
            let friendly = arg_text(ctx, args, 1).map_err(|error| match error {
                FunctionError::Excel(error) => error,
                FunctionError::Eval(_) => ExcelError::Value,
            })?;
            if !friendly.is_empty() {
                return Ok(Value::Text(friendly));
            }
        }
        Ok(Value::Text(location))
    })();
    excel_from(result)
}

fn capability_u64(ctx: &dyn FunctionContext, name: &str, default: u64) -> u64 {
    ctx.capability(name)
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(default)
}
