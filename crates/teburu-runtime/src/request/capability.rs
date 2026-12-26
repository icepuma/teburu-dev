use super::{BTreeMap, InputValue, Limits, RequestId, fmt, input_value_size_bytes};

/// HTTP method for a network capability request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum HttpMethod {
    /// `GET`
    #[default]
    Get,
    /// `POST`
    Post,
    /// `PUT`
    Put,
    /// `DELETE`
    Delete,
    /// `PATCH`
    Patch,
    /// `HEAD`
    Head,
}

impl HttpMethod {
    /// Returns the uppercase HTTP verb.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Patch => "PATCH",
            Self::Head => "HEAD",
        }
    }
}

impl fmt::Display for HttpMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Host-mediated HTTP(S) request specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequestSpec {
    /// HTTP method.
    pub method: HttpMethod,
    /// Absolute `http://` or `https://` URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Optional request body bytes.
    pub body: Option<Vec<u8>>,
    /// Caller-declared deterministic timeout bound in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether redirects may be followed by the host transport.
    pub follow_redirects: bool,
}

/// Virtual filesystem operation requested through the capability protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsOperation {
    /// Read file bytes.
    Read {
        /// Normalized sandbox path.
        path: String,
    },
    /// Write/create file bytes.
    Write {
        /// Normalized sandbox path.
        path: String,
        /// Bytes to write.
        data: Vec<u8>,
    },
    /// Check whether a file exists.
    Exists {
        /// Normalized sandbox path.
        path: String,
    },
    /// List directory entries.
    List {
        /// Normalized sandbox path.
        path: String,
    },
    /// Create a directory.
    CreateDir {
        /// Normalized sandbox path.
        path: String,
    },
    /// Remove a file.
    Remove {
        /// Normalized sandbox path.
        path: String,
    },
}

/// Clipboard capability operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardOperation {
    /// Read clipboard text.
    ReadText,
    /// Write clipboard text.
    WriteText {
        /// Text to write.
        text: String,
    },
    /// Read clipboard bytes.
    ReadBytes,
    /// Write clipboard bytes.
    WriteBytes {
        /// Bytes to write.
        data: Vec<u8>,
    },
}

/// Capability requested from the host through the suspend/resume protocol.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityKind {
    /// Virtual filesystem operation.
    Vfs(VfsOperation),
    /// Host-mediated HTTP(S) request.
    Http(HttpRequestSpec),
    /// Environment variable lookup.
    EnvironmentLookup {
        /// Variable name.
        name: String,
    },
    /// Clipboard access.
    Clipboard(ClipboardOperation),
    /// Host-object factory resolution (allowlisted, sandbox-safe).
    HostObject {
        /// Registered factory class/prog-id.
        class: String,
        /// Arguments passed to the factory.
        arguments: Vec<InputValue>,
    },
    /// External-data/linked-data request.
    ExternalData {
        /// Source identifier.
        source: String,
        /// Optional query expression.
        query: Option<String>,
    },
    /// Custom host capability identified by `name`.
    Custom {
        /// Capability name.
        name: String,
        /// String parameters.
        parameters: BTreeMap<String, String>,
    },
}

/// Allowlist and consent metadata attached to a capability request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityPolicy {
    /// Allowed targets (HTTP hosts, VFS mount roots, environment names,
    /// host-object classes, etc.). Empty means deny by default.
    pub allowlist: Vec<String>,
    /// Whether the host must obtain user/app consent before resolving.
    pub require_consent: bool,
    /// Optional maximum response payload size requested by the engine.
    pub max_bytes: Option<u64>,
    /// Optional deterministic timeout bound in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether HTTP redirects may be followed.
    pub allow_redirects: bool,
}

impl Default for CapabilityPolicy {
    fn default() -> Self {
        Self {
            allowlist: Vec::new(),
            require_consent: true,
            max_bytes: None,
            timeout_ms: None,
            allow_redirects: false,
        }
    }
}

