//! Host-mediated HTTP(S) transport capability with deterministic mock
//! transport, domain allowlists, consent/SSRF policy, redirect and size limits.
//!
//! The engine performs no DNS resolution, socket I/O, or process spawning.
//! [`NetworkRuntime`] validates requests and resolves them through an injected
//! [`Transport`]. [`MockTransport`] is a deterministic transport for tests and
//! offline runs. Native/browser hosts provide their own `Transport` and remain
//! responsible for TLS, proxy policy, and enforcement of timeouts.

use std::collections::BTreeMap;

use crate::capability::{
    CapabilityPolicy, ExecutionEvent, HttpRequest, HttpResponse, MAX_HTTP_HEADER_BYTES,
    MAX_HTTP_HEADERS, MAX_HTTP_URL_BYTES, NetworkEffect,
};

/// Maximum request body default (1 MiB).
pub const DEFAULT_MAX_REQUEST_BYTES: u64 = 1024 * 1024;
/// Maximum response body default (4 MiB).
pub const DEFAULT_MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum redirects default.
pub const DEFAULT_MAX_REDIRECTS: u32 = 5;
/// Default deterministic timeout in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// Default per-session request budget.
pub const DEFAULT_MAX_REQUESTS: usize = 100;

/// Network policy enforced before and after transport execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkPolicy {
    /// Allowed host patterns: exact `example.com` or wildcard `*.example.com`.
    pub allowed_domains: Vec<String>,
    /// Whether the host must obtain explicit consent before sending.
    pub require_consent: bool,
    /// Maximum request body bytes.
    pub max_request_bytes: u64,
    /// Maximum response body bytes.
    pub max_response_bytes: u64,
    /// Default timeout in milliseconds.
    pub timeout_ms: u64,
    /// Maximum redirect hops followed.
    pub max_redirects: u32,
    /// Whether redirects may be followed at all.
    pub follow_redirects: bool,
    /// Per-runtime request budget (deterministic rate limit).
    pub max_requests: usize,
    /// Whether loopback/private/link-local targets are permitted. Defaults to
    /// `false` (SSRF protection) even when the host matches the allowlist.
    pub allow_private_network: bool,
    /// Allowed HTTP methods (uppercase). Empty means the built-in safe set.
    pub allowed_methods: Vec<String>,
    /// Allowed destination ports. Empty means 80/443 only.
    pub allowed_ports: Vec<u16>,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self {
            allowed_domains: Vec::new(),
            require_consent: false,
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            follow_redirects: true,
            max_requests: DEFAULT_MAX_REQUESTS,
            allow_private_network: false,
            allowed_methods: Vec::new(),
            allowed_ports: Vec::new(),
        }
    }
}

impl NetworkPolicy {
    /// Creates a deny-by-default policy with an allowlist of host patterns.
    #[must_use]
    pub fn allow(domains: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            allowed_domains: domains.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    /// Sets the per-request and response limits.
    #[must_use]
    pub const fn with_limits(mut self, request: u64, response: u64) -> Self {
        self.max_request_bytes = request;
        self.max_response_bytes = response;
        self
    }

    /// Sets the timeout in milliseconds.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    /// Sets redirect behavior.
    #[must_use]
    pub const fn with_redirects(mut self, follow: bool, max_redirects: u32) -> Self {
        self.follow_redirects = follow;
        self.max_redirects = max_redirects;
        self
    }

    /// Allows private/loopback destinations (explicit opt-in).
    #[must_use]
    pub const fn allowing_private_network(mut self) -> Self {
        self.allow_private_network = true;
        self
    }

    /// Sets the request budget.
    #[must_use]
    pub const fn with_max_requests(mut self, max_requests: usize) -> Self {
        self.max_requests = max_requests;
        self
    }

    /// Requires explicit host consent metadata on requests.
    #[must_use]
    pub const fn requiring_consent(mut self) -> Self {
        self.require_consent = true;
        self
    }

    /// Converts to capability policy metadata for request envelopes.
    #[must_use]
    pub fn capability_policy(&self) -> CapabilityPolicy {
        CapabilityPolicy {
            allowlist: self.allowed_domains.clone(),
            require_consent: self.require_consent,
            max_bytes: Some(self.max_response_bytes),
            timeout_ms: Some(self.timeout_ms),
            allow_redirects: self.follow_redirects,
            max_redirects: self.max_redirects,
        }
    }
}

/// Typed network policy/transport error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkError {
    /// URL syntax is invalid.
    InvalidUrl(String),
    /// URL scheme is not http/https.
    UnsupportedScheme(String),
    /// URL exceeds the maximum length.
    UrlTooLong(usize),
    /// Destination host is not in the allowlist.
    HostNotAllowed(String),
    /// Destination is a loopback/private/link-local/metadata target blocked by
    /// SSRF policy.
    PrivateAddressBlocked(String),
    /// HTTP method is not allowed.
    MethodNotAllowed(String),
    /// Request header is invalid or restricted.
    InvalidHeader(String),
    /// Too many headers.
    TooManyHeaders(usize),
    /// Request body exceeds the limit.
    RequestTooLarge {
        /// Attempted request body bytes.
        bytes: u64,
        /// Configured limit.
        limit: u64,
    },
    /// Response body exceeds the limit.
    ResponseTooLarge {
        /// Observed response body bytes.
        bytes: u64,
        /// Configured limit.
        limit: u64,
    },
    /// Redirect limit exceeded.
    TooManyRedirects {
        /// Configured redirect limit.
        limit: u32,
    },
    /// Request timed out.
    Timeout(String),
    /// Request budget/rate limit exhausted.
    RateLimited {
        /// Configured request budget.
        limit: usize,
    },
    /// Consent is required but was not granted by the host.
    ConsentRequired,
    /// Transport failure.
    Transport(String),
    /// Destination port is not allowed.
    PortNotAllowed(u16),
}

