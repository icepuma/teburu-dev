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

#[test]
fn case_insensitive_range_crossing_ascii_boundary_does_not_invert() {
    for pattern in ["[K-a]", "[Z-a]"] {
        let regex = Regex::new(pattern, true).expect("valid");
        assert!(
            regex.is_match("z").expect("match"),
            "{pattern} should match z"
        );
        assert!(
            regex.is_match("Z").expect("match"),
            "{pattern} should match Z"
        );
        assert!(
            regex.is_match("a").expect("match"),
            "{pattern} should match a"
        );
        assert!(
            regex.is_match("A").expect("match"),
            "{pattern} should match A"
        );
    }
    let k_to_a = Regex::new("[K-a]", true).expect("valid");
    assert!(k_to_a.is_match("l").expect("match"));
    assert!(k_to_a.is_match("L").expect("match"));
    assert!(k_to_a.is_match("k").expect("match"));
    assert!(!k_to_a.is_match("b").expect("match"));
}

#[test]
fn backref_comparison_charges_steps_and_depth_limit_reports_max_depth() {
    // Low recursion depth (<= 10), 256 branches each matching a 2,000-char backref:
    // ~5,000 steps without per-character charging vs >500,000 steps with charging.
    let backref_regex = Regex::new(r"^(a{1000}a{1000})(?:a?){8}\1!$", false).expect("valid");
    let text = "a".repeat(4_008);
    assert_eq!(
        backref_regex.is_match(&text),
        Err(RegexError::LimitExceeded {
            limit: REGEX_MAX_STEPS
        })
    );

    let deep_regex = Regex::new("(?:a?){550}", false).expect("valid");
    assert_eq!(
        deep_regex.is_match("a"),
        Err(RegexError::LimitExceeded {
            limit: REGEX_MAX_DEPTH as u64
        })
    );
}