/// A concrete capability request sent to the host while execution is suspended.
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityRequest {
    /// Unique request id within the active run.
    pub id: RequestId,
    /// Capability operation/request payload.
    pub kind: CapabilityKind,
    /// Allowlist/consent/limit metadata.
    pub policy: CapabilityPolicy,
    /// Human-readable description.
    pub description: String,
    /// Optional origin label.
    pub origin: Option<String>,
}

/// Successful VFS operation result variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsResult {
    /// File contents read.
    Data(Vec<u8>),
    /// Existence check result.
    Exists(bool),
    /// Directory listing entries.
    Listing(Vec<String>),
    /// Bytes written.
    Written {
        /// Number of bytes written.
        bytes: u64,
    },
    /// Directory created.
    Created,
    /// File removed.
    Removed,
    /// Operation acknowledged without extra data.
    Ok,
}

/// Host HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// Final URL after redirects, if any.
    pub final_url: Option<String>,
}

/// Host capability response payload.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityResult {
    /// VFS operation result.
    Vfs(VfsResult),
    /// HTTP response.
    Http(HttpResponse),
    /// Environment variable lookup result.
    EnvironmentLookup {
        /// Variable value, if present.
        value: Option<String>,
    },
    /// Clipboard read/write result.
    Clipboard {
        /// Clipboard text payload, if any.
        text: Option<String>,
        /// Clipboard binary payload, if any.
        bytes: Option<Vec<u8>>,
    },
    /// Host-object resolution result.
    HostObject {
        /// Opaque sandbox-safe handle id.
        handle: String,
        /// Optional string properties/facade descriptors.
        properties: BTreeMap<String, String>,
    },
    /// External data payload.
    ExternalData {
        /// Raw external data payload.
        payload: Vec<u8>,
    },
    /// Custom capability result.
    Custom {
        /// Typed result value.
        value: InputValue,
    },
    /// Host denied the capability (policy/consent/allowlist).
    Denied {
        /// Denial reason.
        reason: String,
    },
    /// Host capability failed.
    Failed {
        /// Failure message.
        message: String,
    },
    /// Host capability timed out deterministically.
    Timeout {
        /// Timeout message.
        message: String,
    },
}

impl HttpRequestSpec {
    /// Creates a GET request for `url`.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }
    }

    /// Creates a request with the given method and URL.
    #[must_use]
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }
    }

    /// Sets a header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the body.
    #[must_use]
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Sets the timeout bound.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Sets whether redirects are allowed.
    #[must_use]
    pub const fn with_follow_redirects(mut self, follow: bool) -> Self {
        self.follow_redirects = follow;
        self
    }

    /// Returns the host/domain portion of the URL (authority without userinfo,
    /// port, or path/query/fragment) for allowlist matching.
    #[must_use]
    pub fn host(&self) -> &str {
        extract_http_host(&self.url)
    }
}

pub(crate) fn extract_http_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    // Split on WHATWG authority delimiters including `\` so `evil.com\.example.com`
    // cannot spoof an allowlisted suffix.
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or(rest);
    // RFC 3986 / WHATWG: everything before the last `@` in authority is userinfo.
    let hostport = authority
        .rsplit_once('@')
        .map_or(authority, |(_, right)| right);
    if hostport.starts_with('[') {
        match hostport.find(']') {
            Some(end) => &hostport[..=end],
            None => hostport,
        }
    } else {
        hostport.split_once(':').map_or(hostport, |(host, _)| host)
    }
}

