//! Generates deterministic synthetic fixture bytes for WASM/Node smoke tests.
//!
//! Run with: `cargo run -p teburu-wasm --example gen_fixtures --locked`
//! (native target; does not require the wasm toolchain).

use std::fs;
use std::path::PathBuf;

use teburu::runtime::manifest_to_json;
use teburu::teburu_core::value::CellValue;
use teburu::teburu_ooxml::fixtures::{DefinedNameFixture, WorkbookFixtureBuilder};
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, OutputBinding,
};
use teburu::teburu_vba::{FixtureModule, FixtureProtection, VbaProjectBuilder};

fn out_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = out_dir();
    fs::create_dir_all(&dir)?;

    // quote.xlsx: inputs A1/A2, formula outputs A3/A4, error cell C1.
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    {
        let sheet = builder.sheet_mut(0).ok_or("default sheet")?;
        sheet.set_value("A1", CellValue::number(2.0)?)?;
        sheet.set_value("A2", CellValue::number(9.5)?)?;
        sheet.set_formula("A3", "=A1*A2")?;
        sheet.set_formula("A4", "=IF(A3>100,\"high\",\"low\")")?;
        sheet.set_formula("B1", "=A3+A1")?;
        sheet.set_formula("C1", "=1/0")?;
    }
    builder.add_defined_name(DefinedNameFixture::workbook("Quantity", "=Sheet1!$A$1"));
    builder.enable_styles();
    builder.add_opaque_part(
        "customXml/opaque.bin",
        "application/octet-stream",
        vec![0, 1, 2, 3, 255],
    );
    let quote = builder.build()?;
    fs::write(dir.join("quote.xlsx"), &quote)?;

    // kernels.xlsx: representative new math/linear-algebra/text/ETS formulas
    // for native <-> WASM parity goldens (separate from quote.xlsx so existing
    // quote goldens stay stable).
    let kernel_formulas: [(&str, &str); 13] = [
        ("A1", "=ACOT(0.5)"),
        ("A2", "=COT(1)"),
        ("A3", "=SEC(1)"),
        ("A4", "=CSC(1)"),
        ("A5", "=MDETERM({1,2;3,4})"),
        ("A6", "=INDEX(MMULT({1,2;3,4},{2,0;0,3}),2,1)"),
        ("A7", "=INDEX(MINVERSE({2,1;1,4}),1,1)"),
        ("A8", "=SUMSQ(3,4)"),
        ("A9", "=PERCENTOF({1,2},{1,2,3,4})"),
        ("A10", "=BAHTTEXT(1234.56)"),
        ("A11", "=FORECAST.ETS(6,{2,4,6,8,10},{1,2,3,4,5},0)"),
        ("A12", "=FORECAST.ETS.STAT({2,4,6,8,10},{1,2,3,4,5},1,0)"),
        ("A13", "=TEXT(DATE(2026,12,15),\"dddd, mmmm d, yyyy\")"),
    ];
    let mut kernel_builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    {
        let sheet = kernel_builder.sheet_mut(0).ok_or("default sheet")?;
        for (cell, formula) in kernel_formulas {
            sheet.set_formula(cell, formula)?;
        }
    }
    fs::write(dir.join("kernels.xlsx"), kernel_builder.build()?)?;

    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1")?,
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "price",
            BindingTarget::cell("Sheet1", "A2")?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "A3")?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "label",
            BindingTarget::cell("Sheet1", "A4")?,
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "broken",
            BindingTarget::cell("Sheet1", "C1")?,
            BindingType::Any,
        ));
    fs::write(
        dir.join("quote-manifest.json"),
        manifest_to_json(&manifest)?,
    )?;

    // macro.xlsm: synthetic VBA project embedded in a macro-enabled package.
    let module = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Option Explicit\r\n",
        "Public Function Add(ByVal a As Long, ByVal b As Long) As Long\r\n",
        "    Add = a + b\r\n",
        "End Function\r\n",
        "Public Function Ask() As String\r\n",
        "    Dim n As String\r\n",
        "    n = InputBox(\"Name?\", \"Prompt\", \"Ada\")\r\n",
        "    Ask = \"Hello \" & n\r\n",
        "End Function\r\n",
        "Public Function UseEnv() As String\r\n",
        "    UseEnv = Environ(\"MODE\")\r\n",
        "End Function\r\n",
        "Public Sub WriteFile()\r\n",
        "    Dim f As Integer\r\n",
        "    f = FreeFile\r\n",
        "    Open \"sandbox\\out.txt\" For Output As #f\r\n",
        "    Print #f, \"hello\"\r\n",
        "    Close #f\r\n",
        "End Sub\r\n",
        "Public Function Ping() As Long\r\n",
        "    Ping = MsgBox(\"Continue?\", 4, \"Confirm\")\r\n",
        "End Function\r\n",
        "Public Function DoHttp() As String\r\n",
        "    Dim x As Object\r\n",
        "    Set x = CreateObject(\"MSXML2.XMLHTTP\")\r\n",
        "    x.Open \"GET\", \"https://example.com/data\", False\r\n",
        "    x.Send\r\n",
        "    DoHttp = CStr(x.Status) & \":\" & x.ResponseText\r\n",
        "End Function\r\n",
    );
    let vba_bytes = VbaProjectBuilder::new()
        .with_project_name("Fixtures")
        .with_module(FixtureModule::standard("Module1", module))
        .build()?;
    let mut macro_builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    {
        let sheet = macro_builder.sheet_mut(0).ok_or("default sheet")?;
        sheet.set_value("A1", CellValue::number(1.0)?)?;
    }
    macro_builder.set_vba_project(vba_bytes.clone());
    let macro_xlsm = macro_builder.build()?;
    fs::write(dir.join("macro.xlsm"), &macro_xlsm)?;
    fs::write(dir.join("macro-vba.bin"), &vba_bytes)?;

    // A macro workbook with a synthetic textual UserForm for form flows.
    let form_module = FixtureModule::form(
        "Form1",
        "Attribute VB_Name = \"Form1\"\r\nOption Explicit\r\n",
    )
    .with_designer(concat!(
        "VERSION 5.00\r\n",
        "Begin {G} Form1\r\n",
        "   Caption = \"Details\"\r\n",
        "   Description = \"Enter details\"\r\n",
        "   Begin {G} TextBox\r\n",
        "      Name = \"Name\"\r\n",
        "      Caption = \"Name\"\r\n",
        "   End\r\n",
        "End\r\n",
    ));
    let form_vba = VbaProjectBuilder::new()
        .with_project_name("Forms")
        .with_module(form_module)
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function AskForm() As String\r\n",
                "    Form1.Show\r\n",
                "    AskForm = Form1.Name\r\n",
                "End Function\r\n",
            ),
        ))
        .build()?;
    fs::write(dir.join("form-vba.bin"), &form_vba)?;
    let mut form_builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    form_builder.set_vba_project(form_vba);
    fs::write(dir.join("form-macro.xlsm"), form_builder.build()?)?;

    // Protected project fixture (MS-OVBA password hash verification).
    let protected_vba = VbaProjectBuilder::new()
        .with_project_name("Protected")
        .with_protection(FixtureProtection::Locked)
        .with_password("secret")
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Greet() As String\r\n",
                "    Greet = \"protected-ok\"\r\n",
                "End Function\r\n",
            ),
        ))
        .build()?;
    fs::write(dir.join("protected-vba.bin"), protected_vba)?;

    println!("fixtures written to {}", dir.display());
    Ok(())
}
