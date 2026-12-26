//! Redirect URL resolution, target validation, header stripping, and loop-key
//! helpers for [`super::NetworkRuntime`].

use super::address::is_private_or_special_host;
use super::{NetworkError, NetworkPolicy, ParsedUrl, host_allowed};

pub(super) fn validate_method(method: &str, policy: &NetworkPolicy) -> Result<(), NetworkError> {
    let upper = method.to_ascii_uppercase();
    let method_ok = if policy.allowed_methods.is_empty() {
        ["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"].contains(&upper.as_str())
    } else {
        policy
            .allowed_methods
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&upper))
    };
    if !method_ok {
        return Err(NetworkError::MethodNotAllowed(upper));
    }
    Ok(())
}

pub(super) fn validate_target(
    parsed: &ParsedUrl,
    policy: &NetworkPolicy,
) -> Result<(), NetworkError> {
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
        return Err(NetworkError::PrivateAddressBlocked(parsed.host.clone()));
    }
    if !host_allowed(&parsed.host, policy) {
        return Err(NetworkError::HostNotAllowed(parsed.host.clone()));
    }
    Ok(())
}

pub(super) fn canonical_url_key(parsed: &ParsedUrl) -> String {
    format!(
        "{}://{}:{}{}",
        parsed.scheme, parsed.host, parsed.port, parsed.path
    )
}

pub(super) fn is_cross_origin(from: &ParsedUrl, to: &ParsedUrl) -> bool {
    from.scheme != to.scheme || from.host != to.host || from.port != to.port
}

pub(super) fn is_sensitive_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("proxy-authorization")
}

pub(super) fn resolve_redirect_url(
    base: &ParsedUrl,
    location: &str,
) -> Result<String, NetworkError> {
    if location.contains('\r') || location.contains('\n') {
        return Err(NetworkError::InvalidUrl(
            "redirect location contains control characters".to_string(),
        ));
    }
    if let Some(scheme) = location.get(..7)
        && scheme.eq_ignore_ascii_case("http://")
    {
        return Ok(format!("http://{}", &location[7..]));
    }
    if let Some(scheme) = location.get(..8)
        && scheme.eq_ignore_ascii_case("https://")
    {
        return Ok(format!("https://{}", &location[8..]));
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
