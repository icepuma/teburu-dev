use super::{
    CellAddr, CellValue, FormulaFixture, Limits, Prepared, chain_formula_workbook,
    dynamic_ref_workbook, formula_samples, iterative_workbook, linear_formula_workbook,
    lookup_criteria_workbook, model_memory_bytes, parse_formula, spill_workbook,
};

pub(super) fn prepare_formula_parse(quick: bool) -> Result<Prepared, String> {
    let samples = formula_samples();
    let input_bytes: u64 = samples
        .iter()
        .map(|formula| formula.len() as u64)
        .sum::<u64>();
    let _ = quick;
    Ok(Prepared {
        step: Box::new(move || {
            let mut nodes = 0u64;
            for formula in samples {
                let parsed = parse_formula(formula).map_err(|error| error.to_string())?;
                nodes ^= (parsed.raw().len() as u64).wrapping_mul(31);
            }
            Ok(nodes ^ samples.len() as u64)
        }),
        input_bytes,
        output_bytes: 0,
        memory_proxy_bytes: input_bytes,
        notes: "parsed formula raw-length digest; AST memory proxy documented in report".to_owned(),
    })
}

pub(super) fn prepare_formula_bind(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let workbook_cells: u64 = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.data().memory_estimate_bytes() as u64)
        .sum();
    let bound_formula_size = std::mem::size_of::<teburu::teburu_calc::BoundFormula>() as u64;
    let memory = workbook_cells + count as u64 * bound_formula_size;
    let options = teburu::teburu_calc::BindOptions::new();
    Ok(Prepared {
        step: Box::new(move || {
            let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
            Ok(bound.len() as u64 ^ (bound.diagnostics.len() as u64) << 32)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "formulas={count}; size_of(BoundFormula)={bound_formula_size}; structural memory proxy"
        ),
    })
}

