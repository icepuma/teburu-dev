//! Arrays and UDTs copy on `Let`, `ByVal` and container stores. `ByRef` aliases.

use super::*;

fn long(source: &str) -> f64 {
    num(&run(source, "F", &[]))
}

#[test]
fn array_assignment_copies() {
    let copied =
        "Function F()\nDim a, b\na = Array(1, 2)\nb = a\nb(0) = 99\nF = a(0)\nEnd Function\n";
    assert_eq!(long(copied), 1.0);
    let typed = "Function F()\nDim a(1 To 2) As Long, v\na(1) = 1\nv = a\nv(1) = 99\nF = a(1)\nEnd Function\n";
    assert_eq!(long(typed), 1.0);
    let nested = "Function F()\nDim a, b\na = Array(Array(1))\nb = a\nb(0) = Array(99)\na(0) = Array(1)\nDim c, d\nc = Array(5)\nd = Array(c)\nc(0) = 99\nF = d(0)(0) + a(0)(0)\nEnd Function\n";
    assert_eq!(long(nested), 6.0);
    let element =
        "Function F()\nDim a, b(1)\na = Array(1)\nb(0) = a\na(0) = 99\nF = b(0)(0)\nEnd Function\n";
    assert_eq!(long(element), 1.0);
}

#[test]
fn udt_assignment_copies() {
    let source = "Type T\nx As Long\nv As Variant\nEnd Type\nFunction F()\nDim a As T, b As T\na.x = 1\na.v = Array(1)\nb = a\nb.x = 99\nb.v = Array(99)\nDim q\nq = a.v\nq(0) = 99\nF = a.x * 10 + a.v(0)\nEnd Function\n";
    assert_eq!(long(source), 11.0);
    let array = "Type T\nx As Long\nEnd Type\nFunction F()\nDim a(1) As T, b As T\nb.x = 1\na(0) = b\nb.x = 99\nF = a(0).x\nEnd Function\n";
    assert_eq!(long(array), 1.0);
}

#[test]
fn by_val_copies_and_by_ref_aliases() {
    let body = "Function F()\nDim a\na = Array(1, 2)\nS a\nF = a(0)\nEnd Function\n";
    let by_val = format!("Sub S(ByVal v)\nv(0) = 99\nEnd Sub\n{body}");
    assert_eq!(long(&by_val), 1.0);
    let by_ref = format!("Sub S(ByRef v)\nv(0) = 99\nEnd Sub\n{body}");
    assert_eq!(long(&by_ref), 99.0);
    let parenthesized = by_ref.replace("S a\n", "Call S((a))\n");
    assert_eq!(long(&parenthesized), 1.0);
    let typed = "Sub S(v() As Long)\nv(0) = 99\nEnd Sub\nFunction F()\nDim a(1) As Long\nS a\nF = a(0)\nEnd Function\n";
    assert_eq!(long(typed), 99.0);
    let udt = "Type T\nx As Long\nEnd Type\nSub S(ByRef v As T)\nv.x = 99\nEnd Sub\nFunction F()\nDim a As T\nS a\nF = a.x\nEnd Function\n";
    assert_eq!(long(udt), 99.0);
}

#[test]
fn stored_items_copy() {
    let collection = "Function F()\nDim a(0) As Long, c As New Collection, x\na(0) = 1\nc.Add a\na(0) = 99\nx = c(1)\nx(0) = 98\nF = c(1)(0)\nEnd Function\n";
    assert_eq!(long(collection), 1.0);
    let for_each = "Function F()\nDim a, x\na = Array(Array(1), Array(2))\nFor Each x In a\nx(0) = 99\nNext\nF = a(0)(0)\nEnd Function\n";
    assert_eq!(long(for_each), 1.0);
    let result = "Dim kept\nFunction G()\nG = kept\nEnd Function\nFunction F()\nDim x\nkept = Array(1)\nx = G()\nx(0) = 99\nF = kept(0)\nEnd Function\n";
    assert_eq!(long(result), 1.0);

    let dictionary = "Function F()\nDim d, a, x\nSet d = CreateObject(\"Scripting.Dictionary\")\na = Array(1)\nd.Add \"k\", a\na(0) = 99\nx = d(\"k\")\nx(0) = 98\nF = d(\"k\")(0)\nEnd Function\n";
    let mut interpreter = Interpreter::new(program(dictionary));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    assert_eq!(num(&interpreter.run("F", &[]).expect("dictionary")), 1.0);
}

#[test]
fn host_arguments_stay_unchanged() {
    let array = Value::Array(Rc::new(RefCell::new(teburu_vba::VbaArray::from_elements(
        vec![Value::Long(1)],
        teburu_vba::VbaType::Variant,
    ))));
    let source = "Function F(a)\na(0) = 99\nF = a(0)\nEnd Function\n";
    assert_eq!(num(&run(source, "F", std::slice::from_ref(&array))), 99.0);
    let Value::Array(array) = array else {
        unreachable!("the test creates an array")
    };
    assert_eq!(array.borrow().elements, [Value::Long(1)]);
}

#[test]
fn copies_use_the_step_budget() {
    let steps = |statement: &str| {
        let source = format!(
            "Function F()\nDim a(), b, i\nReDim a(1 To 80000)\nFor i = 1 To 10\n{statement}\nNext\nEnd Function\n"
        );
        let mut interpreter = Interpreter::new(program(&source));
        interpreter.run("F", &[]).expect("run");
        interpreter.steps_used()
    };
    let copied = steps("b = a") - steps("b = 1");
    assert_eq!(copied, 10 * (80_000 / 8 + 1));
}

#[test]
fn doubling_arrays_hit_the_cell_limit() {
    let source = "Function F()\nOn Error Resume Next\nDim a, i\na = Array(1)\nFor i = 1 To 60\na = Array(a, a)\nNext\nF = 1\nEnd Function\n";
    let limits = ExecutionLimits {
        max_array_cells: 1000,
        ..ExecutionLimits::default()
    };
    let error = Interpreter::with_limits(program(source), limits)
        .run("F", &[])
        .expect_err("limit");
    assert!(
        matches!(error, RuntimeError::ArrayLimitExceeded { limit: 1000, .. }),
        "{error}"
    );
}