impl NetworkError {
    /// Returns the stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidUrl(_) => "vba.network.invalid_url",
            Self::UnsupportedScheme(_) => "vba.network.scheme_not_allowed",
            Self::UrlTooLong(_) => "vba.network.url_too_long",
            Self::HostNotAllowed(_) => "vba.network.host_not_allowed",
            Self::PrivateAddressBlocked(_) => "vba.network.private_address_blocked",
            Self::MethodNotAllowed(_) => "vba.network.method_not_allowed",
            Self::InvalidHeader(_) => "vba.network.invalid_header",
            Self::TooManyHeaders(_) => "vba.network.too_many_headers",
            Self::RequestTooLarge { .. } => "vba.network.request_too_large",
            Self::ResponseTooLarge { .. } => "vba.network.response_too_large",
            Self::TooManyRedirects { .. } => "vba.network.too_many_redirects",
            Self::Timeout(_) => "vba.network.timeout",
            Self::RateLimited { .. } => "vba.network.rate_limited",
            Self::ConsentRequired => "vba.network.consent_required",
            Self::Transport(_) => "vba.network.transport_failed",
            Self::PortNotAllowed(_) => "vba.network.port_not_allowed",
        }
    }
}

impl std::fmt::Display for NetworkError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUrl(detail) => write!(formatter, "invalid URL: {detail}"),
            Self::UnsupportedScheme(scheme) => {
                write!(formatter, "unsupported URL scheme '{scheme}'")
            }
            Self::UrlTooLong(len) => write!(formatter, "URL length {len} exceeds limit"),
            Self::HostNotAllowed(host) => write!(formatter, "host '{host}' is not allowlisted"),
            Self::PrivateAddressBlocked(host) => {
                write!(
                    formatter,
                    "private/loopback target '{host}' blocked by SSRF policy"
                )
            }
            Self::MethodNotAllowed(method) => write!(formatter, "method '{method}' is not allowed"),
            Self::InvalidHeader(detail) => write!(formatter, "invalid header: {detail}"),
            Self::TooManyHeaders(count) => write!(formatter, "too many headers ({count})"),
            Self::RequestTooLarge { bytes, limit } => {
                write!(
                    formatter,
                    "request body {bytes} bytes exceeds limit {limit}"
                )
            }
            Self::ResponseTooLarge { bytes, limit } => {
                write!(
                    formatter,
                    "response body {bytes} bytes exceeds limit {limit}"
                )
            }
            Self::TooManyRedirects { limit } => {
                write!(formatter, "redirect limit {limit} exceeded")
            }
            Self::Timeout(detail) => write!(formatter, "request timed out: {detail}"),
            Self::RateLimited { limit } => write!(formatter, "request budget {limit} exceeded"),
            Self::ConsentRequired => write!(formatter, "host consent is required"),
            Self::Transport(detail) => write!(formatter, "transport failure: {detail}"),
            Self::PortNotAllowed(port) => write!(formatter, "port {port} is not allowed"),
        }
    }
}

