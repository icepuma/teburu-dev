//! Web, XML, and external capability worksheet functions (M6-14).
//!
//! * `ENCODEURL`: pure deterministic RFC 3986 percent-encoding of UTF-8 bytes.
//! * `FILTERXML`: bounded in-house XML parser (no DTD/entity expansion) and
//!   XPath subset (absolute/descendant paths, wildcards, indexed/last and
//!   attribute/text-equality predicates, attribute selection).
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

use teburu_core::value::ExcelError;

use crate::coerce::Locale;
use crate::error::{EvalError, FunctionError, FunctionResult};
use crate::registry::{
    ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionRegistry, RegistryError,
};
use crate::value::Value;

use super::capability_helpers::{
    CapabilityLookup, argument_key_from_values, lookup_capability, parse_payload,
};
use super::{arg_text, arg_value, is_missing_slot, meta, register_native};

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

// ---------------------------------------------------------------------------
// ENCODEURL
// ---------------------------------------------------------------------------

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
            crate::error::FunctionError::Excel(error) => error,
            crate::error::FunctionError::Eval(_) => ExcelError::Value,
        })?;
        let locale = ctx.locale().clone();
        match raw {
            Value::Error(error) => Err(error),
            Value::Array(array) => {
                let mut values = Vec::with_capacity(array.len());
                for value in array.values() {
                    values.push(match value {
                        Value::Error(error) => Value::Error(*error),
                        other => match crate::coerce::coerce_to_text(other, &locale) {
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
                        other => match crate::coerce::coerce_to_text(other, &locale) {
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
                &crate::coerce::coerce_to_text(&other, &locale)?,
            ))),
        }
    })();
    excel_from(result)
}

