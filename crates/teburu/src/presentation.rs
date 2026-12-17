//! Convert an explicit VBA presentation transaction to a native OOXML edit plan.
use teburu_core::{CellAddr, CellRef, RangeRef};
use teburu_ooxml::{
    OoxmlError, OoxmlResult,
    presentation::{
        Condition, DirectStyle, Drawing, Filter, Note, Presentation, Table, Validation, View,
    },
    styles::{Color, Edge, Font},
};
use teburu_vba::{MemoryWorkbook, WorkbookHost, object_model::ProtectionFlag};

fn unsupported(detail: &str) -> OoxmlError {
    OoxmlError::UnsupportedEdit {
        detail: detail.into(),
    }
}
fn host(e: &teburu_vba::HostError) -> OoxmlError {
    unsupported(&e.to_string())
}
fn rgb(v: i32) -> u32 {
    let [r, g, b, _] = v.to_le_bytes();
    u32::from_be_bytes([0, r, g, b])
}
fn color(v: i32) -> Color {
    Color {
        rgb: Some(rgb(v)),
        ..Default::default()
    }
}

fn native_font(f: &teburu_vba::object_model::FontFormat) -> Font {
    Font {
        name: f.name.clone(),
        size: f.size,
        color: f.color.map(color),
        bold: f.bold.unwrap_or(false),
        italic: f.italic.unwrap_or(false),
        strike: f.strikethrough.unwrap_or(false),
        underline: f.underline.is_some_and(|v| v != -4142),
    }
}

fn direct(m: &MemoryWorkbook, s: &str, a: CellAddr) -> OoxmlResult<DirectStyle> {
    let area = RangeRef::single(CellRef::new(a));
    let interior = m.interior(s, area).map_err(|e| host(&e))?;
    if interior.pattern.is_some_and(|p| !matches!(p, 1 | -4142))
        || (interior.color.is_none() && interior.color_index.is_some())
    {
        return Err(unsupported("only direct solid fills can be exported"));
    }
    let font = m.staged_font(s, a).map(native_font);
    let mut edges = None;
    for (i, key) in [7, 10, 8, 9].into_iter().enumerate() {
        if let Some(b) = m.staged_edge(s, a, key) {
            let style = match b.line_style {
                Some(-4142) => None,
                Some(-4115) => Some("dashed"),
                Some(-4118) => Some("dotted"),
                Some(-4119) => Some("double"),
                Some(1) | None => Some(match b.weight {
                    Some(1) => "hair",
                    Some(4) => "thick",
                    Some(-4138 | 3) => "medium",
                    _ => "thin",
                }),
                _ => return Err(unsupported("unsupported edge style")),
            };
            edges.get_or_insert_with(<[Edge; 4]>::default)[i] = Edge {
                style: style.map(str::to_owned),
                color: b.color.map(color),
            };
        }
    }
    if [5, 6, 11, 12]
        .iter()
        .any(|e| m.staged_edge(s, a, *e).is_some())
    {
        return Err(unsupported(
            "inside and diagonal borders require individual edge edits",
        ));
    }
    let locked = m
        .protection_flag(s, area, ProtectionFlag::Locked)
        .map_err(|e| host(&e))?;
    if m.protection_flag(s, area, ProtectionFlag::FormulaHidden)
        .map_err(|e| host(&e))?
        == Some(true)
    {
        return Err(unsupported("hidden formula protection"));
    }
    Ok(DirectStyle {
        font,
        edges,
        fill: interior.color.map(rgb),
        number: m.staged_number(s, a).map(str::to_owned),
        locked: locked.filter(|v| !*v),
    })
}