impl std::error::Error for NetworkError {}

/// Parsed absolute HTTP(S) URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    /// Lowercase scheme (`http` or `https`).
    pub scheme: String,
    /// Lowercase host without trailing dot.
    pub host: String,
    /// Effective port.
    pub port: u16,
    /// Request target path starting with `/`.
    pub path: String,
    /// Whether the URL had an explicit port.
    pub explicit_port: bool,
}

impl ParsedUrl {
    /// Returns the canonical `scheme://host[:port]` origin.
    #[must_use]
    pub fn origin(&self) -> String {
        if self.explicit_port {
            format!("{}://{}:{}", self.scheme, self.host, self.port)
        } else {
            format!("{}://{}", self.scheme, self.host)
        }
    }
}

/// Parses and validates an absolute URL for HTTP(S) without ambient lookups.
///
/// # Errors
///
/// Returns [`NetworkError`] for malformed URLs, unsupported schemes, userinfo,
/// control characters, or overlong URLs.
pub fn parse_http_url(url: &str) -> Result<ParsedUrl, NetworkError> {
    if url.len() > MAX_HTTP_URL_BYTES {
        return Err(NetworkError::UrlTooLong(url.len()));
    }
    if url.is_empty() || url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(NetworkError::InvalidUrl(
            "URL is empty or contains whitespace/control characters".to_string(),
        ));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(NetworkError::InvalidUrl(
            "missing '://' scheme separator".to_string(),
        ));
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "http" && scheme_lower != "https" {
        return Err(NetworkError::UnsupportedScheme(scheme_lower));
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(NetworkError::InvalidUrl("missing host".to_string()));
    }
    if authority.contains('@') {
        return Err(NetworkError::InvalidUrl(
            "userinfo in URL authority is not allowed".to_string(),
        ));
    }
    if authority.contains('\\') {
        return Err(NetworkError::InvalidUrl(
            "backslash in URL authority is not allowed".to_string(),
        ));
    }
    // Reject percent-encoded host characters outright (allowlist bypass).
    let (host_part, port_part) = if let Some(stripped) = authority.strip_prefix('[') {
        let Some(end) = stripped.find(']') else {
            return Err(NetworkError::InvalidUrl(
                "unterminated IPv6 literal".to_string(),
            ));
        };
        let host = &stripped[..end];
        let after = &stripped[end + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(port) = after.strip_prefix(':') {
            Some(port)
        } else {
            return Err(NetworkError::InvalidUrl(
                "unexpected characters after IPv6 literal".to_string(),
            ));
        };
        (host, port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, Some(port)),
            Some(_) => {
                return Err(NetworkError::InvalidUrl("malformed host/port".to_string()));
            }
            None => (authority, None),
        }
    };
    if host_part.is_empty() || host_part.contains('%') {
        return Err(NetworkError::InvalidUrl(
            "host is empty or contains percent-encoding".to_string(),
        ));
    }
    let host = host_part.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.contains("..") || host.contains('/') {
        return Err(NetworkError::InvalidUrl("invalid host".to_string()));
    }
    if !host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(NetworkError::InvalidUrl(
            "host contains invalid characters".to_string(),
        ));
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains(".-") || host.contains("-.") {
        return Err(NetworkError::InvalidUrl("invalid host labels".to_string()));
    }
    let default_port = if scheme_lower == "https" { 443 } else { 80 };
    let (port, explicit_port) = if let Some(port_text) = port_part {
        if port_text.is_empty() || !port_text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(NetworkError::InvalidUrl("invalid port".to_string()));
        }
        let port: u16 = port_text
            .parse()
            .map_err(|_| NetworkError::InvalidUrl("port out of range".to_string()))?;
        if port == 0 {
            return Err(NetworkError::InvalidUrl("port 0 is invalid".to_string()));
        }
        (port, true)
    } else {
        (default_port, false)
    };
    let mut path = String::new();
    let remainder = &rest[authority_end..];
    if remainder.is_empty() {
        path.push('/');
    } else if let Some(fragment_index) = remainder.find('#') {
        let before = &remainder[..fragment_index];
        path.push_str(if before.is_empty() { "/" } else { before });
    } else {
        path.push_str(remainder);
    }
    if path.len() > MAX_HTTP_URL_BYTES {
        return Err(NetworkError::UrlTooLong(path.len()));
    }
    Ok(ParsedUrl {
        scheme: scheme_lower,
        host,
        port,
        path,
        explicit_port,
    })
}

