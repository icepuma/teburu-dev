//! Entrypoint for the example-only Teburu HTTP webservice wrapper.

use std::net::TcpListener;
use std::process::ExitCode;
use std::time::Duration;

use teburu_webservice::{
    DEFAULT_MAX_BODY_BYTES, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_SESSIONS,
    DEFAULT_REQUEST_TIMEOUT_SECONDS, ServerConfig, serve,
};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("teburu-webservice: error: {error}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "Usage: teburu-webservice [--bind ADDR:PORT]\n\n\
             Environment variables:\n  \
             TEBURU_WS_BIND (default 127.0.0.1:8080)\n  \
             TEBURU_WS_MAX_BODY_BYTES (default {DEFAULT_MAX_BODY_BYTES})\n  \
             TEBURU_WS_MAX_HEADER_BYTES (default {DEFAULT_MAX_HEADER_BYTES})\n  \
             TEBURU_WS_MAX_SESSIONS (default {DEFAULT_MAX_SESSIONS})\n  \
             TEBURU_WS_REQUEST_TIMEOUT_SECONDS (default {DEFAULT_REQUEST_TIMEOUT_SECONDS})\n\n\
             This is an example-only wrapper around the native Teburu runtime.\n\
             Source offer: https://github.com/icepuma/teburu-dev"
        );
        return Ok(());
    }
    let mut bind = std::env::var("TEBURU_WS_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--bind" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--bind requires an ADDR:PORT value".to_owned());
                };
                bind = value.clone();
                index += 2;
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    let max_body_bytes = env_usize("TEBURU_WS_MAX_BODY_BYTES")?.unwrap_or(DEFAULT_MAX_BODY_BYTES);
    let max_header_bytes =
        env_usize("TEBURU_WS_MAX_HEADER_BYTES")?.unwrap_or(DEFAULT_MAX_HEADER_BYTES);
    let max_sessions = env_usize("TEBURU_WS_MAX_SESSIONS")?.unwrap_or(DEFAULT_MAX_SESSIONS);
    let request_timeout_seconds =
        env_u64("TEBURU_WS_REQUEST_TIMEOUT_SECONDS")?.unwrap_or(DEFAULT_REQUEST_TIMEOUT_SECONDS);
    if max_body_bytes == 0 {
        return Err("TEBURU_WS_MAX_BODY_BYTES must be greater than zero".to_owned());
    }
    if max_header_bytes == 0 {
        return Err("TEBURU_WS_MAX_HEADER_BYTES must be greater than zero".to_owned());
    }
    if max_sessions == 0 {
        return Err("TEBURU_WS_MAX_SESSIONS must be greater than zero".to_owned());
    }
    if request_timeout_seconds == 0 {
        return Err("TEBURU_WS_REQUEST_TIMEOUT_SECONDS must be greater than zero".to_owned());
    }
    let config = ServerConfig::default()
        .with_max_body_bytes(max_body_bytes)
        .with_max_header_bytes(max_header_bytes)
        .with_max_sessions(max_sessions)
        .with_request_timeout(Duration::from_secs(request_timeout_seconds));
    let listener =
        TcpListener::bind(&bind).map_err(|error| format!("cannot bind {bind}: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("cannot read listener address: {error}"))?;
    eprintln!(
        "teburu-webservice: listening on http://{address} (example-only; source offer https://github.com/icepuma/teburu-dev)"
    );
    serve(&listener, config).map_err(|error| format!("server error: {error}"))
}

fn env_usize(name: &str) -> Result<Option<usize>, String> {
    match std::env::var(name) {
        Ok(value) => value
            .parse::<usize>()
            .map(Some)
            .map_err(|error| format!("invalid {name}: {error}")),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} is not valid UTF-8")),
    }
}

fn env_u64(name: &str) -> Result<Option<u64>, String> {
    match std::env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .map(Some)
            .map_err(|error| format!("invalid {name}: {error}")),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} is not valid UTF-8")),
    }
}