pub(crate) fn validate_http_url(url: &str) -> Result<&str, String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .ok_or_else(|| "HTTP capability URL must use http:// or https://".to_owned())?;
    if url
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return Err(
            "HTTP capability URL cannot contain control, whitespace, or '\\' characters".to_owned(),
        );
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let hostport = authority
        .rsplit_once('@')
        .map_or(authority, |(_, right)| right);
    if hostport.is_empty() {
        return Err("HTTP capability URL must contain a non-empty host".to_owned());
    }
    let (host, port_part) = if hostport.starts_with('[') {
        let Some(end) = hostport.find(']') else {
            return Err("HTTP capability URL contains an unterminated IPv6 host".to_owned());
        };
        let ipv6_literal = &hostport[1..end];
        if ipv6_literal.parse::<core::net::Ipv6Addr>().is_err() {
            return Err("HTTP capability URL contains an invalid IPv6 host".to_owned());
        }
        let host = &hostport[..=end];
        let after = &hostport[end + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(port) = after.strip_prefix(':') {
            Some(port)
        } else {
            return Err("HTTP capability URL has malformed characters after IPv6 host".to_owned());
        };
        (host, port)
    } else {
        let (host, port) = match hostport.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (hostport, None),
        };
        if host.contains(['[', ']']) {
            return Err("HTTP capability URL contains stray brackets in host".to_owned());
        }
        (host, port)
    };
    if host.is_empty() {
        return Err("HTTP capability URL must contain a non-empty host".to_owned());
    }
    if let Some(port) = port_part {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("HTTP capability URL contains an invalid port".to_owned());
        }
        let parsed = port
            .parse::<u16>()
            .map_err(|_| "HTTP capability URL port is out of range".to_owned())?;
        if parsed == 0 {
            return Err("HTTP capability URL port must be greater than zero".to_owned());
        }
    }
    Ok(host)
}

impl VfsOperation {
    /// Returns the path being operated on.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Read { path }
            | Self::Write { path, .. }
            | Self::Exists { path }
            | Self::List { path }
            | Self::CreateDir { path }
            | Self::Remove { path } => path,
        }
    }
}

impl CapabilityKind {
    /// Returns the stable capability name (`vfs`, `http`, `environment`,
    /// `clipboard`, `host_object`, `external_data`, or `custom:<name>`).
    #[must_use]
    pub fn capability_name(&self) -> String {
        match self {
            Self::Vfs(_) => "vfs".to_owned(),
            Self::Http(_) => "http".to_owned(),
            Self::EnvironmentLookup { .. } => "environment".to_owned(),
            Self::Clipboard(_) => "clipboard".to_owned(),
            Self::HostObject { .. } => "host_object".to_owned(),
            Self::ExternalData { .. } => "external_data".to_owned(),
            Self::Custom { name, .. } => format!("custom:{name}"),
        }
    }

    /// Returns the request payload size in bytes for limit enforcement.
    #[must_use]
    pub fn request_size_bytes(&self) -> u64 {
        let len_u64 = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
        let base: u64 = 8;
        let extra = match self {
            Self::Vfs(operation) => match operation {
                VfsOperation::Read { path }
                | VfsOperation::Exists { path }
                | VfsOperation::List { path }
                | VfsOperation::CreateDir { path }
                | VfsOperation::Remove { path } => len_u64(path.len()),
                VfsOperation::Write { path, data } => {
                    len_u64(path.len()).saturating_add(len_u64(data.len()))
                }
            },
            Self::Http(request) => {
                let headers: u64 = request.headers.iter().fold(0u64, |total, (name, value)| {
                    total
                        .saturating_add(len_u64(name.len()))
                        .saturating_add(len_u64(value.len()))
                });
                len_u64(request.url.len())
                    .saturating_add(headers)
                    .saturating_add(request.body.as_ref().map_or(0, |body| len_u64(body.len())))
            }
            Self::EnvironmentLookup { name } => len_u64(name.len()),
            Self::Clipboard(operation) => match operation {
                ClipboardOperation::ReadText | ClipboardOperation::ReadBytes => 0,
                ClipboardOperation::WriteText { text } => len_u64(text.len()),
                ClipboardOperation::WriteBytes { data } => len_u64(data.len()),
            },
            Self::HostObject { class, arguments } => arguments
                .iter()
                .fold(len_u64(class.len()), |total, argument| {
                    total.saturating_add(input_value_size_bytes(argument))
                }),
            Self::ExternalData { source, query } => len_u64(source.len())
                .saturating_add(query.as_ref().map_or(0, |query| len_u64(query.len()))),
            Self::Custom { name, parameters } => {
                parameters
                    .iter()
                    .fold(len_u64(name.len()), |total, (key, value)| {
                        total
                            .saturating_add(len_u64(key.len()))
                            .saturating_add(len_u64(value.len()))
                    })
            }
        };
        base.saturating_add(extra)
    }
}