fn is_private_or_special_host(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    if let Some(ipv6) = parse_ipv6(host) {
        return is_special_ipv6(ipv6);
    }
    // Resolvers read a host with a numeric last label as an IPv4 address in
    // `inet_aton` notation. Block it if this reading fails.
    let last = host.rsplit('.').next().unwrap_or(host);
    is_ipv4_number(last) && parse_ipv4(host).is_none_or(is_special_ipv4)
}

fn is_special_ipv4(address: std::net::Ipv4Addr) -> bool {
    let [a, b, _, _] = address.octets();
    a == 0
        || a == 10
        || a == 127
        || (a == 100 && (b & 0xC0) == 64)
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 224
}

fn is_special_ipv6(address: std::net::Ipv6Addr) -> bool {
    let embedded =
        |high: u16, low: u16| is_special_ipv4((u32::from(high) << 16 | u32::from(low)).into());
    address.is_loopback()
        || address.is_unspecified()
        || address.is_unique_local()
        || address.is_unicast_link_local()
        || address.is_multicast()
        || match address.segments() {
            // IPv4-compatible, IPv4-mapped, IPv4-translated and NAT64.
            [0, 0, 0, 0, 0, 0 | 0xffff, high, low]
            | [0, 0, 0, 0, 0xffff, 0, high, low]
            | [0x64, 0xff9b, 0, 0, 0, 0, high, low]
            // 6to4.
            | [0x2002, high, low, ..] => embedded(high, low),
            // Local-use NAT64, Teredo and site-local.
            [0x64, 0xff9b, 1, ..] | [0x2001, 0, ..] | [0xfec0..=0xfeff, ..] => true,
            _ => false,
        }
}

fn is_ipv4_number(part: &str) -> bool {
    part.strip_prefix("0x").map_or_else(
        || !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()),
        |hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
    )
}

/// Parses the `inet_aton` forms: one to four decimal, octal (`0`) or
/// hexadecimal (`0x`) parts. The last part fills the remaining bytes.
fn parse_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    let number = |part: &str| {
        if !is_ipv4_number(part) {
            return None;
        }
        match part.strip_prefix("0x") {
            Some("") => Some(0),
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None if part.len() > 1 && part.starts_with('0') => u32::from_str_radix(part, 8).ok(),
            None => part.parse().ok(),
        }
    };
    let parts: Vec<u32> = host.split('.').map(number).collect::<Option<_>>()?;
    let (last, leading) = parts.split_last()?;
    if leading.len() > 3 {
        return None;
    }
    let mut address = 0;
    for (index, part) in leading.iter().enumerate() {
        address |= u32::from(u8::try_from(*part).ok()?) << (24 - 8 * index);
    }
    if u64::from(*last) >= 1 << (32 - 8 * leading.len()) {
        return None;
    }
    Some((address | last).into())
}

fn parse_ipv6(host: &str) -> Option<std::net::Ipv6Addr> {
    if !host.contains(':') {
        return None;
    }
    host.parse::<std::net::Ipv6Addr>().ok()
}

/// Returns whether `host` matches an allowlist entry (exact or `*.suffix`).
#[must_use]
pub fn host_matches_pattern(host: &str, pattern: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let trimmed = pattern.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "*." {
        return false;
    }
    let pattern = trimmed.trim_end_matches('.').to_string();
    if pattern == "*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        if suffix.is_empty() || suffix.contains('*') {
            return false;
        }
        return host.len() > suffix.len()
            && host.ends_with(suffix)
            && host.as_bytes()[host.len() - suffix.len() - 1] == b'.';
    }
    if pattern.contains('*') {
        return false;
    }
    host == pattern
}

fn host_allowed(host: &str, policy: &NetworkPolicy) -> bool {
    policy
        .allowed_domains
        .iter()
        .any(|pattern| host_matches_pattern(host, pattern))
}

