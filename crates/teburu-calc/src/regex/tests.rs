use super::*;

#[test]
fn basic_literal_and_quantifier_matching() {
    let regex = Regex::new("a+b", false).expect("valid");
    assert!(regex.is_match("caaab").expect("match"));
    assert!(!regex.is_match("caaa").expect("match"));
}

#[test]
fn captures_and_alternation() {
    let regex = Regex::new("(cat|dog)-(\\d+)", false).expect("valid");
    let found = regex.find("xx dog-42 yy").expect("find").expect("some");
    assert_eq!(
        found
            .group_text(&"xx dog-42 yy".chars().collect::<Vec<_>>(), 1)
            .as_deref(),
        Some("dog")
    );
    assert_eq!(
        found
            .group_text(&"xx dog-42 yy".chars().collect::<Vec<_>>(), 2)
            .as_deref(),
        Some("42")
    );
}

#[test]
fn case_insensitive_and_classes() {
    let regex = Regex::new("[a-z]+", true).expect("valid");
    assert!(regex.is_match("ABC").expect("match"));
    let regex = Regex::new("^\\d{2,3}$", false).expect("valid");
    assert!(regex.is_match("123").expect("match"));
    assert!(!regex.is_match("12a").expect("match"));
}

#[test]
fn redos_pattern_hits_step_limit() {
    let regex = Regex::new("(a+)+$", false).expect("valid");
    let input = "a".repeat(40) + "!";
    assert_eq!(
        regex.is_match(&input),
        Err(RegexError::LimitExceeded {
            limit: REGEX_MAX_STEPS
        })
    );
}

#[test]
fn replacement_expansion() {
    let regex = Regex::new("(\\w+)@(\\w+)", false).expect("valid");
    let chars: Vec<char> = "a@b".chars().collect();
    let found = regex.find("a@b").expect("find").expect("some");
    assert_eq!(Regex::expand_replacement("$2-$1", &found, &chars), "b-a");
}