/// Extract an additive presentation plan from a Core or Document transaction.
/// Apply the plan to the corresponding document with the same cell contents.
///
/// # Errors
/// Returns an error for an unstaged host or an unsupported feature.
pub fn plan(host_ref: &dyn WorkbookHost) -> OoxmlResult<Presentation> {
    let (base, m) = host_ref
        .presentation()
        .ok_or_else(|| unsupported("start a presentation transaction first"))?;
    let mut plan = Presentation::default();
    for (s, r, c) in m.formatted_cells() {
        let addr = CellAddr::new(r, c).map_err(|_| unsupported("invalid style address"))?;
        plan.sheets
            .entry(s.into())
            .or_default()
            .styles
            .insert(addr, direct(m, s, addr)?);
    }
    for ((sheet, range), r) in m.validation_entries() {
        plan.sheets
            .entry(sheet.clone())
            .or_default()
            .validations
            .push(Validation {
                range: *range,
                kind: r.rule_type,
                operator: r.operator,
                formulas: [Some(r.formula1.clone()), r.formula2.clone()],
                blank: r.ignore_blank,
                dropdown: r.in_cell_dropdown,
                messages: [
                    r.input_message.clone(),
                    r.input_title.clone(),
                    r.error_message.clone(),
                    r.error_title.clone(),
                ],
                show: [r.show_input, r.show_error],
                error_style: r.error_style,
            });
    }
    for ((sheet, range), rules) in m.conditional_entries() {
        for r in rules {
            if !r.enabled
                || r.interior
                    .as_ref()
                    .is_some_and(|i| i.color.is_none() || i.pattern.is_some_and(|p| p != 1))
            {
                return Err(unsupported("disabled rule or unsupported conditional fill"));
            }
            let differential = DirectStyle {
                font: r.font.as_ref().map(native_font),
                fill: r.interior.as_ref().and_then(|i| i.color).map(rgb),
                number: r.number_format.clone(),
                ..Default::default()
            };
            plan.sheets
                .entry(sheet.clone())
                .or_default()
                .conditions
                .push(Condition {
                    differential,
                    range: *range,
                    kind: r.rule_type,
                    operator: r.operator,
                    formulas: [r.formula1.clone(), r.formula2.clone()]
                        .into_iter()
                        .flatten()
                        .collect(),
                    priority: r.priority,
                    stop: r.stop_if_true,
                    points: r.color_scale_points,
                });
        }
    }
    for t in m.tables() {
        if !t.has_header
            || t.has_totals
            || t.columns
                .iter()
                .any(|c| c.calculated_formula.is_some() || c.totals_function.is_some())
        {
            return Err(unsupported("only plain header tables are supported"));
        }
        plan.sheets.entry(t.sheet).or_default().tables.push(Table {
            name: t.name,
            range: t.range,
            headers: t.columns.into_iter().map(|c| c.name).collect(),
        });
    }
    let protection = m.workbook_protection().map_err(|e| host(&e))?;
    if protection.password.is_some() {
        return Err(unsupported("password token is not an OOXML verifier"));
    }
    if protection.windows || protection.structure {
        plan.protection = Some((protection.structure, protection.windows));
    }
    plan.properties = m
        .document_properties()
        .map_err(|e| host(&e))?
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .collect();
    for name in base.sheet_names() {
        sheet_features(&mut plan, m, &name)?;
        let state = m.sheet_visibility(&name).map_err(|e| host(&e))?;
        if state != base.sheet_visibility(&name).map_err(|e| host(&e))? {
            plan.sheets.entry(name).or_default().visibility = Some(match state.as_str() {
                "visible" => teburu_core::SheetVisibility::Visible,
                "hidden" => teburu_core::SheetVisibility::Hidden,
                "very_hidden" => teburu_core::SheetVisibility::VeryHidden,
                _ => return Err(unsupported("invalid sheet visibility")),
            });
        }
    }
    for (sheet, s) in m.drawing_shapes() {
        if s.hyperlink.is_some()
            || !s.nodes.is_empty()
            || s.fill_source.is_some()
            || s.fill.pattern.is_some()
            || !matches!(s.shape_type, 1 | 17)
        {
            return Err(unsupported(
                "only plain rectangle and text shapes can be exported",
            ));
        }
        plan.sheets
            .entry(sheet.into())
            .or_default()
            .drawings
            .push(Drawing {
                name: s.name.clone(),
                bounds: [s.left, s.top, s.width, s.height],
                visible: s.visible,
                label: s.text.clone(),
                description: s.alternative_text.clone(),
                fill: s.fill.visible.then(|| rgb(s.fill.foreground)),
                chart: None,
            });
    }
    Ok(plan)
}

