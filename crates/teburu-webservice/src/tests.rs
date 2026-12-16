use super::http::{percent_decode, reason_phrase};
use super::*;

#[test]
fn config_helpers_and_private_utilities() {
    let config = ServerConfig::new()
        .with_max_body_bytes(1)
        .with_max_header_bytes(2)
        .with_max_sessions(3)
        .with_request_timeout(Duration::from_millis(4));
    assert_eq!(config.max_body_bytes, 1);
    assert_eq!(config.max_header_bytes, 2);
    assert_eq!(config.max_sessions, 3);
    assert_eq!(config.request_timeout, Duration::from_millis(4));
    assert_eq!(find_subslice(b"abc", b""), Some(0));
    assert_eq!(find_subslice(b"abc", b"bc"), Some(1));
    assert_eq!(find_subslice(b"abc", b"z"), None);
    assert_eq!(percent_decode("%41%62").expect("decode"), "Ab");
    assert!(percent_decode("%4").is_err());
    assert!(percent_decode("%zz").is_err());
    assert!(percent_decode("%f").is_err());
    assert_eq!(reason_phrase(204), "No Content");
    assert_eq!(reason_phrase(500), "Internal Server Error");
    assert_eq!(reason_phrase(999), "Unknown");
    let error = AppError::internal("boom");
    assert_eq!(format!("{error}"), "internal (500): boom");
    let empty: ValidateRequest = parse_optional_json(b" \n\t", "empty").expect("default");
    assert!(empty.mode.is_none());
    assert!(parse_json::<ValidateRequest>(b"{", "bad").is_err());
}
