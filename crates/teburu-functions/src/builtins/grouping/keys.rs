use super::{
    Aggregation, Aggregator, Array, Basis, BoundExprKind, BuiltinAgg, CallArg, CallTarget,
    ExcelError, FunctionContext, FunctionResult, GroupKeyPart, GroupValues, HeaderMode, Value,
    arg_raw, check_output_size, coerce_to_text, header_row_values, is_missing_slot, trunc_i64,
    value_into_array,
};

pub(super) fn group_key_part(value: &Value) -> Result<GroupKeyPart, ExcelError> {
    match value {
        Value::Error(error) => Err(*error),
        Value::Number(number) => {
            if !number.is_finite() {
                return Err(ExcelError::Num);
            }
            let normalized = if *number == 0.0 { 0.0 } else { *number };
            Ok(GroupKeyPart::Number(normalized))
        }
        Value::Text(text) => Ok(GroupKeyPart::Text(text.to_lowercase())),
        Value::Bool(boolean) => Ok(GroupKeyPart::Bool(*boolean)),
        Value::Empty | Value::Missing => Ok(GroupKeyPart::Blank),
        Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => Err(ExcelError::Value),
    }
}

pub(super) fn row_group_key(
    array: &Array,
    row: usize,
    cols: usize,
) -> Result<Vec<GroupKeyPart>, ExcelError> {
    let mut key = Vec::with_capacity(cols);
    for col in 0..cols {
        let Some(value) = array.get(row, col) else {
            return Err(ExcelError::Value);
        };
        key.push(group_key_part(value)?);
    }
    Ok(key)
}

fn cell_text(ctx: &dyn FunctionContext, value: &Value) -> String {
    let locale = ctx.locale().clone();
    match value {
        Value::Empty | Value::Missing => String::new(),
        other => coerce_to_text(other, &locale).unwrap_or_default(),
    }
}

pub(super) fn header_mode(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<HeaderMode> {
    if is_missing_slot(args, index) {
        return Ok(HeaderMode::Auto);
    }
    let raw = arg_raw(ctx, args, index)?;
    if matches!(raw, Value::Empty | Value::Missing) {
        return Ok(HeaderMode::Auto);
    }
    let value = match raw {
        Value::Error(error) => return Err(error.into()),
        other => other,
    };
    let locale = ctx.locale().clone();
    let number = teburu_calc::coerce::coerce_to_number(&value, &locale)?;
    let Some(code) = trunc_i64(number) else {
        return Err(ExcelError::Value.into());
    };
    Ok(match code {
        0 => HeaderMode::No,
        1 => HeaderMode::InputHide,
        2 => HeaderMode::Generate,
        3 => HeaderMode::InputShow,
        _ => return Err(ExcelError::Value.into()),
    })
}

fn detect_headers(values: &Array) -> bool {
    if values.rows() < 2 || values.cols() == 0 {
        return false;
    }
    matches!(values.get(0, 0), Some(Value::Text(_)))
        && matches!(values.get(1, 0), Some(Value::Number(_)))
}

pub(super) fn header_flags(mode: HeaderMode, levels: usize, values: &Array) -> (bool, bool) {
    match mode {
        HeaderMode::Auto => {
            let has_header = detect_headers(values);
            let show = has_header && levels > 1;
            (has_header, show)
        }
        HeaderMode::No => (false, false),
        HeaderMode::InputHide => (true, false),
        HeaderMode::InputShow => (true, true),
        HeaderMode::Generate => (false, true),
    }
}

pub(super) fn array_arg_value(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Array> {
    let raw = arg_raw(ctx, args, index)?;
    value_into_array(ctx, raw)
}

pub(super) fn optional_array_arg(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
    index: usize,
) -> FunctionResult<Option<Array>> {
    if is_missing_slot(args, index) {
        return Ok(None);
    }
    let raw = arg_raw(ctx, args, index)?;
    match raw {
        Value::Error(error) => Err(error.into()),
        Value::Empty | Value::Missing => Ok(None),
        other => Ok(Some(value_into_array(ctx, other)?)),
    }
}

impl BuiltinAgg {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_uppercase().as_str() {
            "SUM" | "_XLFN.SUM" => Self::Sum,
            "AVERAGE" | "_XLFN.AVERAGE" => Self::Average,
            "COUNT" | "_XLFN.COUNT" => Self::Count,
            "COUNTA" | "_XLFN.COUNTA" => Self::CountA,
            "MAX" | "_XLFN.MAX" => Self::Max,
            "MIN" | "_XLFN.MIN" => Self::Min,
            "MEDIAN" | "_XLFN.MEDIAN" => Self::Median,
            "PRODUCT" | "_XLFN.PRODUCT" => Self::Product,
            "VAR" | "VAR.S" | "_XLFN.VAR.S" => Self::VarS,
            "VARP" | "VAR.P" | "_XLFN.VAR.P" => Self::VarP,
            "STDEV" | "STDEV.S" | "_XLFN.STDEV.S" => Self::StdevS,
            "STDEVP" | "STDEV.P" | "_XLFN.STDEV.P" => Self::StdevP,
            "PERCENTOF" | "_XLFN.PERCENTOF" => Self::PercentOf,
            _ => return None,
        })
    }
}