// ---------------------------------------------------------------------------
// FILTERXML bounded XML parser + XPath subset
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct XmlNode {
    name: String,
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

impl XmlParser {
    fn new(input: &str) -> Result<Self, XmlError> {
        if input.len() > MAX_XML_BYTES {
            return Err(XmlError::Limit("xml_size", MAX_XML_BYTES as u64));
        }
        let mut chars: Vec<char> = input.chars().collect();
        if chars.first() == Some(&'\u{FEFF}') {
            chars.remove(0);
        }
        Ok(Self {
            chars,
            pos: 0,
            node_count: 0,
        })
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn starts_with(&self, pattern: &str) -> bool {
        for (offset, ch) in pattern.chars().enumerate() {
            if self.chars.get(self.pos + offset) != Some(&ch) {
                return false;
            }
        }
        true
    }

    fn advance(&mut self, count: usize) {
        self.pos = (self.pos + count).min(self.chars.len());
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn skip_until(&mut self, pattern: &str) -> Result<(), XmlError> {
        while self.pos < self.chars.len() {
            if self.starts_with(pattern) {
                self.advance(pattern.chars().count());
                return Ok(());
            }
            self.pos += 1;
        }
        Err(XmlError::Invalid)
    }

    fn read_name(&mut self) -> Result<String, XmlError> {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() || matches!(ch, '/' | '>' | '=' | '<') {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(XmlError::Invalid);
        }
        let name: String = self.chars[start..self.pos].iter().collect();
        let first = name.chars().next().ok_or(XmlError::Invalid)?;
        if !(first.is_alphabetic() || first == '_' || first == ':') {
            return Err(XmlError::Invalid);
        }
        Ok(name)
    }

    fn decode_entities(raw: &str) -> Result<String, XmlError> {
        let mut output = String::with_capacity(raw.len());
        let chars: Vec<char> = raw.chars().collect();
        let mut index = 0usize;
        while index < chars.len() {
            if chars[index] != '&' {
                output.push(chars[index]);
                index += 1;
                continue;
            }
            index += 1;
            let start = index;
            while index < chars.len() && chars[index] != ';' {
                if index - start > 16 {
                    return Err(XmlError::Invalid);
                }
                index += 1;
            }
            if index >= chars.len() || chars[index] != ';' {
                return Err(XmlError::Invalid);
            }
            let entity: String = chars[start..index].iter().collect();
            index += 1;
            match entity.as_str() {
                "amp" => output.push('&'),
                "lt" => output.push('<'),
                "gt" => output.push('>'),
                "quot" => output.push('"'),
                "apos" => output.push('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    let value =
                        u32::from_str_radix(&entity[2..], 16).map_err(|_| XmlError::Invalid)?;
                    let ch = char::from_u32(value).ok_or(XmlError::Invalid)?;
                    if (0xD800..=0xDFFF).contains(&value) || value == 0 {
                        return Err(XmlError::Invalid);
                    }
                    output.push(ch);
                }
                _ if entity.starts_with('#') => {
                    let value = entity[1..].parse::<u32>().map_err(|_| XmlError::Invalid)?;
                    let ch = char::from_u32(value).ok_or(XmlError::Invalid)?;
                    if (0xD800..=0xDFFF).contains(&value) || value == 0 {
                        return Err(XmlError::Invalid);
                    }
                    output.push(ch);
                }
                _ => return Err(XmlError::Invalid),
            }
        }
        Ok(output)
    }

    fn parse_attrs(&mut self) -> Result<Vec<(String, String)>, XmlError> {
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('/') | Some('>') | None => break,
                _ => {}
            }
            if attrs.len() >= MAX_XML_ATTRS {
                return Err(XmlError::Limit("xml_attributes", MAX_XML_ATTRS as u64));
            }
            let name = self.read_name()?;
            self.skip_ws();
            if self.peek() != Some('=') {
                return Err(XmlError::Invalid);
            }
            self.pos += 1;
            self.skip_ws();
            let quote = self.peek().ok_or(XmlError::Invalid)?;
            if quote != '"' && quote != '\'' {
                return Err(XmlError::Invalid);
            }
            self.pos += 1;
            let start = self.pos;
            while let Some(ch) = self.peek() {
                if ch == quote {
                    break;
                }
                if ch == '<' {
                    return Err(XmlError::Invalid);
                }
                self.pos += 1;
            }
            if self.peek() != Some(quote) {
                return Err(XmlError::Invalid);
            }
            let raw: String = self.chars[start..self.pos].iter().collect();
            self.pos += 1;
            let value = Self::decode_entities(&raw)?;
            if attrs.iter().any(|(existing, _)| existing == &name) {
                return Err(XmlError::Invalid);
            }
            attrs.push((name, value));
        }
        Ok(attrs)
    }

    fn parse_element(&mut self, depth: usize) -> Result<XmlNode, XmlError> {
        if depth > MAX_XML_DEPTH {
            return Err(XmlError::Limit("xml_depth", MAX_XML_DEPTH as u64));
        }
        if self.peek() != Some('<') {
            return Err(XmlError::Invalid);
        }
        self.pos += 1;
        if self.peek() == Some('/') || self.peek() == Some('!') || self.peek() == Some('?') {
            return Err(XmlError::Invalid);
        }
        let name = self.read_name()?;
        self.node_count += 1;
        if self.node_count > MAX_XML_NODES {
            return Err(XmlError::Limit("xml_nodes", MAX_XML_NODES as u64));
        }
        let attrs = self.parse_attrs()?;
        self.skip_ws();
        if self.starts_with("/>") {
            self.advance(2);
            return Ok(XmlNode {
                name,
                attrs,
                text: String::new(),
                children: Vec::new(),
            });
        }
        if self.peek() != Some('>') {
            return Err(XmlError::Invalid);
        }
        self.pos += 1;
        let mut text = String::new();
        let mut children = Vec::new();
        loop {
            if self.pos >= self.chars.len() {
                return Err(XmlError::Invalid);
            }
            if self.starts_with("</") {
                self.advance(2);
                let closing = self.read_name()?;
                self.skip_ws();
                if closing != name || self.peek() != Some('>') {
                    return Err(XmlError::Invalid);
                }
                self.pos += 1;
                break;
            }
            if self.starts_with("<!--") {
                self.advance(4);
                self.skip_until("-->")?;
                continue;
            }
            if self.starts_with("<![CDATA[") {
                self.advance(9);
                let start = self.pos;
                while self.pos < self.chars.len() && !self.starts_with("]]>") {
                    self.pos += 1;
                }
                if self.pos >= self.chars.len() {
                    return Err(XmlError::Invalid);
                }
                let raw: String = self.chars[start..self.pos].iter().collect();
                text.push_str(&raw);
                self.advance(3);
                continue;
            }
            if self.starts_with("<?") {
                self.advance(2);
                self.skip_until("?>")?;
                continue;
            }
            if self.peek() == Some('<') {
                if self.starts_with("<!") {
                    return Err(XmlError::Invalid);
                }
                let child = self.parse_element(depth + 1)?;
                children.push(child);
                continue;
            }
            let start = self.pos;
            while let Some(ch) = self.peek() {
                if ch == '<' {
                    break;
                }
                self.pos += 1;
            }
            let raw: String = self.chars[start..self.pos].iter().collect();
            if raw.contains("]]>") {
                return Err(XmlError::Invalid);
            }
            let decoded = Self::decode_entities(&raw)?;
            text.push_str(&decoded);
        }
        Ok(XmlNode {
            name,
            attrs,
            text,
            children,
        })
    }

    fn parse_document(mut self) -> Result<XmlNode, XmlError> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                self.advance(2);
                self.skip_until("?>")?;
            } else if self.starts_with("<!--") {
                self.advance(4);
                self.skip_until("-->")?;
            } else if self.starts_with("<!") {
                return Err(XmlError::Invalid);
            } else {
                break;
            }
        }
        let root = self.parse_element(0)?;
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                self.advance(2);
                self.skip_until("?>")?;
            } else if self.starts_with("<!--") {
                self.advance(4);
                self.skip_until("-->")?;
            } else if self.pos < self.chars.len() {
                return Err(XmlError::Invalid);
            } else {
                break;
            }
        }
        Ok(root)
    }
}