/// Validates a request against the network policy (URL, allowlist, SSRF,
/// method, headers, size, ports).
///
/// # Errors
///
/// Returns a typed [`NetworkError`] on the first policy violation.
pub fn validate_request(
    request: &HttpRequest,
    policy: &NetworkPolicy,
    default_timeout_ms: u64,
) -> Result<ParsedUrl, NetworkError> {
    if policy.require_consent {
        return Err(NetworkError::ConsentRequired);
    }
    let parsed = parse_http_url(&request.url)?;
    let method = request.method.to_ascii_uppercase();
    let method_ok = if policy.allowed_methods.is_empty() {
        ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"].contains(&method.as_str())
    } else {
        policy
            .allowed_methods
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&method))
    };
    if !method_ok {
        return Err(NetworkError::MethodNotAllowed(method));
    }
    if !policy.allowed_ports.is_empty() && !policy.allowed_ports.contains(&parsed.port) {
        return Err(NetworkError::PortNotAllowed(parsed.port));
    }
    if policy.allowed_ports.is_empty()
        && parsed.explicit_port
        && parsed.port != 80
        && parsed.port != 443
    {
        return Err(NetworkError::PortNotAllowed(parsed.port));
    }
    if is_private_or_special_host(&parsed.host) && !policy.allow_private_network {
        return Err(NetworkError::PrivateAddressBlocked(parsed.host));
    }
    if !host_allowed(&parsed.host, policy) {
        return Err(NetworkError::HostNotAllowed(parsed.host));
    }
    if request.headers.len() > MAX_HTTP_HEADERS {
        return Err(NetworkError::TooManyHeaders(request.headers.len()));
    }
    for (name, value) in &request.headers {
        if name.is_empty()
            || name.len() > 256
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(NetworkError::InvalidHeader(format!(
                "invalid header name '{name}'"
            )));
        }
        if value.len() > MAX_HTTP_HEADER_BYTES
            || value.contains('\r')
            || value.contains('\n')
            || value.contains('\0')
        {
            return Err(NetworkError::InvalidHeader(format!(
                "invalid header value for '{name}'"
            )));
        }
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "transfer-encoding" | "connection" | "upgrade"
        ) {
            return Err(NetworkError::InvalidHeader(format!(
                "restricted header '{name}' cannot be set by macros"
            )));
        }
    }
    let body_len = request.body.as_ref().map_or(0, |body| body.len() as u64);
    let request_limit = policy.max_request_bytes;
    if body_len > request_limit {
        return Err(NetworkError::RequestTooLarge {
            bytes: body_len,
            limit: request_limit,
        });
    }
    let timeout = request.timeout_ms.unwrap_or(default_timeout_ms);
    if timeout == 0 {
        return Err(NetworkError::Timeout(
            "timeout must be greater than zero".to_string(),
        ));
    }
    Ok(parsed)
}

/// Transport response used by [`MockTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockResponse {
    /// Normal response.
    Respond {
        /// Status code.
        status: u16,
        /// Response headers.
        headers: BTreeMap<String, String>,
        /// Response body.
        body: Vec<u8>,
    },
    /// Deterministic timeout (optionally after a simulated delay).
    Timeout {
        /// Simulated delay in milliseconds.
        delay_ms: u64,
    },
    /// Transport failure.
    Fail(String),
}

impl MockResponse {
    /// Convenience constructor for a 200 text response.
    #[must_use]
    pub fn ok_text(body: impl Into<String>) -> Self {
        Self::Respond {
            status: 200,
            headers: BTreeMap::new(),
            body: body.into().into_bytes(),
        }
    }
}

/// Deterministic mock transport mapping `(METHOD, URL)` to responses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MockTransport {
    routes: BTreeMap<(String, String), MockResponse>,
    default_response: Option<MockResponse>,
    recorded: Vec<HttpRequest>,
}

impl MockTransport {
    /// Creates an empty mock transport (unmatched requests fail).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a response for an exact method/URL pair.
    #[must_use]
    pub fn with_route(
        mut self,
        method: impl Into<String>,
        url: impl Into<String>,
        response: MockResponse,
    ) -> Self {
        self.routes
            .insert((method.into().to_ascii_uppercase(), url.into()), response);
        self
    }

    /// Sets the fallback response used when no route matches.
    #[must_use]
    pub fn with_default(mut self, response: MockResponse) -> Self {
        self.default_response = Some(response);
        self
    }