impl CapabilityPolicy {
    /// Creates a deny-by-default policy.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the allowlist entries.
    #[must_use]
    pub fn with_allowlist<I, S>(mut self, entries: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowlist = entries.into_iter().map(Into::into).collect();
        self
    }

    /// Sets consent requirement metadata.
    #[must_use]
    pub const fn with_require_consent(mut self, require_consent: bool) -> Self {
        self.require_consent = require_consent;
        self
    }

    /// Sets the response byte bound request.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }

    /// Sets the timeout bound metadata.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Sets whether redirects are allowed.
    #[must_use]
    pub const fn with_allow_redirects(mut self, allow: bool) -> Self {
        self.allow_redirects = allow;
        self
    }

    /// Returns whether `subject` matches the allowlist (case-insensitive exact
    /// match, or a host suffix match for `*.example.com` style entries). An
    /// empty allowlist denies everything.
    #[must_use]
    pub fn permits(&self, subject: &str) -> bool {
        let subject_folded = subject.to_lowercase();
        self.allowlist.iter().any(|entry| {
            let entry_folded = entry.to_lowercase();
            if let Some(suffix) = entry_folded.strip_prefix("*.") {
                subject_folded == suffix || subject_folded.ends_with(&format!(".{suffix}"))
            } else {
                entry_folded == subject_folded
            }
        })
    }

    /// Validates policy metadata.
    ///
    /// # Errors
    ///
    /// Returns a reason string for zero bounds or empty allowlist entries.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_bytes == Some(0) {
            return Err("capability max_bytes must be greater than zero".to_owned());
        }
        if self.timeout_ms == Some(0) {
            return Err("capability timeout_ms must be greater than zero".to_owned());
        }
        if self.allowlist.iter().any(|entry| entry.trim().is_empty()) {
            return Err("capability allowlist entries cannot be empty".to_owned());
        }
        Ok(())
    }
}

impl CapabilityRequest {
    /// Creates a capability request with deny-by-default policy metadata.
    #[must_use]
    pub fn new(id: impl Into<RequestId>, kind: CapabilityKind) -> Self {
        Self {
            id: id.into(),
            kind,
            policy: CapabilityPolicy::default(),
            description: String::new(),
            origin: None,
        }
    }

    /// Sets the policy metadata.
    #[must_use]
    pub fn with_policy(mut self, policy: CapabilityPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Sets the description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the origin label.
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }

    /// Returns the stable capability name.
    #[must_use]
    pub fn capability_name(&self) -> String {
        self.kind.capability_name()
    }

