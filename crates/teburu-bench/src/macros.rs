use super::{
    ExecutionLimits, FixtureModule, FormulaFixture, Interpreter, Limits, Package, ParserLimits,
    PendingInteractionKind, Prepared, Program, RuntimeWorkbookHost, SandboxHost, SessionOutcome,
    VbaProject, VbaProjectBuilder, VbaSession, VbaValue, WorkbookDocument, vba_benchmark_module,
};

fn vba_project_bytes(quick: bool) -> Result<Vec<u8>, String> {
    let module_count = if quick { 4 } else { 12 };
    let mut modules = Vec::new();
    for index in 0..module_count {
        let source = format!(
            "Attribute VB_Name = \"Module{index}\"\r\nPublic Function Fn{index}(ByVal x As Long) As Long\r\n    Dim i As Long, total As Long\r\n    For i = 1 To 10\r\n        total = total + x + i\r\n    Next i\r\n    Fn{index} = total\r\nEnd Function\r\n"
        );
        modules.push((format!("Module{index}"), source));
    }
    let mut builder = VbaProjectBuilder::new().with_project_name("BenchProject");
    for (name, source) in modules {
        builder = builder.with_module(FixtureModule::standard(name, source));
    }
    builder.build().map_err(|error| error.to_string())
}

pub(super) fn prepare_vba_parse_project(quick: bool) -> Result<Prepared, String> {
    let bytes = vba_project_bytes(quick)?;
    let input_bytes = bytes.len() as u64;
    let bytes = std::sync::Arc::new(bytes);
    Ok(Prepared {
        step: Box::new(move || {
            let project = VbaProject::parse(&bytes).map_err(|error| error.to_string())?;
            Ok(project.modules().len() as u64 ^ (bytes.len() as u64))
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes * 4,
        notes: "CFB/MS-OVBA parse + module decompression".to_owned(),
    })
}

pub(super) fn prepare_vba_compile_program(quick: bool) -> Result<Prepared, String> {
    let bytes = vba_project_bytes(quick)?;
    let project = VbaProject::parse(&bytes).map_err(|error| error.to_string())?;
    let input_bytes = bytes.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let program = Program::from_project(&project, &ParserLimits::default())
                .map_err(|error| error.to_string())?;
            Ok((program.procedure_names().len() as u64) << 32 ^ project.modules().len() as u64 ^ 1)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes * 8,
        notes: "parse occurs in setup; timed step compiles modules into Program".to_owned(),
    })
}

pub(super) fn prepare_vba_call(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let source = vba_benchmark_module(1);
    let program = Program::from_source(&source).map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::new(program);
    Ok(Prepared {
        step: Box::new(move || {
            let value = interpreter
                .run("Add", &[VbaValue::Long(2), VbaValue::Long(3)])
                .map_err(|error| error.to_string())?;
            match value {
                VbaValue::Long(5) => Ok(5),
                other => Err(format!("unexpected Add result {other:?}")),
            }
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 4096,
        notes: "precompiled program; simple procedure call".to_owned(),
    })
}

pub(super) fn prepare_vba_loop(quick: bool) -> Result<Prepared, String> {
    let iterations = if quick { 1200 } else { 12000 };
    let source = vba_benchmark_module(iterations);
    let program = Program::from_source(&source).map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::with_limits(
        program,
        ExecutionLimits {
            max_steps: 100_000_000,
            ..ExecutionLimits::default()
        },
    );
    Ok(Prepared {
        step: Box::new(move || {
            let iterations_i32 = i32::try_from(iterations)
                .map_err(|_| "iteration count does not fit VBA Long".to_owned())?;
            let value = interpreter
                .run("LoopSum", &[VbaValue::Long(iterations_i32)])
                .map_err(|error| error.to_string())?;
            let expected_i64 = i64::from(iterations) * (i64::from(iterations) + 1) / 2;
            let expected = VbaValue::Long(expected_i64 as i32);
            if value != expected {
                return Err(format!("unexpected LoopSum result {value:?}"));
            }
            Ok(u64::from(iterations) ^ 0x55aa)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: iterations as u64 * 16,
        notes: format!("iterations={iterations}; deterministic fuel metering always enabled"),
    })
}

pub(super) fn prepare_vba_range_rw(quick: bool) -> Result<Prepared, String> {
    let iterations = if quick { 30 } else { 300 };
    let source = vba_benchmark_module(iterations);
    let program = Program::from_source(&source).map_err(|error| error.to_string())?;
    let workbook = FormulaFixture::new()
        .with_number("A1", 0.0)
        .map_err(|error| error.to_string())?
        .build_workbook()
        .map_err(|error| error.to_string())?;
    let package = Package::from_parts(Vec::new(), None).map_err(|error| error.to_string())?;
    let document = WorkbookDocument::new(package, workbook, Limits::default())
        .map_err(|error| error.to_string())?;
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits {
            max_steps: 100_000_000,
            ..ExecutionLimits::default()
        },
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter.set_workbook_host(Box::new(RuntimeWorkbookHost::new(document)));
    Ok(Prepared {
        step: Box::new(move || {
            interpreter
                .run("BenchLoop", &[])
                .map_err(|error| error.to_string())?;
            Ok(u64::from(iterations) ^ 0x1234)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 1024 + iterations as u64 * 32,
        notes: format!("iterations={iterations}; Range(\"A1\").Value writes via runtime host"),
    })
}

pub(super) fn prepare_vba_input_resume(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let source = "Public Function AskOnce() As String\r\n    AskOnce = \"got:\" & InputBox(\"value?\")\r\nEnd Function\r\n";
    let program = Program::from_source(source).map_err(|error| error.to_string())?;
    Ok(Prepared {
        step: Box::new(move || {
            let mut host = SandboxHost::new();
            host.defer_inputs = true;
            let mut interpreter =
                Interpreter::with_host(program.clone(), ExecutionLimits::default(), Box::new(host));
            interpreter.enable_object_model();
            let mut session = VbaSession::new(interpreter);
            match session.start("AskOnce", &[]) {
                SessionOutcome::InputRequired { pending, .. } => {
                    let id = match &pending.kind {
                        PendingInteractionKind::Input(_) => pending.id.clone(),
                        _ => return Err("unexpected pending interaction kind".to_owned()),
                    };
                    match session
                        .provide_input(&id, "x")
                        .map_err(|error| error.to_string())?
                    {
                        SessionOutcome::Completed(report) => match report.result {
                            Some(VbaValue::String(text)) if text == "got:x" => Ok(1),
                            other => Err(format!("unexpected resume result {other:?}")),
                        },
                        other => Err(format!("unexpected post-resume outcome {other:?}")),
                    }
                }
                other => Err(format!("expected InputRequired, got {other:?}")),
            }
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 8192,
        notes: "one InputBox suspension + resume; fresh session per iteration".to_owned(),
    })
}
