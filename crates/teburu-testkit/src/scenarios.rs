//! Synthetic end-to-end application scenario catalog (M9-27).
//!
//! The catalog is a pure data description of five deterministic workbook
//! scenarios (quote calculator, loan model, unit converter, inventory roll-up,
//! prompt/form-driven workflow). Native acceptance tests in the `teburu`
//! facade crate build synthetic `.xlsx` workbooks from these cell specs and
//! exercise manifests, typed inputs/outputs, validation diagnostics, and CLI
//! automation. The catalog itself contains no I/O and no hidden state.

/// Content of one synthetic scenario cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScenarioCellContent {
    /// Numeric value.
    Number(f64),
    /// Text value.
    Text(&'static str),
    /// Boolean value.
    Bool(bool),
    /// Formula text (including leading `=`).
    Formula(&'static str),
}

/// One cell in a synthetic scenario workbook.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScenarioCell {
    /// Worksheet name.
    pub sheet: &'static str,
    /// Canonical A1 cell address.
    pub address: &'static str,
    /// Cell value/formula content.
    pub content: ScenarioCellContent,
}

/// Complete description of one end-to-end scenario.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioSpec {
    /// Stable scenario identifier.
    pub id: &'static str,
    /// Human-readable title.
    pub title: &'static str,
    /// Scenario description and expected behavior.
    pub description: &'static str,
    /// Synthetic workbook cells.
    pub cells: &'static [ScenarioCell],
    /// Canonical `teburu.runtime.manifest.v1` JSON manifest.
    pub manifest_json: &'static str,
    /// Canonical `teburu.runtime.inputs.v1` JSON valid input document.
    pub inputs_json: &'static str,
    /// Output binding names expected to be readable after recalculation.
    pub expected_outputs: &'static [&'static str],
    /// Optional CLI built-in workflow name for prompt/form scenarios.
    pub cli_workflow: Option<&'static str>,
}

const QUOTE_CELLS: &[ScenarioCell] = &[
    ScenarioCell {
        sheet: "Sheet1",
        address: "A1",
        content: ScenarioCellContent::Number(2.0),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "A2",
        content: ScenarioCellContent::Number(9.5),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "A3",
        content: ScenarioCellContent::Formula("=A1*A2"),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "A4",
        content: ScenarioCellContent::Number(0.2),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "A5",
        content: ScenarioCellContent::Formula("=A3*(1+A4)"),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "B1",
        content: ScenarioCellContent::Formula("=IF(A5>1000,\"large\",\"standard\")"),
    },
];

const LOAN_CELLS: &[ScenarioCell] = &[
    ScenarioCell {
        sheet: "Loan",
        address: "A1",
        content: ScenarioCellContent::Number(10000.0),
    },
    ScenarioCell {
        sheet: "Loan",
        address: "A2",
        content: ScenarioCellContent::Number(0.06),
    },
    ScenarioCell {
        sheet: "Loan",
        address: "A3",
        content: ScenarioCellContent::Number(5.0),
    },
    ScenarioCell {
        sheet: "Loan",
        address: "B1",
        content: ScenarioCellContent::Formula("=A2/12"),
    },
    ScenarioCell {
        sheet: "Loan",
        address: "B2",
        content: ScenarioCellContent::Formula("=A3*12"),
    },
    ScenarioCell {
        sheet: "Loan",
        address: "B3",
        content: ScenarioCellContent::Formula("=-PMT(B1,B2,A1)"),
    },
    ScenarioCell {
        sheet: "Loan",
        address: "B4",
        content: ScenarioCellContent::Formula("=B3*B2"),
    },
];

const UNIT_CELLS: &[ScenarioCell] = &[
    ScenarioCell {
        sheet: "Convert",
        address: "A1",
        content: ScenarioCellContent::Number(10.0),
    },
    ScenarioCell {
        sheet: "Convert",
        address: "A2",
        content: ScenarioCellContent::Number(2.54),
    },
    ScenarioCell {
        sheet: "Convert",
        address: "A3",
        content: ScenarioCellContent::Text("in"),
    },
    ScenarioCell {
        sheet: "Convert",
        address: "A4",
        content: ScenarioCellContent::Text("cm"),
    },
    ScenarioCell {
        sheet: "Convert",
        address: "B1",
        content: ScenarioCellContent::Formula("=A1*A2"),
    },
    ScenarioCell {
        sheet: "Convert",
        address: "B2",
        content: ScenarioCellContent::Formula("=A3&\"->\"&A4"),
    },
];