    /// Validates request definition and limits.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason string when invalid.
    pub fn validate_definition(&self, limits: &Limits) -> Result<(), String> {
        if self.id.as_str().is_empty() {
            return Err("capability request id cannot be empty".to_owned());
        }
        self.policy.validate()?;
        if let CapabilityKind::Http(request) = &self.kind {
            let _ = validate_http_url(&request.url)?;
            for (name, value) in &request.headers {
                if name.is_empty()
                    || name
                        .chars()
                        .any(|ch| ch == ':' || ch.is_control() || ch.is_whitespace())
                {
                    return Err(format!("HTTP header name {name:?} is invalid"));
                }
                if value.chars().any(|ch| matches!(ch, '\r' | '\n' | '\0')) {
                    return Err(format!(
                        "HTTP header {name:?} value cannot contain CR, LF, or NUL"
                    ));
                }
            }
            if request.url.len() as u64 > limits.max_network_request_bytes {
                return Err(format!(
                    "HTTP request URL exceeds max_network_request_bytes ({})",
                    limits.max_network_request_bytes
                ));
            }
            if let Some(timeout) = request.timeout_ms
                && timeout == 0
            {
                return Err("HTTP timeout_ms must be greater than zero".to_owned());
            }
        }
        if let CapabilityKind::Vfs(operation) = &self.kind {
            let path = operation.path();
            if path.trim().is_empty()
                || path.chars().any(char::is_control)
                || path.split(['/', '\\']).any(|segment| segment == "..")
            {
                return Err(
                    "VFS path must be non-empty, control-free, and free of '..' traversal"
                        .to_owned(),
                );
            }
            if path.len() as u64 > limits.max_input_bytes {
                return Err(format!(
                    "VFS operation path exceeds max_input_bytes ({})",
                    limits.max_input_bytes
                ));
            }
            if let VfsOperation::Write { data, .. } = operation
                && data.len() as u64 > limits.max_file_bytes
            {
                return Err(format!(
                    "VFS write payload {} bytes exceeds max_file_bytes ({})",
                    data.len(),
                    limits.max_file_bytes
                ));
            }
            return Ok(());
        }
        if self.kind.request_size_bytes() > limits.max_network_request_bytes {
            return Err(format!(
                "capability request payload exceeds max_network_request_bytes ({})",
                limits.max_network_request_bytes
            ));
        }
        Ok(())
    }
}

impl HttpResponse {
    /// Creates a response with `status` and `body`.
    #[must_use]
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: BTreeMap::new(),
            body: body.into(),
            final_url: None,
        }
    }

    /// Sets a response header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the final URL after redirects.
    #[must_use]
    pub fn with_final_url(mut self, final_url: impl Into<String>) -> Self {
        self.final_url = Some(final_url.into());
        self
    }
}