// A bare SUM in a function vector is a function, not a defined name.
// Resolve each stack operand here before ordinary array evaluation loses it.
pub(super) fn aggregation<'a>(
    ctx: &mut dyn FunctionContext,
    arg: &CallArg<'_>,
    values: &'a Array,
) -> FunctionResult<Aggregation<'a>> {
    let (items, vertical) = if let CallArg::Lazy(expr) = arg
        && let BoundExprKind::Call {
            target: CallTarget::Function(symbol),
            args,
            ..
        } = &expr.kind
        && let name = teburu_calc::functions::canonical_function_name(&symbol.canonical_name)
        && matches!(name.as_str(), "HSTACK" | "VSTACK")
    {
        check_output_size(ctx, 1, args.len())?;
        let functions = args
            .iter()
            .map(|expr| function_value(ctx, &CallArg::Lazy(expr)))
            .collect::<FunctionResult<Vec<_>>>()?;
        (functions, name == "VSTACK")
    } else {
        match function_value(ctx, arg)? {
            Value::Array(a) if a.cols() == 1 || a.rows() == 1 => {
                let vertical = a.rows() > 1;
                (a.into_values(), vertical)
            }
            Value::Array(_) => return Err(ExcelError::Value.into()),
            other => (vec![other], false),
        }
    };
    if items.is_empty() {
        return Err(ExcelError::Value.into());
    }
    let functions = items
        .into_iter()
        .map(aggregator)
        .collect::<FunctionResult<_>>()?;
    Ok(Aggregation {
        values,
        functions,
        vertical,
    })
}

fn eta_builtin_name_parts(
    params: &[teburu_calc::ir::LambdaParam],
    body: &teburu_calc::ir::BoundExpr,
) -> Option<String> {
    if params.is_empty()
        || !params
            .iter()
            .enumerate()
            .all(|(index, param)| param.normalized_name == format!("__eta{index}"))
    {
        return None;
    }
    let BoundExprKind::Call {
        callee: None,
        target: CallTarget::Function(symbol),
        args,
    } = &body.kind
    else {
        return None;
    };
    if args.len() != params.len()
        || !args.iter().zip(params).all(|(arg, param)| {
            matches!(&arg.kind, BoundExprKind::LocalRef(local) if local.id == param.id)
        })
    {
        return None;
    }
    let canonical = teburu_calc::functions::canonical_function_name(&symbol.canonical_name);
    BuiltinAgg::from_name(&canonical).map(|_| canonical)
}

fn function_value(ctx: &mut dyn FunctionContext, arg: &CallArg<'_>) -> FunctionResult<Value> {
    if let CallArg::Lazy(expr) = arg {
        if let BoundExprKind::Name(name) = &expr.kind {
            let canonical = teburu_calc::functions::canonical_function_name(&name.raw);
            if BuiltinAgg::from_name(&canonical).is_some() {
                return Ok(Value::Text(canonical));
            }
        }
        if let BoundExprKind::Lambda { params, body } = &expr.kind
            && let Some(canonical) = eta_builtin_name_parts(params, body)
        {
            return Ok(Value::Text(canonical));
        }
    }
    Ok(ctx.evaluate_value(arg)?)
}

