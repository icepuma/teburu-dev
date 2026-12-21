//! Nested expressions, calls and values stop with a typed error before the
//! native stack ends.

use super::*;

/// Optimized builds must work with 1 MiB, the default WebAssembly stack.
/// Unoptimized frames are about five times as large.
const STACK_BYTES: usize = if cfg!(debug_assertions) { 8 } else { 1 } * 1024 * 1024;

fn on_small_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(work)
        .expect("spawn")
        .join()
        .expect("no panic")
}

/// Runs `F` and returns the error code and the recursion depth `n`.
fn recurse(source: String) -> (String, f64) {
    on_small_stack(move || {
        let source =
            format!("Public n As Long\nFunction Depth()\nDepth = n\nEnd Function\n{source}");
        let mut interpreter = Interpreter::new(program(&source));
        let error = interpreter.run("F", &[]).expect_err("limit");
        let code = match error {
            RuntimeError::CallDepthExceeded { .. } => "call_depth".to_string(),
            RuntimeError::Unsupported { code, .. } => code.to_string(),
            other => panic!("unexpected error {other}"),
        };
        (code, num(&interpreter.run("Depth", &[]).expect("depth")))
    })
}

const STACK_CODE: &str = "vba.runtime.stack_depth_exceeded";

#[test]
fn plain_recursion_reaches_the_call_depth_limit() {
    let (code, depth) = recurse(
        "Function F(Optional k)\nOn Error Resume Next\nn = n + 1\nF = F(1)\nEnd Function\n".into(),
    );
    assert_eq!((code.as_str(), depth), ("call_depth", 256.0));
    let (code, depth) =
        recurse("Function F()\nS 1\nEnd Function\nSub S(k)\nn = n + 1\nS k + 1\nEnd Sub\n".into());
    assert_eq!((code.as_str(), depth), ("call_depth", 255.0));
}

#[test]
fn nested_recursion_is_a_typed_uncatchable_error() {
    for (open, close) in [
        ("1 + (", ")"),
        ("Abs(", ")"),
        ("G(", ")"),
        ("Array(", ")"),
        ("a(", ")"),
        ("-", ""),
        ("True AndAlso (", ")"),
        ("Module1.G(", ")"),
    ] {
        let source = format!(
            "Function G(k)\nOn Error Resume Next\nDim a(9)\nn = n + 1\nG = {}G(k + 1){}\nEnd Function\nFunction F()\nOn Error Resume Next\nF = G(1)\nEnd Function\n",
            open.repeat(100),
            close.repeat(100)
        );
        let (code, depth) = recurse(source);
        assert_eq!(code, STACK_CODE, "{open}");
        assert!(depth < 256.0, "{open}: {depth}");
    }
    let (code, _) = recurse(format!(
        "Function F()\nn = n + 1\nF = F(){}\nEnd Function\n",
        "(1)".repeat(1000)
    ));
    assert_eq!(code, STACK_CODE);
}

#[test]
fn recursion_through_other_routes_is_bounded() {
    for body in [
        "Dim a(9)\na(F()) = 1",
        "For i = 1 To F()\nNext",
        "Open F() For Input As #1",
        "Err.Raise F()",
        "Dim a()\nReDim a(F())",
        "F = 2 * F() + 1",
    ] {
        let (code, depth) = recurse(format!("Function F()\nn = n + 1\n{body}\nEnd Function\n"));
        assert!(code == "call_depth" || code == STACK_CODE, "{body}: {code}");
        assert!(depth >= 150.0, "{body}: {depth}");
    }
}

#[test]
fn recursion_through_classes_is_bounded() {
    for (body, minimum) in [
        ("Public Function P(k)\nP = o.P(k + 1)\nEnd Function\n", 200),
        (
            "Public Function P(k)\nP = CallByName(o, \"P\", 1, k + 1)\nEnd Function\n",
            200,
        ),
        (
            "Public Function P(k)\nWith o\n.P k + 1\nEnd With\nEnd Function\n",
            250,
        ),
        (
            "Public Function P(k)\nDim x\nSet x = New C\nx.P 1\nEnd Function\n",
            250,
        ),
    ] {
        let body = body.to_string();
        let (steps, error) = on_small_stack(move || {
            let main = "Public n As Long\nPublic o As C\nFunction F()\nSet o = New C\nF = o.P(1)\nEnd Function\n";
            let body = body.replace("P(k)\n", "P(k)\nn = n + 1\n");
            let mut interpreter = Interpreter::new(Program::from_parsed(vec![
                teburu_vba::ParsedModule {
                    name: "Module1".to_string(),
                    kind: ModuleKind::Standard,
                    module: parse_module(&format!("{main}Function D()\nD = n\nEnd Function\n"))
                        .expect("main"),
                },
                teburu_vba::ParsedModule {
                    name: "C".to_string(),
                    kind: ModuleKind::Class,
                    module: parse_module(&body).expect("class"),
                },
            ]));
            let error = interpreter.run("F", &[]).expect_err("limit").to_string();
            (num(&interpreter.run("D", &[]).expect("depth")), error)
        });
        assert!(error.contains("depth_exceeded"), "{error}");
        assert!(steps >= f64::from(minimum), "{steps}: {error}");
    }
}

#[test]
fn parser_limits_prefix_and_chain_nesting() {
    for expression in [
        format!("{}1", "Not ".repeat(100_000)),
        format!("{}1", "-".repeat(100_000)),
        format!("1{}", "^1".repeat(100_000)),
        format!("1{}", "+1".repeat(100_000)),
        format!("a{}", ".b".repeat(100_000)),
        format!("{}a", "TypeOf ".repeat(100_000)),
        format!("{}1", "(".repeat(100_000)),
    ] {
        let code = on_small_stack(move || {
            Program::from_source(&format!("Function F()\nF = {expression}\nEnd Function\n"))
                .expect_err("limit")
                .kind
                .code()
        });
        assert_eq!(code, "vba.parse.nesting_too_deep");
    }
}

#[test]
fn long_operator_chains_still_run() {
    let value = on_small_stack(|| {
        let source = format!("Function F()\nF = 1{}\nEnd Function\n", " + 1".repeat(1000));
        num(&run(&source, "F", &[]))
    });
    assert_eq!(value, 1001.0);
    let value = on_small_stack(|| {
        let source = format!(
            "Function F()\nF = {}1{}\nEnd Function\n",
            "(".repeat(120),
            ")".repeat(120)
        );
        num(&run(&source, "F", &[]))
    });
    assert_eq!(value, 1.0);
}

#[test]
fn array_nesting_is_limited_and_cycles_cannot_form() {
    let error = on_small_stack(|| {
        run_err(
            "Function F()\nOn Error Resume Next\nDim a, i\nFor i = 1 To 400000\na = Array(a)\nNext\nEnd Function\n",
            "F",
            &[],
        )
        .to_string()
    });
    assert!(
        error.contains("vba.runtime.value_depth_exceeded"),
        "{error}"
    );

    // The second start takes a snapshot of the static variable.
    let source = "Function F()\nStatic a\na = Array(1, 2)\na(0) = a\nF = a(0)(0)\nEnd Function\n";
    let mut session = teburu_vba::VbaSession::new(Interpreter::new(program(source)));
    for _ in 0..2 {
        let teburu_vba::SessionOutcome::Completed(report) = session.start("F", &[]) else {
            panic!("the session must complete")
        };
        assert_eq!(report.result.as_ref().map(num), Some(1.0));
    }
}
