use super::{
    BindingManifest, BindingTarget, BindingType, CellValue, FormulaFixture, InputBinding,
    InputValue, OutputBinding, Prepared, Runtime,
};

pub(super) fn prepare_runtime_input_loop(quick: bool) -> Result<Prepared, String> {
    let (bytes, manifest, _) = runtime_fixture(quick)?;
    let mut runtime = Runtime::from_xlsx(&bytes, manifest).map_err(|error| error.to_string())?;
    let input_bytes = bytes.len() as u64;
    let chain = if quick { 24 } else { 120 } as u64;
    let mut tick = 0u64;
    runtime
        .set_input("in", InputValue::Number(1.0))
        .map_err(|error| error.to_string())?;
    runtime.recalculate().map_err(|error| error.to_string())?;
    Ok(Prepared {
        step: Box::new(move || {
            tick = tick.wrapping_add(1);
            let value = InputValue::Number((tick % 1000 + 1) as f64);
            runtime
                .set_input("in", value.clone())
                .map_err(|error| error.to_string())?;
            runtime.recalculate().map_err(|error| error.to_string())?;
            let output = runtime
                .read_output("out")
                .map_err(|error| error.to_string())?;
            if !matches!(output, teburu::teburu_runtime::OutputValue::Number(n) if n.is_finite()) {
                return Err("runtime output is not a finite number".to_owned());
            }
            Ok(1)
        }),
        input_bytes,
        output_bytes: 8,
        memory_proxy_bytes: chain * 96,
        notes: format!("dependency chain length={chain}; warm session; recalc per input"),
    })
}

pub(super) fn prepare_runtime_reset_loop(quick: bool) -> Result<Prepared, String> {
    let (bytes, manifest, _) = runtime_fixture(quick)?;
    let mut runtime = Runtime::from_xlsx(&bytes, manifest).map_err(|error| error.to_string())?;
    let input_bytes = bytes.len() as u64;
    let chain = if quick { 24 } else { 120 } as u64;
    let mut tick = 0u64;
    Ok(Prepared {
        step: Box::new(move || {
            tick = tick.wrapping_add(1);
            runtime
                .set_input("in", InputValue::Number((tick % 1000 + 1) as f64))
                .map_err(|error| error.to_string())?;
            runtime.recalculate().map_err(|error| error.to_string())?;
            let _ = runtime
                .read_output("out")
                .map_err(|error| error.to_string())?;
            runtime.reset();
            Ok(1)
        }),
        input_bytes,
        output_bytes: 8,
        memory_proxy_bytes: chain * 96,
        notes: format!("dependency chain length={chain}; reset each iteration"),
    })
}

pub(super) fn prepare_runtime_many_sessions(quick: bool) -> Result<Prepared, String> {
    let (bytes, manifest, _) = runtime_fixture(quick)?;
    let sessions = if quick { 4 } else { 24 } as u64;
    let input_bytes = bytes.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let mut total = 0u64;
            for index in 0..sessions {
                let mut runtime = Runtime::from_xlsx(&bytes, manifest.clone())
                    .map_err(|error| error.to_string())?;
                runtime
                    .set_input("in", InputValue::Number((index + 1) as f64))
                    .map_err(|error| error.to_string())?;
                runtime.recalculate().map_err(|error| error.to_string())?;
                let output = runtime
                    .read_output("out")
                    .map_err(|error| error.to_string())?;
                if matches!(output, teburu::teburu_runtime::OutputValue::Number(_)) {
                    total += 1;
                }
            }
            Ok((total << 32) ^ sessions ^ 8)
        }),
        input_bytes,
        output_bytes: 8,
        memory_proxy_bytes: sessions * 4096,
        notes: format!("sessions={sessions}; each session created from .xlsx bytes"),
    })
}

fn runtime_fixture(quick: bool) -> Result<(Vec<u8>, BindingManifest, &'static str), String> {
    let chain_len = if quick { 24 } else { 120 };
    let mut fixture = FormulaFixture::new()
        .with_number("A1", 1.0)
        .map_err(|error| error.to_string())?;
    fixture
        .set_formula("B1", "=A1*2")
        .map_err(|error| error.to_string())?;
    for row in 2..=chain_len {
        fixture
            .set_formula(&format!("B{row}"), format!("=B{}+1", row - 1))
            .map_err(|error| error.to_string())?;
    }
    let _ = fixture
        .build_workbook()
        .map_err(|error| error.to_string())?;
    // Build xlsx bytes from the same semantic fixture for Runtime::from_xlsx.
    let mut builder = teburu_testkit::WorkbookFixtureBuilder::new(
        teburu_testkit::OoxmlWorkbookKind::Xlsx,
        teburu_testkit::NamespaceFlavor::Transitional,
    );
    {
        let sheet = builder
            .sheet_mut(0)
            .ok_or_else(|| "fixture sheet missing".to_owned())?;
        sheet
            .set_value(
                "A1",
                CellValue::number(1.0).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
        sheet
            .set_formula("B1", "=A1*2")
            .map_err(|error| error.to_string())?;
        for row in 2..=chain_len {
            sheet
                .set_formula(&format!("B{row}"), format!("=B{}+1", row - 1))
                .map_err(|error| error.to_string())?;
        }
    }
    let bytes = builder.build().map_err(|error| error.to_string())?;
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "in",
            BindingTarget::cell("Sheet1", "A1").map_err(|error| error.to_string())?,
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "out",
            BindingTarget::cell("Sheet1", &format!("B{chain_len}"))
                .map_err(|error| error.to_string())?,
            BindingType::Number,
        ));
    Ok((bytes, manifest, "Sheet1"))
}