pub(super) fn prepare_ir_memory(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let options = teburu::teburu_calc::BindOptions::new();
    let measure = teburu::teburu_calc::bind_workbook(&workbook, &options);
    let ir_memory: u64 = measure
        .bound_formulas()
        .map(|formula| formula.memory_estimate_bytes() as u64)
        .sum();
    let bound_count = measure.len() as u64;
    let bound_formula_size = std::mem::size_of::<teburu::teburu_calc::BoundFormula>() as u64;
    let average = ir_memory / bound_count.max(1);
    Ok(Prepared {
        step: Box::new(move || {
            let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
            let memory: u64 = bound
                .bound_formulas()
                .map(|formula| formula.memory_estimate_bytes() as u64)
                .sum();
            if bound.len() as u64 != bound_count || memory != ir_memory {
                return Err("IR memory estimate was not deterministic".to_owned());
            }
            Ok(memory ^ (bound.len() as u64))
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: ir_memory,
        notes: format!(
            "formulas={bound_count}; size_of(BoundFormula)={bound_formula_size}; memory_estimate_bytes sum={ir_memory}; avg={average} B/formula"
        ),
    })
}

fn collect_intern_keys(expr: &teburu::teburu_calc::ir::BoundExpr, out: &mut Vec<String>) {
    use teburu::teburu_calc::ir::{BoundExprKind, CallTarget};
    match &expr.kind {
        BoundExprKind::Reference(reference) => {
            out.push(format!("ref:{:?}", reference.bounds));
        }
        BoundExprKind::Name(name) => {
            out.push(format!("name:{}", name.raw));
        }
        BoundExprKind::StructuredReference(reference) => {
            out.push(format!("struct:{}", reference.reference));
        }
        BoundExprKind::Unary { op, operand } => {
            out.push(format!("unary:{op:?}"));
            collect_intern_keys(operand, out);
        }
        BoundExprKind::Percent(operand) | BoundExprKind::ImplicitIntersection(operand) => {
            collect_intern_keys(operand, out);
        }
        BoundExprKind::Binary { op, left, right } => {
            out.push(format!("binary:{op:?}"));
            collect_intern_keys(left, out);
            collect_intern_keys(right, out);
        }
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            if let CallTarget::Function(symbol) = target {
                out.push(format!("fn:{}", symbol.canonical_name));
            }
            if let Some(callee) = callee {
                collect_intern_keys(callee, out);
            }
            for arg in args {
                collect_intern_keys(arg, out);
            }
        }
        BoundExprKind::Array(array) => {
            for row in &array.rows {
                for item in row {
                    collect_intern_keys(item, out);
                }
            }
        }
        BoundExprKind::Spill { operand, .. } => collect_intern_keys(operand, out),
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_intern_keys(&binding.value, out);
            }
            collect_intern_keys(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_intern_keys(body, out),
        BoundExprKind::Number(_)
        | BoundExprKind::Text(_)
        | BoundExprKind::Boolean(_)
        | BoundExprKind::Error(_)
        | BoundExprKind::LocalRef(_)
        | BoundExprKind::Missing => {}
    }
}

pub(super) fn prepare_ir_intern(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let options = teburu::teburu_calc::BindOptions::new();
    let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
    let mut keys = Vec::new();
    for formula in bound.bound_formulas() {
        collect_intern_keys(&formula.root, &mut keys);
    }
    let total_keys = keys.len() as u64;
    let unique_keys = keys.iter().collect::<std::collections::BTreeSet<_>>().len() as u64;
    let memory_proxy = unique_keys * 64;
    Ok(Prepared {
        step: Box::new(move || {
            let bound = teburu::teburu_calc::bind_workbook(&workbook, &options);
            let mut keys = Vec::new();
            for formula in bound.bound_formulas() {
                collect_intern_keys(&formula.root, &mut keys);
            }
            let unique = keys.iter().collect::<std::collections::BTreeSet<_>>().len() as u64;
            if keys.len() as u64 != total_keys || unique != unique_keys {
                return Err("IR interning key counts changed".to_owned());
            }
            Ok(unique ^ (keys.len() as u64) ^ (bound.len() as u64))
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory_proxy,
        notes: format!(
            "keys={total_keys}; unique_interned_keys={unique_keys}; dedupe_ratio={:.2}; proxy=64 B/unique key",
            total_keys as f64 / unique_keys.max(1) as f64
        ),
    })
}

pub(super) fn prepare_dependency_graph(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 300 } else { 1800 };
    let workbook = chain_formula_workbook(count).map_err(|error| error.to_string())?;
    let bound =
        teburu::teburu_calc::bind_workbook(&workbook, &teburu::teburu_calc::BindOptions::new());
    let nodes = bound.len() as u64;
    Ok(Prepared {
        step: Box::new(move || {
            let graph = teburu::teburu_calc::build_calc_graph(&workbook, &bound);
            Ok((graph.node_count() as u64) << 32 ^ nodes ^ 0x9e37)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: nodes * 64,
        notes: format!("formula_nodes={nodes}; binding occurs in setup"),
    })
}

pub(super) fn prepare_full_recalc(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 600 } else { 4000 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    let cells = count as u64;
    let memory = model_memory_bytes(&workbook);
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            if evaluation.has_errors() {
                return Err("recalc produced error values".to_owned());
            }
            Ok((evaluation.len() as u64) << 32 ^ cells)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!(
            "formulas={count}; includes binding on each full evaluation; memory proxy = SheetData estimate"
        ),
    })
}

pub(super) fn prepare_lookup_criteria(quick: bool) -> Result<Prepared, String> {
    let rows = if quick { 300 } else { 50_000 };
    let workbook = lookup_criteria_workbook(rows).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    let memory = model_memory_bytes(&workbook);
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            if evaluation.has_errors() {
                return Err("lookup evaluation produced error values".to_owned());
            }
            let mut digest = 0u64;
            for value in evaluation.values.values() {
                if let Some(number) = value.as_number() {
                    digest ^= number.to_bits();
                }
            }
            Ok(digest ^ evaluation.len() as u64)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: memory,
        notes: format!("rows={rows}; 5 lookup/criteria formulas"),
    })
}