fn aggregator(value: Value) -> FunctionResult<Aggregator> {
    match value {
        Value::Lambda(closure) => {
            if let Some(canonical) = eta_builtin_name_parts(&closure.params, &closure.body)
                && let Some(op) = BuiltinAgg::from_name(&canonical)
            {
                return Ok(Aggregator::Builtin(op));
            }
            Ok(Aggregator::Lambda(Value::Lambda(closure)))
        }
        Value::Text(text) => BuiltinAgg::from_name(&text)
            .map(Aggregator::Builtin)
            .ok_or_else(|| ExcelError::Value.into()),
        Value::Error(error) => Err(error.into()),
        _ => Err(ExcelError::Value.into()),
    }
}

impl GroupValues {
    pub(super) fn collect(values: &Array, rows: &[usize], col: usize) -> Result<Self, ExcelError> {
        let mut group = Self::default();
        for &row in rows {
            match values.get(row, col).ok_or(ExcelError::Value)? {
                Value::Empty | Value::Missing => continue,
                Value::Number(n) if n.is_finite() => group.numbers.push(*n),
                Value::Number(_) => {
                    group.error.get_or_insert(ExcelError::Num);
                }
                Value::Error(e) => {
                    group.error.get_or_insert(*e);
                }
                _ => {}
            }
            group.nonempty += 1;
        }
        Ok(group)
    }
}

fn builtin_aggregate(
    op: BuiltinAgg,
    values: &GroupValues,
    denominator: Option<f64>,
) -> Result<Value, ExcelError> {
    let numbers = &values.numbers;
    if let Some(error) = values.error
        && !matches!(op, BuiltinAgg::Count | BuiltinAgg::CountA)
    {
        return Err(error);
    }
    let value = match op {
        BuiltinAgg::Sum => numbers.iter().sum::<f64>(),
        BuiltinAgg::Average => {
            if numbers.is_empty() {
                return Ok(Value::Error(ExcelError::Div0));
            }
            numbers.iter().sum::<f64>() / numbers.len() as f64
        }
        BuiltinAgg::Count => numbers.len() as f64,
        BuiltinAgg::CountA => values.nonempty as f64,
        BuiltinAgg::VarS | BuiltinAgg::VarP | BuiltinAgg::StdevS | BuiltinAgg::StdevP => {
            let sample = matches!(op, BuiltinAgg::VarS | BuiltinAgg::StdevS);
            let variance = super::super::variance(numbers, sample).ok_or(ExcelError::Div0)?;
            if matches!(op, BuiltinAgg::StdevS | BuiltinAgg::StdevP) {
                variance.sqrt()
            } else {
                variance
            }
        }
        BuiltinAgg::Max => {
            if numbers.is_empty() {
                0.0
            } else {
                numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            }
        }
        BuiltinAgg::Min => {
            if numbers.is_empty() {
                0.0
            } else {
                numbers.iter().copied().fold(f64::INFINITY, f64::min)
            }
        }
        BuiltinAgg::Median => {
            if numbers.is_empty() {
                return Ok(Value::Error(ExcelError::Num));
            }
            let mut sorted = numbers.clone();
            sorted.sort_by(f64::total_cmp);
            let middle = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            } else {
                sorted[middle]
            }
        }
        BuiltinAgg::Product => {
            if numbers.is_empty() {
                0.0
            } else {
                numbers.iter().product::<f64>()
            }
        }
        BuiltinAgg::PercentOf => {
            let total = denominator.unwrap_or(0.0);
            if total == 0.0 {
                return Ok(Value::Error(ExcelError::Div0));
            }
            numbers.iter().sum::<f64>() / total
        }
    };
    if value.is_finite() {
        Ok(Value::Number(value))
    } else {
        Ok(Value::Error(ExcelError::Num))
    }
}

