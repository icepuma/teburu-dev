//! The total size of all macro values is limited.

use super::*;

const CODE: &str = "vba.runtime.memory_limit_exceeded";
const MIB: usize = 1024 * 1024;

fn outcome(source: &str) -> Result<Value, String> {
    let mut interpreter = Interpreter::new(program(source));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    interpreter
        .run("F", &[])
        .map_err(|error| error.code().to_string())
}

#[test]
fn many_large_values_stop_the_macro() {
    let text = format!("s = String({}, \"x\")\n", 15 * MIB);
    for body in [
        "Dim c As New Collection, i, s\n@For i = 1 To 40\nc.Add s\nNext\n",
        "Dim a(1 To 40), i, s\n@For i = 1 To 40\na(i) = s\nNext\n",
        "Dim d, i, s\nSet d = CreateObject(\"Scripting.Dictionary\")\n@For i = 1 To 40\nd.Add CStr(i), s\nNext\n",
        "Dim c As New Collection, i, s, a\n@a = Array(s, s, s, s)\nFor i = 1 To 10\nc.Add a\nNext\n",
        "Dim c As New Collection, i\nFor i = 1 To 40\nReDim a(1 To 900000)\nc.Add a\nNext\n",
        "Dim c As New Collection, i, s\nOn Error Resume Next\n@For i = 1 To 40\nc.Add s\nNext\n",
    ] {
        let source = format!("Function F()\n{}End Function\n", body.replace('@', &text));
        assert_eq!(outcome(&source), Err(CODE.to_string()), "{body}");
    }
    // Variables of callers count too.
    let nested = format!(
        "Function G(ByVal s, n)\nIf n > 0 Then G = G(s, n - 1)\nEnd Function\n\
         Function F()\nDim s\n{text}F = G(s, 40)\nEnd Function\n"
    );
    assert_eq!(outcome(&nested), Err(CODE.to_string()));
}

#[test]
fn released_and_shared_values_do_not_count() {
    let text = format!("s = String({}, \"x\")\n", 15 * MIB);
    let replaced =
        format!("Function F()\nDim i, s\nFor i = 1 To 20\n{text}Next\nF = 1\nEnd Function\n");
    assert_eq!(num(&outcome(&replaced).unwrap()), 1.0);
    let by_ref = "Function G(ByRef a, n)\nIf n > 0 Then G a, n - 1\nG = 1\nEnd Function\n\
        Function F()\nDim a, b, i\nReDim a(1 To 900000)\nFor i = 1 To 4\nb = a\nNext\nF = G(a, 14)\nEnd Function\n";
    assert_eq!(num(&outcome(by_ref).unwrap()), 1.0);
    let loops = "Function F()\nDim a, x, i\nReDim a(1 To 900000)\nFor i = 1 To 14\nFor Each x In a\nExit For\nNext\nNext\nF = 1\nEnd Function\n";
    assert_eq!(num(&outcome(loops).unwrap()), 1.0);
}

#[test]
fn nested_types_stop_before_they_fill_the_memory() {
    let mut types = "Type T0\nx As Long\nEnd Type\n".to_string();
    for level in 1..=9 {
        types += &format!("Type T{level}\n");
        for field in 0..10 {
            types += &format!("f{field} As T{}\n", level - 1);
        }
        types += "End Type\n";
    }
    let local = format!("{types}Function F()\nDim a As T9\nF = 1\nEnd Function\n");
    assert_eq!(outcome(&local), Err(CODE.to_string()));
    let global = format!("{types}Dim a As T9\nFunction F()\nF = 1\nEnd Function\n");
    assert_eq!(outcome(&global), Err(CODE.to_string()));
    let small = local.replace("As T9", "As T3");
    assert_eq!(num(&outcome(&small).unwrap()), 1.0);
}
