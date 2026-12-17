//! Scalar XPath expressions over bounded location paths.
use super::{
    BTreeMap, ExcelError, FunctionContext, FunctionResult, Value, XmlNode, evaluate_xpath,
    parse_xpath, quoted, split_boolean, split_union,
};

// Repeated paths in nested calls can otherwise copy the same subtree many times.
const MAX_RESULT_BYTES: usize = super::MAX_XML_BYTES * super::MAX_XML_DEPTH;

pub(super) fn evaluate(
    ctx: &mut dyn FunctionContext,
    tree: &[&XmlNode],
    expr: &str,
) -> FunctionResult<Vec<Value>> {
    let mut remaining = MAX_RESULT_BYTES;
    expression(ctx, tree, expr, 0, &mut remaining)
}

fn expression(
    ctx: &mut dyn FunctionContext,
    tree: &[&XmlNode],
    expr: &str,
    depth: u8,
    remaining: &mut usize,
) -> FunctionResult<Vec<Value>> {
    if depth > 16 {
        return Err(ExcelError::Value.into());
    }
    let expr = expr.trim();
    if expr.starts_with(['\'', '"']) {
        return Ok(vec![Value::Text(quoted(expr)?)]);
    }
    if let Some((name, body)) = expr.strip_suffix(')').and_then(|s| s.split_once('('))
        && !name.contains(['/', '[', ':'])
        && name != "text"
    {
        let mut inputs = Vec::new();
        let mut rest = body;
        while let Some((arg, tail)) = split_boolean(rest, ",") {
            inputs.push(expression(ctx, tree, arg, depth + 1, remaining)?);
            rest = tail;
        }
        inputs.push(expression(ctx, tree, rest, depth + 1, remaining)?);
        return Ok(vec![call(name, &inputs)?]);
    }
    let mut result = BTreeMap::new();
    for union in split_union(expr) {
        let steps = parse_xpath(&union)?;
        let work: usize = steps.iter().map(|step| 1 + step.predicates.len()).sum();
        ctx.consume_fuel((tree.len() * work) as u64)?;
        evaluate_xpath(tree, &steps, &mut result)?;
    }
    for text in result.values() {
        *remaining = remaining
            .checked_sub(text.len() + std::mem::size_of::<Value>())
            .ok_or(super::EvalError::ResourceLimitExceeded {
                resource: "xpath_results",
                limit: MAX_RESULT_BYTES as u64,
            })?;
    }
    Ok(result
        .into_values()
        .map(|s| Value::Text(s.to_owned()))
        .collect())
}

fn scalar(input: &[Value]) -> String {
    match input.first() {
        Some(Value::Text(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn call(name: &str, args: &[Vec<Value>]) -> Result<Value, ExcelError> {
    let output = match (name, args) {
        ("concat", [_, _, ..]) => Value::Text(args.iter().map(|v| scalar(v)).collect()),
        ("contains", [a, b]) => Value::Bool(scalar(a).contains(&scalar(b))),
        ("starts-with", [a, b]) => Value::Bool(scalar(a).starts_with(&scalar(b))),
        ("substring-before" | "substring-after", [a, b]) => {
            let a = scalar(a);
            let s = a.split_once(&scalar(b)).map_or("", |(left, right)| {
                if name == "substring-before" {
                    left
                } else {
                    right
                }
            });
            Value::Text(s.into())
        }
        ("count", [v]) => Value::Number(v.len() as f64),
        ("sum", [v]) => Value::Number(v.iter().try_fold(0., |sum, x| {
            Ok(sum
                + scalar(std::slice::from_ref(x))
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| ExcelError::Value)?)
        })?),
        ("string", [v]) => Value::Text(scalar(v)),
        ("number", [v]) => Value::Number(scalar(v).trim().parse().map_err(|_| ExcelError::Value)?),
        ("string-length", [v]) => Value::Number(scalar(v).chars().count() as f64),
        ("normalize-space", [v]) => Value::Text(
            scalar(v)
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => return Err(ExcelError::Value),
    };
    if matches!(output,Value::Number(n) if !n.is_finite()) {
        return Err(ExcelError::Value);
    }
    Ok(output)
}