impl Aggregation<'_> {
    pub(super) fn height(&self) -> usize {
        if self.vertical {
            self.functions.len()
        } else {
            1
        }
    }

    pub(super) fn width(&self) -> usize {
        self.values.cols().saturating_mul(self.layer(0).len())
    }

    pub(super) fn layer(&self, index: usize) -> &[Aggregator] {
        if self.vertical {
            &self.functions[index..=index]
        } else {
            &self.functions
        }
    }

    pub(super) fn labels(&self, ctx: &dyn FunctionContext, has_header: bool) -> Vec<Value> {
        let fields = header_row_values(ctx, self.values, has_header, "Value", self.values.cols());
        if self.layer(0).len() == 1 {
            return fields;
        }
        let mut labels = Vec::with_capacity(self.width());
        for field in fields {
            let prefix = cell_text(ctx, &field);
            for (i, op) in self.functions.iter().enumerate() {
                let name = match op {
                    Aggregator::Builtin(BuiltinAgg::VarS) => "VAR.S".into(),
                    Aggregator::Builtin(BuiltinAgg::VarP) => "VAR.P".into(),
                    Aggregator::Builtin(BuiltinAgg::StdevS) => "STDEV.S".into(),
                    Aggregator::Builtin(BuiltinAgg::StdevP) => "STDEV.P".into(),
                    Aggregator::Builtin(op) => format!("{op:?}").to_ascii_uppercase(),
                    Aggregator::Lambda(_) => format!("Lambda {}", i + 1),
                };
                labels.push(Value::Text(format!("{prefix} - {name}")));
            }
        }
        labels
    }

    // A percentage needs each sum once. A two-argument lambda needs the original rows.
    pub(super) fn basis<'a>(&self, rows: &'a [usize]) -> Basis<'a> {
        let sums = if self
            .functions
            .iter()
            .any(|op| matches!(op, Aggregator::Builtin(BuiltinAgg::PercentOf)))
        {
            (0..self.values.cols())
                .map(|col| {
                    let mut sum = 0.0_f64;
                    for &row in rows {
                        match self.values.get(row, col) {
                            Some(Value::Number(n)) => sum += n,
                            Some(Value::Error(e)) => return Err(*e),
                            _ => {}
                        }
                    }
                    sum.is_finite().then_some(sum).ok_or(ExcelError::Num)
                })
                .collect()
        } else {
            Vec::new()
        };
        Basis { rows, sums }
    }

    pub(super) fn append(
        &self,
        ctx: &mut dyn FunctionContext,
        output: &mut Vec<Value>,
        rows: &[usize],
        basis: &Basis<'_>,
        layer: usize,
    ) -> FunctionResult<()> {
        for col in 0..self.values.cols() {
            let select = |indices: &[usize]| {
                indices
                    .iter()
                    .map(|&row| self.values.get(row, col).cloned().ok_or(ExcelError::Value))
                    .collect::<Result<Vec<_>, _>>()
            };
            let functions = self.layer(layer);
            ctx.consume_fuel((rows.len().max(1) as u64).saturating_mul(functions.len() as u64))?;
            let mut selected = None;
            for function in functions {
                let result = match function {
                    Aggregator::Builtin(op) => {
                        let cells = match &selected {
                            Some(cells) => cells,
                            None => selected.insert(GroupValues::collect(self.values, rows, col)?),
                        };
                        let sum = if *op == BuiltinAgg::PercentOf {
                            basis.sums.get(col).copied().transpose()
                        } else {
                            Ok(None)
                        };
                        sum.and_then(|sum| builtin_aggregate(*op, cells, sum))
                            .unwrap_or_else(Value::Error)
                    }
                    Aggregator::Lambda(lambda) => {
                        let needs_basis = matches!(lambda, Value::Lambda(f) if f.arity() >= 2);
                        if needs_basis {
                            ctx.consume_fuel(basis.rows.len() as u64)?;
                        }
                        let column = |indices: &[usize]| -> FunctionResult<Value> {
                            let mut cells = select(indices)?;
                            if cells.is_empty() {
                                cells.push(Value::Empty);
                            }
                            Ok(Value::Array(ctx.make_array(cells.len(), 1, cells)?))
                        };
                        let mut args = vec![column(rows)?];
                        if needs_basis {
                            args.push(column(basis.rows)?);
                        }
                        match ctx.call_lambda(lambda, args)? {
                            Value::Array(_) => Value::Error(ExcelError::Value),
                            other => other,
                        }
                    }
                };
                output.push(result);
            }
        }
        Ok(())
    }
}