fn sheet_features(plan: &mut Presentation, m: &MemoryWorkbook, s: &str) -> OoxmlResult<()> {
    let edits = plan.sheets.entry(s.into()).or_default();
    for addr in m.comment_cells(s).map_err(|e| host(&e))? {
        if let Some(note) = m.comment(s, addr).map_err(|e| host(&e))? {
            edits.notes.push(Note {
                addr,
                author: note.author,
                body: note.text,
                visible: note.visible,
            });
        }
    }
    for c in m.charts(s).map_err(|e| host(&e))? {
        edits.drawings.push(Drawing {
            name: c.name,
            bounds: [c.left, c.top, c.width, c.height],
            visible: c.visible,
            label: if c.has_title { c.title } else { String::new() },
            description: String::new(),
            fill: None,
            chart: Some((
                c.chart_type,
                c.source.map(|(sheet, r)| (sheet, r, c.plot_by_rows)),
            )),
        });
    }
    if let Some(f) = m.auto_filter(s).map_err(|e| host(&e))? {
        edits.filter = Some(Filter {
            range: f.range,
            fields: f
                .criteria
                .into_iter()
                .map(|c| {
                    (
                        c.field,
                        c.criteria1,
                        c.criteria2,
                        c.operator == Some(1),
                        c.visible_dropdown,
                    )
                })
                .collect(),
        });
    }
    let p = m.sheet_protection(s).map_err(|e| host(&e))?;
    if p.protected {
        if p.password.is_some() || p.user_interface_only {
            return Err(unsupported("unsupported protection policy"));
        }
        edits.protection.extend([
            ("sheet", p.contents),
            ("objects", p.drawing_objects),
            ("scenarios", p.scenarios),
            ("formatCells", !p.allow_formatting_cells),
            ("formatColumns", !p.allow_formatting_columns),
            ("formatRows", !p.allow_formatting_rows),
            ("insertColumns", !p.allow_inserting_columns),
            ("insertRows", !p.allow_inserting_rows),
            ("sort", !p.allow_sorting),
            ("autoFilter", !p.allow_filtering),
            ("pivotTables", !p.allow_using_pivot_tables),
        ]);
    }
    edits.tab = m.sheet_tab_color(s).map_err(|e| host(&e))?.map(rgb);
    let rtl = m.sheet_right_to_left(s).map_err(|e| host(&e))?;
    if let Some(w) = m.windows().map_err(|e| host(&e))?.first()
        && (rtl || (w.active_sheet == s && m.effects().iter().any(|e| e.kind == "window.set")))
    {
        edits.view = Some(View {
            frozen: w.freeze_panes,
            split: (w.split_column, w.split_row),
            top_left: CellAddr::new(w.scroll_row, w.scroll_column)
                .map_err(|_| unsupported("invalid view origin"))?,
            active: CellAddr::parse_a1(&w.active_cell)
                .map_err(|_| unsupported("invalid active cell"))?,
            zoom: w.zoom,
            rtl,
        });
    }
    Ok(())
}

/// Emit staged cell, name and presentation changes together.
///
/// # Errors
/// Requires a staged Document host. Returns no bytes on an unsupported edit.
pub fn emit(host: &dyn WorkbookHost) -> OoxmlResult<Vec<u8>> {
    let plan = plan(host)?;
    let document = host
        .presentation()
        .and_then(|(base, _)| base.document_snapshot())
        .ok_or_else(|| unsupported("no workbook package on this host"))?;
    plan.emit(&document, document.limits())
}

struct DisplayEnvironment<'a> {
    source: &'a teburu_core::WorkbookDocument,
    display: teburu_ooxml::presentation::DisplayProperties,
    env: teburu_calc::MockEnvironment,
    plan: Presentation,
}
impl teburu_calc::CalcEnvironment for DisplayEnvironment<'_> {
    fn now(&self) -> (teburu_core::CivilDate, teburu_core::CivilTime) {
        self.env.now()
    }
    fn locale(&self) -> &teburu_calc::coerce::Locale {
        self.env.locale()
    }
    fn next_random(&mut self) -> f64 {
        self.env.next_random()
    }
    fn capability(&self, key: &str) -> Option<String> {
        self.display
            .lookup(self.source, key)
            .or_else(|| self.env.capability(key))
    }
    fn prefer_number_format(&mut self, sheet: &str, addr: CellAddr, code: &str) {
        self.plan
            .sheets
            .entry(sheet.into())
            .or_default()
            .styles
            .entry(addr)
            .or_default()
            .number = Some(code.to_owned());
    }
}

/// Evaluate with native CELL metadata and collect FORMATNUMBER preferences.
/// Apply the returned plan explicitly to persist those preferences.
///
/// # Errors
/// Returns an error on invalid metadata or evaluation failure.
pub fn evaluate(
    document: &teburu_core::WorkbookDocument,
) -> Result<(teburu_calc::WorkbookEvaluation, Presentation), crate::FacadeError> {
    let mut env = DisplayEnvironment {
        source: document,
        display: teburu_ooxml::presentation::display_properties(document)?,
        env: Default::default(),
        plan: Presentation::default(),
    };
    let registry = teburu_functions::builtin_registry();
    let result = teburu_calc::WorkbookEvaluator::new(
        document.workbook(),
        &registry,
        &mut env,
        document.limits(),
    )
    .evaluate_all()?;
    Ok((result, env.plan))
}