    /// Returns recorded requests in order.
    #[must_use]
    pub fn recorded(&self) -> &[HttpRequest] {
        &self.recorded
    }

    /// Executes one request (no redirect handling here; see
    /// [`NetworkRuntime::execute`]).
    ///
    /// # Errors
    ///
    /// Returns [`NetworkError`] for transport failures or simulated timeouts.
    pub fn send(
        &mut self,
        request: &HttpRequest,
        timeout_ms: u64,
    ) -> Result<HttpResponse, NetworkError> {
        self.recorded.push(request.clone());
        let response = self
            .routes
            .get(&(request.method.to_ascii_uppercase(), request.url.clone()))
            .or(self.default_response.as_ref())
            .cloned()
            .ok_or_else(|| {
                NetworkError::Transport(format!(
                    "no mock route for {} {}",
                    request.method, request.url
                ))
            })?;
        match response {
            MockResponse::Respond {
                status,
                headers,
                body,
            } => Ok(HttpResponse {
                status,
                headers,
                body,
                final_url: None,
            }),
            MockResponse::Timeout { delay_ms } => Err(NetworkError::Timeout(format!(
                "simulated timeout after {delay_ms}ms (limit {timeout_ms}ms)"
            ))),
            MockResponse::Fail(detail) => Err(NetworkError::Transport(detail)),
        }
    }
}

/// Trait for host-injected HTTP transports.
pub trait Transport {
    /// Executes one request. The engine handles redirects/limits around it.
    ///
    /// # Errors
    ///
    /// Returns [`NetworkError`] on transport failure or timeout.
    fn send(&mut self, request: &HttpRequest) -> Result<HttpResponse, NetworkError>;
}

impl Transport for MockTransport {
    fn send(&mut self, request: &HttpRequest) -> Result<HttpResponse, NetworkError> {
        self.send(request, DEFAULT_TIMEOUT_MS)
    }
}

/// Stateful policy-enforcing network runtime around a transport.
#[derive(Debug)]
pub struct NetworkRuntime<T: Transport> {
    policy: NetworkPolicy,
    transport: T,
    requests_used: usize,
}

impl<T: Transport> NetworkRuntime<T> {
    /// Creates a runtime with the given policy and transport.
    #[must_use]
    pub fn new(policy: NetworkPolicy, transport: T) -> Self {
        Self {
            policy,
            transport,
            requests_used: 0,
        }
    }

    /// Returns the policy.
    #[must_use]
    pub const fn policy(&self) -> &NetworkPolicy {
        &self.policy
    }

    /// Returns the number of requests sent in this session.
    #[must_use]
    pub const fn requests_used(&self) -> usize {
        self.requests_used
    }

    /// Executes a request end-to-end with policy validation, redirects,
    /// response size limits, and effect reporting.
    ///
    /// # Errors
    ///
    /// Returns a typed [`NetworkError`] for any policy/transport failure. The
    /// error carries an effect through [`NetworkError`] metadata only; callers
    /// receive effects separately from [`Self::execute_with_effect`].
    pub fn execute(&mut self, request: &HttpRequest) -> Result<HttpResponse, NetworkError> {
        self.execute_with_effect(request)
            .map(|(response, _)| response)
    }