impl CapabilityResult {
    /// Returns whether this is a valid response payload for `kind` and within
    /// configured limits.
    ///
    /// # Errors
    ///
    /// Returns a reason string when the result kind mismatches the request or
    /// exceeds a limit.
    pub fn validate_for(&self, request: &CapabilityRequest, limits: &Limits) -> Result<(), String> {
        match self {
            Self::Denied { .. } | Self::Failed { .. } | Self::Timeout { .. } => return Ok(()),
            _ => {}
        }
        match (&request.kind, self) {
            (CapabilityKind::Vfs(operation), Self::Vfs(result)) => {
                let matches = matches!(
                    (operation, result),
                    (VfsOperation::Read { .. }, VfsResult::Data(_))
                        | (
                            VfsOperation::Write { .. },
                            VfsResult::Written { .. } | VfsResult::Ok
                        )
                        | (VfsOperation::Exists { .. }, VfsResult::Exists(_))
                        | (VfsOperation::List { .. }, VfsResult::Listing(_))
                        | (
                            VfsOperation::CreateDir { .. },
                            VfsResult::Created | VfsResult::Ok
                        )
                        | (
                            VfsOperation::Remove { .. },
                            VfsResult::Removed | VfsResult::Ok
                        )
                );
                if !matches {
                    return Err(format!(
                        "VFS result does not match requested operation {}",
                        operation.path()
                    ));
                }
                match result {
                    VfsResult::Data(data) => {
                        let size = data.len() as u64;
                        if size > limits.max_file_bytes {
                            return Err(format!(
                                "VFS read payload {size} bytes exceeds max_file_bytes ({})",
                                limits.max_file_bytes
                            ));
                        }
                        if let Some(max_bytes) = request.policy.max_bytes
                            && size > max_bytes
                        {
                            return Err(format!(
                                "VFS read payload {size} bytes exceeds request max_bytes ({max_bytes})"
                            ));
                        }
                    }
                    VfsResult::Written { bytes } => {
                        if *bytes > limits.max_file_bytes {
                            return Err(format!(
                                "VFS written bytes {bytes} exceeds max_file_bytes ({})",
                                limits.max_file_bytes
                            ));
                        }
                    }
                    VfsResult::Listing(entries) => {
                        let total: u64 = entries.iter().fold(0u64, |total, entry| {
                            total.saturating_add(entry.len() as u64)
                        });
                        if total > limits.max_file_bytes {
                            return Err(format!(
                                "VFS listing exceeds max_file_bytes ({})",
                                limits.max_file_bytes
                            ));
                        }
                    }
                    VfsResult::Exists(_)
                    | VfsResult::Created
                    | VfsResult::Removed
                    | VfsResult::Ok => {}
                }
                Ok(())
            }
            (CapabilityKind::Http(request_spec), Self::Http(response)) => {
                if !(100..=599).contains(&response.status) {
                    return Err(format!(
                        "HTTP status {} is outside 100..=599",
                        response.status
                    ));
                }
                let size = response.body.len() as u64;
                if size > limits.max_network_response_bytes {
                    return Err(format!(
                        "HTTP response body {size} bytes exceeds max_network_response_bytes ({})",
                        limits.max_network_response_bytes
                    ));
                }
                if let Some(max_bytes) = request_spec_response_limit(request_spec, &request.policy)
                    && size > max_bytes
                {
                    return Err(format!(
                        "HTTP response body {size} bytes exceeds request max_bytes ({max_bytes})"
                    ));
                }
                if let Some(final_url) = &response.final_url {
                    let final_host = validate_http_url(final_url)
                        .map_err(|reason| format!("invalid HTTP redirect final_url: {reason}"))?;
                    if final_url != &request_spec.url {
                        if !request.policy.allow_redirects {
                            return Err(
                                "HTTP redirect response received but redirects are not allowed by policy"
                                    .to_owned(),
                            );
                        }
                        if !request.policy.permits(final_host) {
                            return Err(format!(
                                "HTTP redirect target host {final_host:?} is not permitted by policy allowlist"
                            ));
                        }
                    }
                }
                Ok(())
            }
            (CapabilityKind::EnvironmentLookup { .. }, Self::EnvironmentLookup { .. }) => {
                if let Self::EnvironmentLookup { value: Some(value) } = self
                    && value.len() as u64 > limits.max_input_bytes
                {
                    return Err("environment value exceeds max_input_bytes".to_owned());
                }
                Ok(())
            }
            (CapabilityKind::Clipboard(_), Self::Clipboard { text, bytes }) => {
                let size = text.as_ref().map_or(0u64, |text| text.len() as u64)
                    + bytes.as_ref().map_or(0u64, |bytes| bytes.len() as u64);
                if size > limits.max_input_bytes {
                    return Err(format!(
                        "clipboard payload {size} bytes exceeds max_input_bytes ({})",
                        limits.max_input_bytes
                    ));
                }
                Ok(())
            }
            (CapabilityKind::HostObject { .. }, Self::HostObject { .. }) => Ok(()),
            (CapabilityKind::ExternalData { .. }, Self::ExternalData { payload }) => {
                let size = payload.len() as u64;
                if size > limits.max_network_response_bytes {
                    return Err(format!(
                        "external data payload {size} bytes exceeds max_network_response_bytes ({})",
                        limits.max_network_response_bytes
                    ));
                }
                Ok(())
            }
            (CapabilityKind::Custom { .. }, Self::Custom { value }) => {
                let size = input_value_size_bytes(value);
                if size > limits.max_input_bytes {
                    return Err(format!(
                        "custom capability payload {size} bytes exceeds max_input_bytes ({})",
                        limits.max_input_bytes
                    ));
                }
                Ok(())
            }
            _ => Err(format!(
                "capability result kind does not match requested capability {}",
                request.capability_name()
            )),
        }
    }
}

fn request_spec_response_limit(spec: &HttpRequestSpec, policy: &CapabilityPolicy) -> Option<u64> {
    let _ = spec;
    policy.max_bytes
}
