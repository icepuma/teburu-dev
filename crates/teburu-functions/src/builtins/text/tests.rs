use super::delimiters::{delimiter_positions_multi, split_text};
use super::strings::{cp1252_char, cp1252_code};
use super::*;

#[test]
fn cp1252_round_trips() {
    assert_eq!(cp1252_char(65), 'A');
    assert_eq!(cp1252_char(128), '€');
    assert_eq!(cp1252_char(153), '™');
    assert_eq!(cp1252_code('A'), Some(65));
    assert_eq!(cp1252_code('€'), Some(128));
    assert_eq!(cp1252_code('漢'), None);
}

#[test]
fn wildcard_matching_prefix() {
    assert!(wildcard_prefix_matches("a*c", &['a', 'b', 'c']));
    assert!(wildcard_prefix_matches("a?c", &['a', 'b', 'c']));
    assert!(!wildcard_prefix_matches("a?c", &['a', 'b']));
    assert!(wildcard_prefix_matches("~*", &['*']));
    assert!(wildcard_prefix_matches(
        "a*bc*d",
        &['a', 'b', 'x', 'b', 'c', 'y', 'd']
    ));
    assert!(!wildcard_prefix_matches("a*bc*d", &['a', 'b', 'c', 'e']));
    assert!(wildcard_prefix_matches("a**b", &['a', 'x', 'y', 'b']));
}

#[test]
fn split_text_non_overlapping() {
    let delimiters = vec![",".to_owned()];
    assert_eq!(
        split_text("a,,b", &delimiters, false, false),
        vec!["a", "", "b"]
    );
    assert_eq!(split_text("a,,b", &delimiters, true, false), vec!["a", "b"]);
    assert_eq!(
        split_text("aXbxc", &[String::from("x")], false, true),
        vec!["a", "b", "c"]
    );
}

#[test]
fn delimiter_positions_are_non_overlapping() {
    assert_eq!(
        delimiter_positions_multi("aaaa", &[String::from("aa")], false),
        vec![(0, 2), (2, 2)]
    );
    assert_eq!(
        delimiter_positions_multi("a-b_c", &[String::from("-"), String::from("_")], false),
        vec![(1, 1), (3, 1)]
    );
}

#[test]
fn format_error_maps_to_excel_error() {
    assert_eq!(
        teburu_calc::format::FormatError::DateOutOfRange.excel_error(),
        ExcelError::Value
    );
    assert_eq!(
        teburu_calc::format::FormatError::NonFinite.excel_error(),
        ExcelError::Num
    );
}
