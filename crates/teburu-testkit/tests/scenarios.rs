//! Synthetic end-to-end scenario catalog integrity tests (M9-27).

use teburu_wire::runtime::{BindingManifestDto, InputValuesDocumentDto};

#[test]
fn scenario_catalog_ids_are_unique_and_cover_required_families() {
    let scenarios = teburu_testkit::scenarios();
    assert_eq!(scenarios.len(), 5);
    let ids: Vec<&str> = scenarios.iter().map(|scenario| scenario.id).collect();
    assert_eq!(
        ids,
        vec![
            "quote-calculator",
            "loan-model",
            "unit-converter",
            "inventory-rollup",
            "prompt-form-workflow"
        ]
    );
    for scenario in scenarios {
        assert!(!scenario.title.is_empty());
        assert!(!scenario.description.is_empty());
        assert!(!scenario.cells.is_empty());
        assert!(!scenario.expected_outputs.is_empty());
        assert!(teburu_testkit::scenario(scenario.id).is_some());
    }
    assert!(teburu_testkit::scenario("missing").is_none());
}

#[test]
fn scenario_manifests_are_valid_versioned_documents() {
    for scenario in teburu_testkit::scenarios() {
        let dto = BindingManifestDto::from_json_str(scenario.manifest_json)
            .unwrap_or_else(|error| panic!("{} manifest invalid: {error}", scenario.id));
        assert_eq!(dto.schema, "teburu.runtime.manifest.v1");
        assert_eq!(dto.schema_version, 1);
        let manifest = dto.to_manifest().expect("manifest domain");
        for output in scenario.expected_outputs {
            assert!(
                manifest.output(output).is_some(),
                "{} missing output {output}",
                scenario.id
            );
        }
        assert!(!manifest.inputs.is_empty());
    }
}

#[test]
fn scenario_inputs_are_valid_typed_documents() {
    for scenario in teburu_testkit::scenarios() {
        let document = InputValuesDocumentDto::from_json_str(scenario.inputs_json)
            .unwrap_or_else(|error| panic!("{} inputs invalid: {error}", scenario.id));
        assert_eq!(document.schema, "teburu.runtime.inputs.v1");
        let named = document.named_inputs().expect("named inputs");
        assert!(!named.is_empty());
        let manifest = BindingManifestDto::from_json_str(scenario.manifest_json)
            .expect("manifest")
            .to_manifest()
            .expect("domain");
        for name in named.keys() {
            assert!(
                manifest.input(name).is_some(),
                "{} inputs document has unknown binding {name}",
                scenario.id
            );
        }
    }
}

#[test]
fn prompt_form_scenario_declares_every_input_output_kind() {
    let scenario = teburu_testkit::scenario("prompt-form-workflow").expect("scenario");
    assert_eq!(scenario.cli_workflow, Some("prompt"));
    let manifest = BindingManifestDto::from_json_str(scenario.manifest_json)
        .expect("manifest")
        .to_manifest()
        .expect("domain");
    let kinds: Vec<&str> = manifest
        .inputs
        .iter()
        .map(|input| input.target.kind_str())
        .collect();
    for expected in [
        "cell",
        "prompt_field",
        "form_field",
        "workflow_argument",
        "procedure_argument",
        "message_response",
        "host_input",
        "file_input",
    ] {
        assert!(kinds.contains(&expected), "missing input kind {expected}");
    }
    let output_kinds: Vec<&str> = manifest
        .outputs
        .iter()
        .map(|output| output.target.kind_str())
        .collect();
    for expected in ["cell", "workflow_return", "message_event"] {
        assert!(
            output_kinds.contains(&expected),
            "missing output kind {expected}"
        );
    }
    let inputs = InputValuesDocumentDto::from_json_str(scenario.inputs_json).expect("inputs");
    let _ = inputs.named_inputs().expect("named");
    let _ = teburu_wire::runtime::encode_manifest_json(&manifest).expect("canonical manifest");
}
