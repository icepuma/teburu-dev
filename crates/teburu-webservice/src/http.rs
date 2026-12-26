use std::time::Instant;

use super::{
    AppError, BTreeMap, Read, Request, Response, SOURCE_OFFER_HTML, SOURCE_OFFER_URL, ServerConfig,
    State, TcpStream, Write, create_session, delete_session, emit_session, export_session,
    find_subslice, json, known_path, provide_capability_responses, provide_input_responses,
    recalc_session, reset_session, run_workflow, schema_document, session_snapshot,
    session_summary, set_inputs, validate_session,
};

fn apply_remaining_timeout(stream: &TcpStream, deadline: Instant) -> Result<(), AppError> {
    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
        return Err(AppError::request_timeout("request read timed out"));
    };
    if remaining.is_zero() {
        return Err(AppError::request_timeout("request read timed out"));
    }
    let _ = stream.set_read_timeout(Some(remaining));
    Ok(())
}

fn map_read_error(error: &std::io::Error, context: &str) -> AppError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        AppError::request_timeout(format!("{context}: timed out"))
    } else {
        AppError::bad_request(format!("{context}: {error}"))
    }
}

pub(super) fn read_request(
    stream: &mut TcpStream,
    config: &ServerConfig,
) -> Result<Request, AppError> {
    let deadline = Instant::now() + config.request_timeout;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = find_subslice(&buffer, b"\r\n\r\n") {
            break position;
        }
        if buffer.len() >= config.max_header_bytes {
            return Err(AppError::payload_too_large(
                "request headers exceed max_header_bytes",
            ));
        }
        apply_remaining_timeout(stream, deadline)?;
        let max_read = config
            .max_header_bytes
            .saturating_sub(buffer.len())
            .min(chunk.len());
        let read = stream
            .read(&mut chunk[..max_read])
            .map_err(|error| map_read_error(&error, "failed to read request"))?;
        if read == 0 {
            return Err(AppError::bad_request(
                "connection closed before request headers completed",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    if header_end + 4 > config.max_header_bytes {
        return Err(AppError::payload_too_large(
            "request headers exceed max_header_bytes",
        ));
    }
    let head = std::str::from_utf8(&buffer[..header_end])
        .map_err(|_| AppError::bad_request("request headers are not valid UTF-8"))?;
    let mut lines = head.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| AppError::bad_request("missing HTTP request line"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| AppError::bad_request("missing HTTP method"))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| AppError::bad_request("missing HTTP request target"))?;
    let version = parts
        .next()
        .ok_or_else(|| AppError::bad_request("missing HTTP version"))?;
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") || parts.next().is_some() {
        return Err(AppError::bad_request("malformed HTTP request line"));
    }
    let mut headers = BTreeMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| AppError::bad_request("malformed HTTP header line"))?;
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err(AppError::bad_request("empty HTTP header name"));
        }
        if headers
            .insert(name.clone(), value.trim().to_owned())
            .is_some()
        {
            return Err(AppError::bad_request(format!(
                "duplicate HTTP header {name:?}"
            )));
        }
    }
    if headers.contains_key("transfer-encoding") {
        return Err(AppError::bad_request(
            "chunked Transfer-Encoding is not supported; send Content-Length",
        ));
    }
    let content_length = match headers.get("content-length") {
        Some(value) => {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(AppError::bad_request("invalid Content-Length header"));
            }
            value
                .parse::<usize>()
                .map_err(|_| AppError::bad_request("invalid Content-Length header"))?
        }
        None => 0,
    };
    if content_length > config.max_body_bytes {
        return Err(AppError::payload_too_large(format!(
            "request body of {content_length} bytes exceeds max_body_bytes {}",
            config.max_body_bytes
        )));
    }
    let mut body = buffer[header_end + 4..].to_vec();
    if body.len() > content_length {
        body.truncate(content_length);
    }
    let mut body_chunk = [0u8; 8192];
    while body.len() < content_length {
        apply_remaining_timeout(stream, deadline)?;
        let remaining = content_length - body.len();
        let max_read = remaining.min(body_chunk.len());
        let read = stream
            .read(&mut body_chunk[..max_read])
            .map_err(|error| map_read_error(&error, "failed to read body"))?;
        if read == 0 {
            return Err(AppError::bad_request(
                "request body ended before Content-Length bytes",
            ));
        }
        body.extend_from_slice(&body_chunk[..read]);
    }
    let (raw_path, raw_query) = target
        .split_once('?')
        .map_or((target, ""), |(path, query)| (path, query));
    if !raw_path.starts_with('/') {
        return Err(AppError::bad_request(
            "HTTP request target must be an origin-form path starting with '/'",
        ));
    }
    let segments = raw_path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(percent_decode)
        .collect::<Result<Vec<_>, _>>()?;
    let mut query = BTreeMap::new();
    if !raw_query.is_empty() {
        for pair in raw_query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            query.insert(percent_decode(key)?, percent_decode(value)?);
        }
    }
    Ok(Request {
        method,
        segments,
        query,
        body,
    })
}