const INVENTORY_CELLS: &[ScenarioCell] = &[
    ScenarioCell {
        sheet: "Inventory",
        address: "A1",
        content: ScenarioCellContent::Text("Item"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "B1",
        content: ScenarioCellContent::Text("Qty"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "C1",
        content: ScenarioCellContent::Text("Price"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "D1",
        content: ScenarioCellContent::Text("Value"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "A2",
        content: ScenarioCellContent::Text("Widget"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "B2",
        content: ScenarioCellContent::Number(4.0),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "C2",
        content: ScenarioCellContent::Number(2.5),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "D2",
        content: ScenarioCellContent::Formula("=B2*C2"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "A3",
        content: ScenarioCellContent::Text("Gadget"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "B3",
        content: ScenarioCellContent::Number(3.0),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "C3",
        content: ScenarioCellContent::Number(5.0),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "D3",
        content: ScenarioCellContent::Formula("=B3*C3"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "B4",
        content: ScenarioCellContent::Formula("=SUM(B2:B3)"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "D4",
        content: ScenarioCellContent::Formula("=SUM(D2:D3)"),
    },
    ScenarioCell {
        sheet: "Inventory",
        address: "A5",
        content: ScenarioCellContent::Formula("=COUNTIF(D2:D3,\">10\")"),
    },
];

const PROMPT_FORM_CELLS: &[ScenarioCell] = &[
    ScenarioCell {
        sheet: "Sheet1",
        address: "A1",
        content: ScenarioCellContent::Number(2.0),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "B1",
        content: ScenarioCellContent::Formula("=A1*10"),
    },
    ScenarioCell {
        sheet: "Sheet1",
        address: "B2",
        content: ScenarioCellContent::Formula("=A1+5"),
    },
];

const SCENARIOS: &[ScenarioSpec] = &[
    ScenarioSpec {
        id: "quote-calculator",
        title: "Quote calculator",
        description: "Cell/range inputs feed subtotal/total/tier formulas; broken variants exercise binding and formula diagnostics.",
        cells: QUOTE_CELLS,
        manifest_json: r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"quantity","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"order quantity"},{"name":"price","target":{"kind":"cell","sheet":"Sheet1","cell":"A2"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"unit price"}],"outputs":[{"name":"subtotal","target":{"kind":"cell","sheet":"Sheet1","cell":"A3"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"subtotal"},{"name":"total","target":{"kind":"cell","sheet":"Sheet1","cell":"A5"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"total with tax"},{"name":"tier","target":{"kind":"cell","sheet":"Sheet1","cell":"B1"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"tier label"}]}"#,
        inputs_json: r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"quantity":{"kind":"number","value":10.0},"price":{"kind":"number","value":50.0}},"cells":[]}"#,
        expected_outputs: &["subtotal", "total", "tier"],
        cli_workflow: None,
    },
    ScenarioSpec {
        id: "loan-model",
        title: "Loan model",
        description: "Loan amount/rate/years inputs drive PMT payment and total-paid outputs on a second sheet.",
        cells: LOAN_CELLS,
        manifest_json: r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"principal","target":{"kind":"cell","sheet":"Loan","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"loan principal"},{"name":"annual_rate","target":{"kind":"cell","sheet":"Loan","cell":"A2"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"annual interest rate"},{"name":"years","target":{"kind":"cell","sheet":"Loan","cell":"A3"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":1.0,"max":50.0,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"loan term years"}],"outputs":[{"name":"payment","target":{"kind":"cell","sheet":"Loan","cell":"B3"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"monthly payment"},{"name":"total_paid","target":{"kind":"cell","sheet":"Loan","cell":"B4"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"total paid"}]}"#,
        inputs_json: r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"principal":{"kind":"number","value":20000.0},"annual_rate":{"kind":"number","value":0.05},"years":{"kind":"number","value":4.0}},"cells":[]}"#,
        expected_outputs: &["payment", "total_paid"],
        cli_workflow: None,
    },
    ScenarioSpec {
        id: "unit-converter",
        title: "Unit converter",
        description: "Numeric input value and conversion factor produce a converted number and a text label.",
        cells: UNIT_CELLS,
        manifest_json: r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"value","target":{"kind":"cell","sheet":"Convert","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"input value"},{"name":"factor","target":{"kind":"cell","sheet":"Convert","cell":"A2"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"conversion factor"},{"name":"from_unit","target":{"kind":"cell","sheet":"Convert","cell":"A3"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":1,"max_length":8,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"source unit"},{"name":"to_unit","target":{"kind":"cell","sheet":"Convert","cell":"A4"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":1,"max_length":8,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"target unit"}],"outputs":[{"name":"converted","target":{"kind":"cell","sheet":"Convert","cell":"B1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"converted value"},{"name":"label","target":{"kind":"cell","sheet":"Convert","cell":"B2"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"unit label"}]}"#,
        inputs_json: r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"value":{"kind":"number","value":5.0},"factor":{"kind":"number","value":2.54},"from_unit":{"kind":"text","value":"in"},"to_unit":{"kind":"text","value":"cm"}},"cells":[]}"#,
        expected_outputs: &["converted", "label"],
        cli_workflow: None,
    },
    ScenarioSpec {
        id: "inventory-rollup",
        title: "Inventory roll-up",
        description: "Range inputs for quantities/prices feed row values and SUM/COUNTIF roll-ups.",
        cells: INVENTORY_CELLS,
        manifest_json: r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"quantities","target":{"kind":"range","sheet":"Inventory","range":"B2:B3"},"value_type":{"kind":"matrix","element":{"kind":"integer"}},"shape":{"kind":"matrix","rows":2,"cols":1},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"item quantities"},{"name":"prices","target":{"kind":"range","sheet":"Inventory","range":"C2:C3"},"value_type":{"kind":"matrix","element":{"kind":"number"}},"shape":{"kind":"matrix","rows":2,"cols":1},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"item prices"}],"outputs":[{"name":"total_qty","target":{"kind":"cell","sheet":"Inventory","cell":"B4"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"total quantity"},{"name":"total_value","target":{"kind":"cell","sheet":"Inventory","cell":"D4"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"total inventory value"},{"name":"high_value_rows","target":{"kind":"cell","sheet":"Inventory","cell":"A5"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"rows with value > 10"}]}"#,
        inputs_json: r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"quantities":{"kind":"matrix","rows":2,"cols":1,"values":[{"kind":"integer","value":6},{"kind":"integer","value":2}]},"prices":{"kind":"matrix","rows":2,"cols":1,"values":[{"kind":"number","value":3.0},{"kind":"number","value":4.0}]}},"cells":[]}"#,
        expected_outputs: &["total_qty", "total_value", "high_value_rows"],
        cli_workflow: None,
    },
    ScenarioSpec {
        id: "prompt-form-workflow",
        title: "Prompt/form-driven workflow",
        description: "Declared prompt/form/workflow/host/file inputs plus cell inputs drive a suspend/resume workflow that emits messages and returns named outputs.",
        cells: PROMPT_FORM_CELLS,
        manifest_json: r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"base","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":0.0,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"base quantity"},{"name":"prompt_customer","target":{"kind":"prompt_field","name":"customer","title":null,"message":null},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":1,"max_length":64,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"declared prompt input"},{"name":"form_priority","target":{"kind":"form_field","form":"details","field":"priority"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":["low","normal","high"]},"default":null,"overwrite":"reject_formulas","description":"declared form field"},{"name":"workflow_multiplier","target":{"kind":"workflow_argument","workflow":"order","parameter":"multiplier","position":null},"value_type":{"kind":"integer"},"shape":{"kind":"scalar"},"constraints":{"min":1.0,"max":100.0,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"workflow argument"},{"name":"macro_note","target":{"kind":"procedure_argument","procedure":"Module1.Process","parameter":"note","position":null},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"procedure argument"},{"name":"confirm","target":{"kind":"message_response","name":"confirm_order","title":null},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":["yes","no"]},"default":null,"overwrite":"reject_formulas","description":"message-button response"},{"name":"region","target":{"kind":"host_input","name":"region","capability":"environment"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"host-provided input"},{"name":"attachment","target":{"kind":"file_input","name":"attachment","media_types":["text/plain"],"max_bytes":1024},"value_type":{"kind":"any"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":"file/blob input"}],"outputs":[{"name":"computed","target":{"kind":"cell","sheet":"Sheet1","cell":"B1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"cell output"},{"name":"flow_result","target":{"kind":"workflow_return","workflow":"order"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"workflow return value"},{"name":"completed_message","target":{"kind":"message_event","name":"order_done"},"value_type":{"kind":"text"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":"message output"}]}"#,
        inputs_json: r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"base":{"kind":"number","value":3.0},"prompt_customer":{"kind":"text","value":"Ada"},"form_priority":{"kind":"text","value":"high"},"workflow_multiplier":{"kind":"integer","value":2},"macro_note":{"kind":"text","value":"hello"},"confirm":{"kind":"text","value":"yes"},"region":{"kind":"text","value":"eu"}},"cells":[]}"#,
        expected_outputs: &["computed", "flow_result", "completed_message"],
        cli_workflow: Some("prompt"),
    },
];

/// Returns all synthetic scenario specifications in deterministic order.
#[must_use]
pub const fn scenarios() -> &'static [ScenarioSpec] {
    SCENARIOS
}

/// Looks up a scenario by stable identifier.
#[must_use]
pub fn scenario(id: &str) -> Option<&'static ScenarioSpec> {
    SCENARIOS.iter().find(|scenario| scenario.id == id)
}