pub(super) fn prepare_spill(quick: bool) -> Result<Prepared, String> {
    let (rows, cols) = if quick { (8, 8) } else { (32, 32) };
    let workbook = spill_workbook(rows, cols).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    let cells = u64::from(rows) * u64::from(cols);
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            Ok((evaluation.len() as u64) << 32 ^ cells)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: cells * 32,
        notes: format!("spill={rows}x{cols}"),
    })
}

pub(super) fn prepare_iterative(quick: bool) -> Result<Prepared, String> {
    let iterations = if quick { 40 } else { 120 };
    let workbook = iterative_workbook(iterations).map_err(|error| error.to_string())?;
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            let reports = evaluation.iterative.len() as u64;
            let converged = evaluation.iterative.iter().all(|report| report.converged) as u64;
            Ok(reports ^ (converged << 8))
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 512,
        notes: format!("iterate_count={iterations}"),
    })
}

pub(super) fn prepare_dynamic_refs(quick: bool) -> Result<Prepared, String> {
    let _ = quick;
    let workbook = dynamic_ref_workbook().map_err(|error| error.to_string())?;
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            Ok(evaluation.len() as u64 ^ (evaluation.dynamic_edges.len() as u64) << 16)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: 2048,
        notes: "INDIRECT + OFFSET over 5x2 data".to_owned(),
    })
}

pub(super) fn prepare_array_lambda(quick: bool) -> Result<Prepared, String> {
    let n = if quick { 200 } else { 1200 };
    let fixture = FormulaFixture::new()
        .with_formula("A1", format!("=SUM(MAP(SEQUENCE({n}),LAMBDA(x,x*2)))"))
        .map_err(|error| error.to_string())?;
    let workbook = fixture
        .build_workbook()
        .map_err(|error| error.to_string())?;
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    Ok(Prepared {
        step: Box::new(move || {
            let mut env = teburu::teburu_calc::MockEnvironment::default();
            let evaluation =
                teburu::teburu_calc::evaluate_workbook(&workbook, &registry, &mut env, &limits)
                    .map_err(|error| error.to_string())?;
            if evaluation.has_errors() {
                return Err("array/lambda evaluation produced errors".to_owned());
            }
            Ok(evaluation.len() as u64 ^ n as u64)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: n as u64 * 16,
        notes: format!("lambda array length={n}"),
    })
}

pub(super) fn prepare_incremental_edit(quick: bool) -> Result<Prepared, String> {
    let count = if quick { 800 } else { 5000 };
    let workbook = linear_formula_workbook(count).map_err(|error| error.to_string())?;
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .ok_or_else(|| "Sheet1 missing".to_owned())?
        .id()
        .clone();
    let addr = CellAddr::parse_a1("A1").map_err(|error| error.to_string())?;
    let mut session = teburu::teburu_calc::workbook_session_builder(
        workbook,
        teburu::teburu_functions::builtin_registry(),
    )
    .build();
    session
        .recalculate_full()
        .map_err(|error| error.to_string())?;
    let mut tick = 0u64;
    Ok(Prepared {
        step: Box::new(move || {
            tick = tick.wrapping_add(1);
            let value =
                CellValue::number((tick % 1000 + 1) as f64).map_err(|error| error.to_string())?;
            session
                .set_cell_value(&sheet_id, addr, value)
                .map_err(|error| error.to_string())?;
            let result = session.recalculate().map_err(|error| error.to_string())?;
            let evaluated = result.stats().evaluated_cells as u64;
            if evaluated > 4 {
                return Err(format!(
                    "incremental recalc evaluated {evaluated} cells for a single-row dependent closure"
                ));
            }
            Ok(evaluated)
        }),
        input_bytes: 0,
        output_bytes: 0,
        memory_proxy_bytes: count as u64 * 96,
        notes: format!("formulas={count}; edit A1 affects only A1/B1 (dirty subgraph)"),
    })
}