impl XmlNode {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn text_content(&self, out: &mut String) {
        out.push_str(&self.text);
        for child in &self.children {
            child.text_content(out);
        }
    }
}

#[derive(Debug, Clone)]
enum Predicate {
    Index(usize),
    Last,
    AttrEquals(String, String),
    AttrExists(String),
    TextEquals(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepName {
    Wildcard,
    Element,
    Attribute,
}

#[derive(Debug, Clone)]
struct XPathStep {
    descendant: bool,
    kind: StepName,
    name: String,
    predicates: Vec<Predicate>,
}

fn split_union(expression: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut bracket_depth = 0usize;
    let mut quote: Option<char> = None;
    for ch in expression.chars() {
        match quote {
            Some(q) => {
                current.push(ch);
                if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    current.push(ch);
                }
                '[' => {
                    bracket_depth += 1;
                    current.push(ch);
                }
                ']' => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    current.push(ch);
                }
                '|' if bracket_depth == 0 => {
                    parts.push(current.trim().to_owned());
                    current.clear();
                }
                _ => current.push(ch),
            },
        }
    }
    parts.push(current.trim().to_owned());
    parts
}

fn parse_predicate(raw: &str) -> Result<Predicate, ExcelError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(ExcelError::Value);
    }
    if text == "last()" {
        return Ok(Predicate::Last);
    }
    if let Ok(index) = text.parse::<usize>() {
        if index == 0 {
            return Err(ExcelError::Value);
        }
        return Ok(Predicate::Index(index));
    }
    if let Some(attr) = text.strip_prefix('@') {
        if let Some((name, value)) = attr.split_once('=') {
            let value = value.trim();
            if value.len() < 2 {
                return Err(ExcelError::Value);
            }
            let quote = value.chars().next().ok_or(ExcelError::Value)?;
            if (quote != '\'' && quote != '"') || !value.ends_with(quote) {
                return Err(ExcelError::Value);
            }
            let value = value[1..value.len() - 1].to_owned();
            return Ok(Predicate::AttrEquals(name.trim().to_owned(), value));
        }
        return Ok(Predicate::AttrExists(attr.trim().to_owned()));
    }
    if let Some(inner) = text.strip_prefix("text()") {
        let inner = inner.trim();
        if let Some((_, value)) = inner.split_once('=') {
            let value = value.trim();
            if value.len() < 2 {
                return Err(ExcelError::Value);
            }
            let quote = value.chars().next().ok_or(ExcelError::Value)?;
            if (quote != '\'' && quote != '"') || !value.ends_with(quote) {
                return Err(ExcelError::Value);
            }
            return Ok(Predicate::TextEquals(value[1..value.len() - 1].to_owned()));
        }
    }
    Err(ExcelError::Value)
}

