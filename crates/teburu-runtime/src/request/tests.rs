use super::*;
use teburu_core::date::DateSystem;

#[test]
fn typed_input_spec_validates_responses() {
    let spec = InputSpec::value("count", BindingType::Integer)
        .with_constraints(BindingConstraints::new().with_min(1.0).with_max(10.0));
    assert_eq!(
        spec.validate_response(&InputValue::Integer(5), DateSystem::Date1900),
        Ok(())
    );
    assert!(
        spec.validate_response(&InputValue::Integer(11), DateSystem::Date1900)
            .is_err()
    );
    assert!(
        spec.validate_response(&InputValue::Text("5".to_owned()), DateSystem::Date1900)
            .is_err()
    );
}

#[test]
fn message_button_and_form_specs_validate() {
    let button_spec = InputSpec::message_button(
        "choice",
        "Proceed?",
        vec![
            MessageButton::new("yes", "Yes"),
            MessageButton::new("no", "No"),
        ],
    );
    assert!(
        button_spec
            .validate_response(&InputValue::Text("yes".to_owned()), DateSystem::Date1900)
            .is_ok()
    );
    assert!(
        button_spec
            .validate_response(&InputValue::Integer(2), DateSystem::Date1900)
            .is_ok()
    );
    assert!(
        button_spec
            .validate_response(&InputValue::Integer(3), DateSystem::Date1900)
            .is_err()
    );

    let form = FormSpec::new("Details")
        .with_field(FormFieldSpec::new("name", "Name", BindingType::Text))
        .with_field(FormFieldSpec::new("age", "Age", BindingType::Integer).optional());
    let form_spec = InputSpec::form("details", form.clone());
    let mut responses = BTreeMap::new();
    responses.insert("name".to_owned(), InputValue::Text("Ada".to_owned()));
    assert!(
        form_spec
            .validate_response(&InputValue::Form(responses.clone()), DateSystem::Date1900)
            .is_ok()
    );
    responses.insert("extra".to_owned(), InputValue::Bool(true));
    assert!(
        form_spec
            .validate_response(&InputValue::Form(responses), DateSystem::Date1900)
            .is_err()
    );
}

#[test]
fn capability_policy_allowlist_and_result_validation() {
    assert!(!CapabilityPolicy::new().permits("example.com"));
    let policy = CapabilityPolicy::new()
        .with_allowlist(["example.com", "*.data.test"])
        .with_require_consent(false);
    assert!(policy.permits("EXAMPLE.com"));
    assert!(policy.permits("api.data.test"));
    assert!(!policy.permits("evil.test"));

    let request = CapabilityRequest::new(
        "fetch",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(policy);
    let limits = Limits::default();
    assert_eq!(
        CapabilityResult::Http(HttpResponse::new(200, b"ok".to_vec()))
            .validate_for(&request, &limits),
        Ok(())
    );
    assert!(
        CapabilityResult::EnvironmentLookup { value: None }
            .validate_for(&request, &limits)
            .is_err()
    );
    assert_eq!(
        CapabilityResult::Denied {
            reason: "allowlist".to_owned()
        }
        .validate_for(&request, &limits),
        Ok(())
    );
}