    /// Executes a request and returns the response plus its effect record.
    ///
    /// # Errors
    ///
    /// Returns a typed [`NetworkError`] for any policy/transport failure.
    pub fn execute_with_effect(
        &mut self,
        request: &HttpRequest,
    ) -> Result<(HttpResponse, NetworkEffect), NetworkError> {
        if self.requests_used >= self.policy.max_requests {
            return Err(NetworkError::RateLimited {
                limit: self.policy.max_requests,
            });
        }
        validate_request(request, &self.policy, self.policy.timeout_ms)?;
        self.requests_used += 1;
        let mut current = request.clone();
        let mut redirects = 0u32;
        let mut visited = Vec::new();
        let request_bytes = current.body.as_ref().map_or(0, |body| body.len() as u64);
        loop {
            let parsed = parse_http_url(&current.url)?;
            if visited.contains(&current.url) {
                return Err(NetworkError::TooManyRedirects {
                    limit: self.policy.max_redirects,
                });
            }
            visited.push(current.url.clone());
            let timeout = current.timeout_ms.unwrap_or(self.policy.timeout_ms);
            if timeout == 0 {
                return Err(NetworkError::Timeout("zero timeout".to_string()));
            }
            let mut response = self.transport.send(&current)?;
            let response_len = response.body.len() as u64;
            if response_len > self.policy.max_response_bytes {
                return Err(NetworkError::ResponseTooLarge {
                    bytes: response_len,
                    limit: self.policy.max_response_bytes,
                });
            }
            if matches!(response.status, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = response
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                    .map(|(_, value)| value.clone())
            {
                if !self.policy.follow_redirects || !current.follow_redirects {
                    return Err(NetworkError::TooManyRedirects { limit: 0 });
                }
                if redirects >= self.policy.max_redirects {
                    return Err(NetworkError::TooManyRedirects {
                        limit: self.policy.max_redirects,
                    });
                }
                redirects += 1;
                let next_url = resolve_redirect_url(&parsed, &location)?;
                let next_parsed = parse_http_url(&next_url)?;
                if is_private_or_special_host(&next_parsed.host)
                    && !self.policy.allow_private_network
                {
                    return Err(NetworkError::PrivateAddressBlocked(next_parsed.host));
                }
                if !host_allowed(&next_parsed.host, &self.policy) {
                    return Err(NetworkError::HostNotAllowed(next_parsed.host));
                }
                let next_method = if response.status == 303
                    || (matches!(response.status, 301 | 302)
                        && current.method.eq_ignore_ascii_case("POST"))
                {
                    "GET".to_string()
                } else {
                    current.method.clone()
                };
                current = HttpRequest {
                    method: next_method,
                    url: next_url,
                    headers: current.headers.clone(),
                    body: if matches!(response.status, 301..=303) {
                        None
                    } else {
                        current.body.clone()
                    },
                    timeout_ms: current.timeout_ms,
                    follow_redirects: current.follow_redirects,
                };
                continue;
            }
            let effect = NetworkEffect {
                method: request.method.to_ascii_uppercase(),
                url: request.url.clone(),
                final_url: if redirects > 0 {
                    response.final_url = Some(current.url.clone());
                    Some(current.url.clone())
                } else {
                    None
                },
                status: response.status,
                request_bytes,
                response_bytes: response_len,
                redirects,
            };
            return Ok((response, effect));
        }
    }
}

fn resolve_redirect_url(base: &ParsedUrl, location: &str) -> Result<String, NetworkError> {
    if location.contains('\r') || location.contains('\n') {
        return Err(NetworkError::InvalidUrl(
            "redirect location contains control characters".to_string(),
        ));
    }
    if location.starts_with("http://") || location.starts_with("https://") {
        return Ok(location.to_string());
    }
    if let Some(rest) = location.strip_prefix("//") {
        return Ok(format!("{}://{}", base.scheme, rest));
    }
    if location.starts_with('/') {
        return Ok(format!("{}{}", base.origin(), location));
    }
    // Relative path: strip query/fragment, resolve against base directory.
    let base_path = base.path.split('?').next().unwrap_or("/");
    let directory = match base_path.rfind('/') {
        Some(index) => &base_path[..=index],
        None => "/",
    };
    Ok(format!("{}{}{}", base.origin(), directory, location))
}

/// Builds a policy denial event for effects reporting.
#[must_use]
pub fn policy_denied_event(error: &NetworkError) -> ExecutionEvent {
    ExecutionEvent::PolicyDenied {
        code: error.code().to_string(),
        detail: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_matching_rejects_suffix_bypass() {
        assert!(host_matches_pattern("api.example.com", "*.example.com"));
        assert!(host_matches_pattern("example.com", "example.com"));
        assert!(!host_matches_pattern("evil-example.com", "*.example.com"));
        assert!(!host_matches_pattern(
            "example.com.evil.test",
            "example.com"
        ));
        assert!(host_matches_pattern("anything.test", "*"));
        assert!(!host_matches_pattern("a.b.test", "*."));
    }

    #[test]
    fn url_parser_rejects_userinfo_and_encoder_tricks() {
        assert!(parse_http_url("https://user@example.com/").is_err());
        assert!(parse_http_url("https://ex%61mple.com/").is_err());
        assert!(parse_http_url("file:///etc/passwd").is_err());
        assert!(parse_http_url("https://example.com/").is_ok());
    }
}