fn parse_xpath(expression: &str) -> Result<Vec<XPathStep>, ExcelError> {
    let text = expression.trim();
    if text.is_empty() || text.chars().count() > MAX_XPATH_CHARS {
        return Err(ExcelError::Value);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    let mut steps = Vec::new();
    let mut first = true;
    while index < chars.len() {
        let mut descendant = false;
        if chars[index] == '/' {
            if chars.get(index + 1) == Some(&'/') {
                descendant = true;
                index += 2;
            } else {
                index += 1;
            }
        } else if !first {
            return Err(ExcelError::Value);
        }
        first = false;
        let start = index;
        while index < chars.len() && !matches!(chars[index], '/' | '[') {
            index += 1;
        }
        let raw_name: String = chars[start..index].iter().collect();
        let raw_name = raw_name.trim().to_owned();
        if raw_name.is_empty() {
            return Err(ExcelError::Value);
        }
        let (kind, name) = if raw_name == "*" {
            (StepName::Wildcard, "*".to_owned())
        } else if let Some(attr) = raw_name.strip_prefix('@') {
            if attr.is_empty() {
                return Err(ExcelError::Value);
            }
            (StepName::Attribute, attr.to_owned())
        } else {
            (StepName::Element, raw_name)
        };
        let mut predicates = Vec::new();
        while index < chars.len() && chars[index] == '[' {
            index += 1;
            let pred_start = index;
            let mut depth = 1usize;
            let mut quote: Option<char> = None;
            while index < chars.len() {
                let ch = chars[index];
                match quote {
                    Some(q) => {
                        if ch == q {
                            quote = None;
                        }
                    }
                    None => match ch {
                        '\'' | '"' => quote = Some(ch),
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    },
                }
                index += 1;
            }
            if index >= chars.len() || depth != 0 {
                return Err(ExcelError::Value);
            }
            let raw_pred: String = chars[pred_start..index].iter().collect();
            index += 1;
            predicates.push(parse_predicate(&raw_pred)?);
        }
        steps.push(XPathStep {
            descendant,
            kind,
            name,
            predicates,
        });
    }
    if steps.is_empty() {
        return Err(ExcelError::Value);
    }
    Ok(steps)
}

fn local_name(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

fn collect_descendants<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    for child in &node.children {
        out.push(child);
        collect_descendants(child, out);
    }
}

fn collect_all_descendants<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    for child in &node.children {
        out.push(child);
        collect_descendants(child, out);
    }
}

fn node_matches_name(node: &XmlNode, step: &XPathStep) -> bool {
    if step.kind == StepName::Wildcard {
        return true;
    }
    node.name == step.name || local_name(&node.name) == step.name
}

fn predicate_matches(node: &XmlNode, predicate: &Predicate) -> bool {
    match predicate {
        Predicate::Index(_) | Predicate::Last => true,
        Predicate::AttrEquals(name, value) => node.attr(name) == Some(value.as_str()),
        Predicate::AttrExists(name) => node.attr(name).is_some(),
        Predicate::TextEquals(value) => {
            let mut text = String::new();
            node.text_content(&mut text);
            text == *value
        }
    }
}

fn apply_predicates<'a>(
    nodes: Vec<&'a XmlNode>,
    predicates: &[Predicate],
) -> Result<Vec<&'a XmlNode>, ExcelError> {
    let mut current = nodes;
    for predicate in predicates {
        match predicate {
            Predicate::Index(index) => {
                let Some(node) = current.get(index - 1) else {
                    return Err(ExcelError::Value);
                };
                current = vec![*node];
            }
            Predicate::Last => {
                let Some(node) = current.last() else {
                    return Err(ExcelError::Value);
                };
                current = vec![*node];
            }
            other => {
                current.retain(|node| predicate_matches(node, other));
            }
        }
    }
    Ok(current)
}

