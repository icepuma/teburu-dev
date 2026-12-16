use super::{
    BTreeMap, BTreeSet, CallArg, Comparison, EvalError, ExcelError, Field, FunctionContext,
    FunctionError, FunctionResult, MAX_XML_ATTRS, MAX_XML_BYTES, MAX_XML_DEPTH, MAX_XML_NODES,
    MAX_XPATH_CHARS, Position, Predicate, Rc, StepName, Test, Value, XPathStep, XmlError, XmlNode,
    XmlParser, arg_text,
};

// XML 1.0 Char production, for both literal data and numeric references.
fn xml_char(c: char) -> bool {
    matches!(c,'\t'|'\n'|'\r'|' '..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..)
}

impl XmlParser {
    fn new(input: &str) -> Result<Self, XmlError> {
        if input.len() > MAX_XML_BYTES {
            return Err(XmlError::Limit("xml_size", MAX_XML_BYTES as u64));
        }
        if !input.chars().all(xml_char) {
            return Err(XmlError::Invalid);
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

    pub(super) fn starts_with(&self, pattern: &str) -> bool {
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
        let valid = |part: &str| {
            let mut chars = part.chars();
            chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && chars.all(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '_' | '-' | '.' | '\u{b7}' | '\u{300}'..='\u{36f}')
                })
        };
        if !valid(local_name(&name))
            || name
                .split_once(':')
                .is_some_and(|(prefix, _)| !valid(prefix))
        {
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
                    if !xml_char(ch) {
                        return Err(XmlError::Invalid);
                    }
                    output.push(ch);
                }
                _ if entity.starts_with('#') => {
                    let value = entity[1..].parse::<u32>().map_err(|_| XmlError::Invalid)?;
                    let ch = char::from_u32(value).ok_or(XmlError::Invalid)?;
                    if !xml_char(ch) {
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
            let before = self.pos;
            self.skip_ws();
            match self.peek() {
                Some('/' | '>') | None => break,
                _ if self.pos == before => return Err(XmlError::Invalid),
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
        let offset = self.pos;
        self.pos += 1;
        if self.peek() == Some('/') || self.peek() == Some('!') || self.peek() == Some('?') {
            return Err(XmlError::Invalid);
        }
        let name = self.read_name()?;
        self.node_count += 1;
        let id = self.node_count;
        if self.node_count > MAX_XML_NODES {
            return Err(XmlError::Limit("xml_nodes", MAX_XML_NODES as u64));
        }
        let attrs = self.parse_attrs()?;
        self.skip_ws();
        if self.starts_with("/>") {
            self.advance(2);
            return Ok(XmlNode {
                offset,
                parts: Vec::new(),
                id,
                last: id,
                namespace: None,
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
        let mut parts = Vec::new();
        let mut start = (self.pos, 0);

        loop {
            if self.pos >= self.chars.len() {
                return Err(XmlError::Invalid);
            }
            let boundary = self.peek() == Some('<') && !self.starts_with("<![CDATA[");
            if boundary && text.len() > start.1 {
                parts.push((start.0, start.1..text.len()));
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
                start = (self.pos, text.len());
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
                start = (self.pos, text.len());
                continue;
            }
            if self.peek() == Some('<') {
                if self.starts_with("<!") {
                    return Err(XmlError::Invalid);
                }
                let child = self.parse_element(depth + 1)?;
                text.push_str(&child.text);
                children.push(child);
                start = (self.pos, text.len());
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
            parts,
            offset,
            id,
            last: self.node_count,
            namespace: None,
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
        let mut root = self.parse_element(0)?;
        root.resolve_namespaces(&mut vec![("xml".into(), Rc::from(XML_NS))])?;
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

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

impl XmlNode {
    // Declarations apply to the entire start tag, even attributes before them.
    // Share URI storage across descendants and restore outer bindings on exit.
    fn resolve_namespaces(
        &mut self,
        bindings: &mut Vec<(String, Rc<str>)>,
    ) -> Result<(), XmlError> {
        let outer = bindings.len();
        for (name, uri) in &self.attrs {
            let prefix = if name == "xmlns" {
                ""
            } else if let Some(prefix) = name.strip_prefix("xmlns:") {
                prefix
            } else {
                continue;
            };
            if prefix == "xmlns"
                || (!prefix.is_empty() && uri.is_empty())
                || (prefix == "xml") != (uri == XML_NS)
                || uri == "http://www.w3.org/2000/xmlns/"
            {
                return Err(XmlError::Invalid);
            }
            bindings.push((prefix.into(), Rc::from(uri.as_str())));
        }
        self.attrs
            .retain(|(key, _)| key != "xmlns" && !key.starts_with("xmlns:"));
        let resolve = |prefix: &str| {
            bindings
                .iter()
                .rev()
                .find(|(key, _)| key == prefix)
                .map(|(_, uri)| uri)
        };
        self.namespace = if let Some((prefix, _)) = self.name.split_once(':') {
            Some(resolve(prefix).ok_or(XmlError::Invalid)?.clone())
        } else {
            resolve("").cloned()
        };
        let mut expanded = BTreeSet::new();
        for (key, _) in &self.attrs {
            if let Some((prefix, local)) = key.split_once(':')
                && !expanded.insert((resolve(prefix).ok_or(XmlError::Invalid)?, local))
            {
                return Err(XmlError::Invalid);
            }
        }
        for child in &mut self.children {
            child.resolve_namespaces(bindings)?;
        }
        bindings.truncate(outer);
        Ok(())
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn preorder<'a>(&'a self, out: &mut Vec<&'a Self>) {
        out.push(self);
        for child in &self.children {
            child.preorder(out);
        }
    }
}

impl Comparison {
    fn accepts(self, a: f64, b: f64) -> bool {
        match self {
            Self::Eq => a == b,
            Self::Ne => a != b,
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Gt => a > b,
            Self::Ge => a >= b,
        }
    }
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

fn quoted(raw: &str) -> Result<String, ExcelError> {
    let value = raw.trim();
    let quote = value
        .chars()
        .next()
        .filter(|q| matches!(q, '\'' | '"'))
        .ok_or(ExcelError::Value)?;
    value
        .strip_prefix(quote)
        .and_then(|v| v.strip_suffix(quote))
        .filter(|v| !v.contains(quote))
        .map(str::to_owned)
        .ok_or(ExcelError::Value)
}

fn predicate_field(text: &str) -> Result<Field, ExcelError> {
    let key = text.trim();
    match key {
        "." => return Ok(Field::Element),
        "text()" => return Ok(Field::Text),
        "name()" => return Ok(Field::Name),
        "local-name()" => return Ok(Field::LocalName),
        "namespace-uri()" => return Ok(Field::Namespace),
        "normalize-space()" | "normalize-space(.)" => return Ok(Field::Normalized),
        _ => {}
    }
    let name = key.strip_prefix('@').unwrap_or(key);
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.'))
    {
        return Err(ExcelError::Value);
    }
    Ok(if key.starts_with('@') {
        Field::Attribute(name.into())
    } else {
        Field::Child(name.into())
    })
}

fn position_arg(raw: &str) -> Result<Position, ExcelError> {
    if let Some(tail) = raw.strip_prefix("last()") {
        let tail = tail.trim();
        if tail.is_empty() {
            return Ok(Position::FromLast(0));
        }
        let n = tail
            .strip_prefix('-')
            .ok_or(ExcelError::Value)?
            .trim()
            .parse()
            .map_err(|_| ExcelError::Value)?;
        return Ok(Position::FromLast(n));
    }
    raw.parse()
        .map(Position::Index)
        .map_err(|_| ExcelError::Value)
}

// Split only at the outer level. Operators inside strings and function calls
// belong to the operand, including quoted attribute values containing " or ".
fn split_boolean<'a>(text: &'a str, operator: &str) -> Option<(&'a str, &'a str)> {
    let mut quote = None;
    let mut level = 0usize;
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '\'' | '"') => quote = Some(c),
            None if c == '(' => level += 1,
            None if c == ')' => level = level.saturating_sub(1),
            None if level == 0 && text[i..].starts_with(operator) => {
                return Some((&text[..i], &text[i + operator.len()..]));
            }
            _ => {}
        }
    }
    None
}

fn parse_predicate(raw: &str, depth: u8) -> Result<Predicate, ExcelError> {
    if depth > 16 {
        return Err(ExcelError::Value);
    }
    let text = raw.trim();
    let nested = |part: &str| parse_predicate(part, depth + 1).map(Box::new);
    if let Some((a, b)) = split_boolean(text, " or ") {
        return Ok(Predicate::Or(nested(a)?, nested(b)?));
    }
    if let Some((a, b)) = split_boolean(text, " and ") {
        return Ok(Predicate::And(nested(a)?, nested(b)?));
    }
    if let Some(inner) = text.strip_suffix(')') {
        if let Some(test) = inner.strip_prefix("not(") {
            return Ok(Predicate::Not(nested(test)?));
        }
        if let Some(test) = inner.strip_prefix('(') {
            return parse_predicate(test, depth + 1);
        }
        for (prefix, constructor) in [
            ("contains(", Test::Contains as fn(String) -> Test),
            ("starts-with(", Test::StartsWith),
        ] {
            if let Some(call) = inner.strip_prefix(prefix) {
                let (field, value) = call.split_once(',').ok_or(ExcelError::Value)?;
                return Ok(Predicate::Test(
                    predicate_field(field)?,
                    constructor(quoted(value)?),
                ));
            }
        }
    }
    if depth == 0 && (text.starts_with("last()") || text.starts_with(|c: char| c.is_ascii_digit()))
    {
        return Ok(Predicate::Position(Comparison::Eq, position_arg(text)?));
    }
    let Some(offset) = text.find(['=', '!', '<', '>']) else {
        return Ok(Predicate::Test(predicate_field(text)?, Test::Exists));
    };
    let key = text[..offset].trim();
    let (op, raw) = [
        ("!=", Comparison::Ne),
        ("<=", Comparison::Le),
        (">=", Comparison::Ge),
        ("=", Comparison::Eq),
        ("<", Comparison::Lt),
        (">", Comparison::Gt),
    ]
    .into_iter()
    .find_map(|(symbol, op)| text[offset..].strip_prefix(symbol).map(|v| (op, v.trim())))
    .ok_or(ExcelError::Value)?;
    if key == "position()" {
        return Ok(Predicate::Position(op, position_arg(raw)?));
    }
    let test = if raw.starts_with(['\'', '"']) && matches!(op, Comparison::Eq | Comparison::Ne) {
        Test::Equal(quoted(raw)?, matches!(op, Comparison::Eq))
    } else {
        let number = raw
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or(ExcelError::Value)?;
        Test::Numeric(op, number)
    };
    Ok(Predicate::Test(predicate_field(key)?, test))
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
        } else if raw_name == "text()" {
            (StepName::Text, raw_name)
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
            predicates.push(parse_predicate(&raw_pred, 0)?);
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

fn name_matches(query: &str, name: &str) -> bool {
    query == "*"
        || query == name
        || query
            .strip_suffix(":*")
            .is_some_and(|prefix| name.split_once(':').is_some_and(|(p, _)| p == prefix))
}

fn local_name(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

impl Predicate {
    pub(super) fn matches(&self, node: &XmlNode, position: usize, last: usize) -> bool {
        match self {
            Self::And(a, b) => a.matches(node, position, last) && b.matches(node, position, last),
            Self::Or(a, b) => a.matches(node, position, last) || b.matches(node, position, last),
            Self::Not(test) => !test.matches(node, position, last),
            Self::Position(op, arg) => {
                let rhs = match arg {
                    Position::Index(n) => *n as f64,
                    Position::FromLast(n) => last as f64 - *n as f64,
                };
                op.accepts(position as f64, rhs)
            }
            Self::Test(field, test) => {
                let matches = |s: &str| match test {
                    Test::Exists => true,
                    Test::Equal(value, equal) => (s == value) == *equal,
                    Test::Numeric(op, n) => op.accepts(s.trim().parse().unwrap_or(f64::NAN), *n),
                    Test::Contains(value) => s.contains(value),
                    Test::StartsWith(value) => s.starts_with(value),
                };
                // XPath string functions use the first matching node. Comparisons
                // succeed if any matching node satisfies the comparison.
                let string_fn = matches!(test, Test::Contains(_) | Test::StartsWith(_));
                match field {
                    Field::Element => matches(&node.text),
                    Field::Normalized => {
                        let mut words = node.text.split_ascii_whitespace();
                        let mut normalized = words.next().unwrap_or("").to_owned();
                        for word in words {
                            normalized.push(' ');
                            normalized.push_str(word);
                        }
                        if matches!(test, Test::Exists) {
                            !normalized.is_empty()
                        } else {
                            matches(&normalized)
                        }
                    }
                    Field::Name => matches(&node.name),
                    Field::LocalName => matches(local_name(&node.name)),
                    Field::Namespace => {
                        let uri = node.namespace.as_deref().unwrap_or("");
                        if matches!(test, Test::Exists) {
                            !uri.is_empty()
                        } else {
                            matches(uri)
                        }
                    }
                    Field::Attribute(name) => match node.attr(name) {
                        Some(s) => matches(s),
                        None => string_fn && matches(""),
                    },
                    Field::Text => {
                        let mut parts = node.parts.iter().map(|(_, span)| &node.text[span.clone()]);
                        if string_fn {
                            matches(parts.next().unwrap_or(""))
                        } else {
                            parts.any(matches)
                        }
                    }
                    Field::Child(name) => {
                        let mut children = node
                            .children
                            .iter()
                            .filter(|c| c.name == *name)
                            .map(|c| c.text.as_str());
                        if string_fn {
                            matches(children.next().unwrap_or(""))
                        } else {
                            children.any(matches)
                        }
                    }
                }
            }
        }
    }
}

// Node ids are preorder indices. A subtree occupies one inclusive interval.
// Skip overlapping intervals so repeated // steps cannot multiply the work.
fn evaluate_xpath<'a>(
    tree: &[&'a XmlNode],
    steps: &[XPathStep],
    result: &mut BTreeMap<(usize, usize), &'a str>,
) -> Result<(), ExcelError> {
    let mut nodes = vec![tree[0]];
    let mut siblings = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let attribute = step.kind == StepName::Attribute;
        if (attribute || step.kind == StepName::Text)
            && (i + 1 != steps.len() || !step.predicates.is_empty())
        {
            return Err(ExcelError::Value);
        }
        let mut next = Vec::new();
        let mut visited = 0;
        for node in nodes {
            let end = if step.descendant { node.last } else { node.id };
            if end < visited {
                continue;
            }
            for parent in &tree[node.id.max(visited)..=end] {
                if step.kind == StepName::Text {
                    for (offset, span) in &parent.parts {
                        result.insert((*offset, 0), &parent.text[span.clone()]);
                    }
                    continue;
                }
                if attribute {
                    for (j, (key, value)) in parent.attrs.iter().enumerate() {
                        if name_matches(&step.name, key) {
                            result.insert((parent.offset, j + 1), value);
                        }
                    }
                    continue;
                }
                siblings.clear();
                siblings.extend(parent.children.iter().filter(|c| {
                    name_matches(&step.name, &c.name) || local_name(&c.name) == step.name
                }));
                for predicate in &step.predicates {
                    let last = siblings.len();
                    let mut position = 0;
                    siblings.retain(|node| {
                        position += 1;
                        predicate.matches(node, position, last)
                    });
                }
                next.extend_from_slice(&siblings);
            }
            visited = end + 1;
        }
        next.sort_unstable_by_key(|n| n.id);
        nodes = next;
    }
    for node in nodes {
        result.insert((node.offset, 0), &node.text);
    }
    Ok(())
}

pub(super) fn fn_filterxml(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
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
    let root = match XmlParser::new(&xml).and_then(XmlParser::parse_document) {
        Ok(root) => root,
        Err(XmlError::Invalid) => return Err(ExcelError::Value.into()),
        Err(XmlError::Limit(resource, limit)) => {
            return Err(EvalError::ResourceLimitExceeded { resource, limit }.into());
        }
    };
    let document = XmlNode {
        last: root.last,
        children: vec![root],
        ..XmlNode::default()
    };
    let mut tree = Vec::with_capacity(document.last + 1);
    document.preorder(&mut tree);
    let mut result = BTreeMap::new();
    for union in split_union(&xpath) {
        let steps = parse_xpath(&union)?;
        let work: usize = steps.iter().map(|step| 1 + step.predicates.len()).sum();
        ctx.consume_fuel((tree.len() * work) as u64)?;
        evaluate_xpath(&tree, &steps, &mut result)?;
    }
    let values: Vec<_> = result
        .into_values()
        .map(|text| Value::Text(text.to_owned()))
        .collect();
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