pub(super) fn percent_decode(input: &str) -> Result<String, AppError> {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let Some(high) = bytes.get(index + 1).copied() else {
                    return Err(AppError::bad_request("truncated percent escape in URL"));
                };
                let Some(low) = bytes.get(index + 2).copied() else {
                    return Err(AppError::bad_request("truncated percent escape in URL"));
                };
                let high = hex_value(high)
                    .ok_or_else(|| AppError::bad_request("invalid percent escape in URL"))?;
                let low = hex_value(low)
                    .ok_or_else(|| AppError::bad_request("invalid percent escape in URL"))?;
                decoded.push((high << 4) | low);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).map_err(|_| AppError::bad_request("URL is not valid UTF-8"))
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(super) fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

pub(super) fn write_response(stream: &mut TcpStream, response: Response) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
        response.status,
        reason_phrase(response.status),
        response.content_type,
        response.body.len()
    );
    for (name, value) in response.headers {
        head.push_str(&name);
        head.push_str(": ");
        head.push_str(&value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    // Briefly drain a bounded amount of unread request bytes (RFC 9112 §9.6)
    // so closing after an early 4xx response sends FIN instead of RST.
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(50)));
    let mut drain = [0u8; 4096];
    for _ in 0..16 {
        match stream.read(&mut drain) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    Ok(())
}

pub(super) fn route(
    request: &Request,
    state: &mut State,
    config: &ServerConfig,
) -> Result<Response, AppError> {
    let segments: Vec<&str> = request.segments.iter().map(String::as_str).collect();
    match (request.method.as_str(), segments.as_slice()) {
        ("GET", [] | ["source-offer"]) => Ok(Response::html(200, SOURCE_OFFER_HTML)),
        ("GET", ["health"]) => Response::json(
            200,
            &json!({
                "schema": "teburu.webservice.health.v1",
                "schema_version": 1,
                "status": "ok",
                "service": "teburu-webservice-example",
                "version": teburu::VERSION,
                "source_offer": SOURCE_OFFER_URL,
            }),
        ),
        ("GET", ["v1", "schema"]) => Response::json(200, &schema_document(config)),
        ("POST", ["v1", "sessions"]) => create_session(request, state),
        ("GET", ["v1", "sessions", id]) => session_summary(state, id),
        ("DELETE", ["v1", "sessions", id]) => delete_session(state, id),
        ("GET", ["v1", "sessions", id, "snapshot"]) => session_snapshot(state, id),
        ("POST", ["v1", "sessions", id, "validate"]) => validate_session(request, state, id),
        ("POST", ["v1", "sessions", id, "inputs"]) => set_inputs(request, state, id),
        ("POST", ["v1", "sessions", id, "recalc"]) => recalc_session(request, state, id),
        ("POST", ["v1", "sessions", id, "run"]) => run_workflow(request, state, id),
        ("POST", ["v1", "sessions", id, "responses", "inputs"]) => {
            provide_input_responses(request, state, id)
        }
        ("POST", ["v1", "sessions", id, "responses", "capabilities"]) => {
            provide_capability_responses(request, state, id)
        }
        ("POST", ["v1", "sessions", id, "reset"]) => reset_session(state, id),
        ("GET", ["v1", "sessions", id, "export"]) => export_session(request, state, id),
        ("POST", ["v1", "sessions", id, "emit"]) => emit_session(state, id),
        _ => {
            if known_path(&segments) {
                Err(AppError::method_not_allowed(
                    "method not allowed for this path",
                ))
            } else {
                Err(AppError::not_found("unknown endpoint"))
            }
        }
    }
}