fn evaluate_xpath(root: &XmlNode, steps: &[XPathStep]) -> Result<Vec<String>, ExcelError> {
    let first = steps.first().ok_or(ExcelError::Value)?;
    let mut nodes: Vec<&XmlNode> = if first.descendant {
        let mut out = Vec::new();
        if node_matches_name(root, first) {
            out.push(root);
        }
        collect_all_descendants(root, &mut out);
        out.retain(|node| node_matches_name(node, first));
        out
    } else {
        let mut out = Vec::new();
        if node_matches_name(root, first) {
            out.push(root);
        }
        out
    };
    nodes = apply_predicates(nodes, &first.predicates)?;
    if first.kind == StepName::Attribute {
        return nodes
            .into_iter()
            .map(|node| {
                node.attr(&first.name)
                    .map(str::to_owned)
                    .ok_or(ExcelError::Value)
            })
            .collect();
    }
    for step in steps.iter().skip(1) {
        if step.kind == StepName::Attribute {
            let mut values = Vec::new();
            for node in nodes {
                if let Some(value) = node.attr(&step.name) {
                    values.push(value.to_owned());
                }
            }
            if values.is_empty() {
                return Err(ExcelError::Value);
            }
            return Ok(values);
        }
        let mut next: Vec<&XmlNode> = Vec::new();
        for node in nodes {
            if step.descendant {
                collect_descendants(node, &mut next);
            } else {
                next.extend(node.children.iter());
            }
        }
        next.retain(|node| node_matches_name(node, step));
        next = apply_predicates(next, &step.predicates)?;
        nodes = next;
    }
    let mut values = Vec::with_capacity(nodes.len());
    for node in nodes {
        let mut text = String::new();
        node.text_content(&mut text);
        values.push(text);
    }
    Ok(values)
}

fn fn_filterxml(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let xml = match arg_text(ctx, args, 0) {
        Ok(xml) => xml,
        Err(FunctionError::Excel(error)) => return Ok(Value::Error(error)),
        Err(FunctionError::Eval(error)) => return Err(FunctionError::Eval(error)),
    };
    let xpath = match arg_text(ctx, args, 1) {
        Ok(xpath) => xpath,
        Err(FunctionError::Excel(error)) => return Ok(Value::Error(error)),
        Err(FunctionError::Eval(error)) => return Err(FunctionError::Eval(error)),
    };
    if xpath.chars().count() > MAX_XPATH_CHARS {
        return Err(FunctionError::Eval(EvalError::ResourceLimitExceeded {
            resource: "xpath_size",
            limit: MAX_XPATH_CHARS as u64,
        }));
    }
    let parser = match XmlParser::new(&xml) {
        Ok(parser) => parser,
        Err(XmlError::Limit(resource, limit)) => {
            return Err(FunctionError::Eval(EvalError::ResourceLimitExceeded {
                resource,
                limit,
            }));
        }
        Err(XmlError::Invalid) => return Ok(Value::Error(ExcelError::Value)),
    };
    let root = match parser.parse_document() {
        Ok(root) => root,
        Err(XmlError::Limit(resource, limit)) => {
            return Err(FunctionError::Eval(EvalError::ResourceLimitExceeded {
                resource,
                limit,
            }));
        }
        Err(XmlError::Invalid) => return Ok(Value::Error(ExcelError::Value)),
    };
    let unions = split_union(&xpath);
    let mut values = Vec::new();
    for union in unions {
        if union.is_empty() {
            continue;
        }
        let steps = match parse_xpath(&union) {
            Ok(steps) => steps,
            Err(error) => return Ok(Value::Error(error)),
        };
        match evaluate_xpath(&root, &steps) {
            Ok(found) => values.extend(found.into_iter().map(Value::Text)),
            Err(error) => return Ok(Value::Error(error)),
        }
    }
    match values.len() {
        0 => Ok(Value::Error(ExcelError::Value)),
        1 => Ok(values
            .into_iter()
            .next()
            .unwrap_or(Value::Error(ExcelError::Value))),
        count => {
            let array = ctx
                .make_array(count, 1, values)
                .map_err(FunctionError::Eval)?;
            Ok(Value::Array(array))
        }
    }
}

// ---------------------------------------------------------------------------
// WEBSERVICE
// ---------------------------------------------------------------------------

fn capability_u64(ctx: &dyn FunctionContext, name: &str, default: u64) -> u64 {
    ctx.capability(name)
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(default)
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

// ---------------------------------------------------------------------------
// External capability functions
// ---------------------------------------------------------------------------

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
    match crate::coerce::coerce_to_text(&source, &locale) {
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
        .and_then(|value| crate::coerce::coerce_to_text(value, &locale).ok())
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
