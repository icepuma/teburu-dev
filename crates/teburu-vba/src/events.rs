//! VBA event dispatch: workbook/worksheet/application events with explicit
//! host triggers, `EnableEvents`, deterministic handler ordering, reentrancy
//! and depth limits.
//!
//! # Policy
//!
//! - `Workbook_Open` is **never** triggered automatically. The host triggers
//!   events explicitly through [`Interpreter::trigger_event`] or
//!   [`crate::resume::VbaSession::trigger_event`].
//! - Handlers are resolved by module + procedure name in module order. For
//!   workbook events (`Workbook_*`), document modules named `ThisWorkbook` /
//!   `Workbook` run first, then other document modules defining the same
//!   procedure. For worksheet events (`Worksheet_*`), document modules whose
//!   name matches the sheet name run first, then other non-workbook document
//!   modules defining the procedure.
//! - `Application.EnableEvents = False` suppresses dispatch (the report records
//!   `skipped_reason = "events_disabled"`).
//! - Automatic events caused by macro mutations (`SheetChange`,
//!   `SheetCalculate`) are non-reentrant: if an event handler is already
//!   running (`event_depth > 0`), nested automatic events are suppressed and
//!   recorded. Explicit custom `RaiseEvent` chains are bounded by
//!   [`EventLimits::max_depth`]; exceeding the limit returns the typed
//!   diagnostic `vba.events.depth_limit`.
//! - Errors propagate to the caller; for session-hosted events a suspension
//!   inside a handler replays deterministically from the session baseline.

use teburu_core::RangeRef;

use crate::interpreter::{Interpreter, RuntimeError};

/// Maximum event handler nesting depth default.
pub const DEFAULT_MAX_EVENT_DEPTH: usize = 16;
/// Maximum handlers invoked per event default.
pub const DEFAULT_MAX_HANDLERS: usize = 64;

/// Configurable event limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLimits {
    /// Maximum nested event dispatch depth (explicit/custom events).
    pub max_depth: usize,
    /// Maximum handlers invoked for a single event.
    pub max_handlers: usize,
}

impl EventLimits {
    pub(crate) fn check_handlers(&self, count: usize) -> Result<(), RuntimeError> {
        if count > self.max_handlers {
            return Err(RuntimeError::Unsupported {
                code: "vba.events.handler_limit",
                feature: "event dispatch".to_string(),
                detail: format!(
                    "event has {} handlers, exceeding limit {}",
                    count, self.max_handlers
                ),
            });
        }
        Ok(())
    }
}

impl Default for EventLimits {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_MAX_EVENT_DEPTH,
            max_handlers: DEFAULT_MAX_HANDLERS,
        }
    }
}

/// Host-triggerable workbook/application event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbookEvent {
    /// `Workbook_Open` (explicit host trigger only).
    WorkbookOpen,
    /// `Workbook_BeforeClose(Cancel As Boolean)`.
    WorkbookBeforeClose,
    /// `Workbook_BeforeSave(ByVal SaveAsUI As Boolean, Cancel As Boolean)`.
    WorkbookBeforeSave {
        /// Value passed for `SaveAsUI`.
        save_as_ui: bool,
    },
    /// `Workbook_SheetChange(Sh, Target)` and `Worksheet_Change(Target)`.
    SheetChange {
        /// Worksheet name.
        sheet: String,
        /// Changed range.
        range: RangeRef,
    },
    /// `Workbook_SheetCalculate(Sh)` and `Worksheet_Calculate()`.
    SheetCalculate {
        /// Worksheet name.
        sheet: String,
    },
    /// Application-level event dispatched to `Application_<name>` procedures.
    Application {
        /// Event name (for example `WorkbookNew`).
        name: String,
    },
    /// Generic custom/document/form event dispatched to `<name>` procedures in
    /// document and form modules.
    Custom {
        /// Procedure name.
        name: String,
    },
}

impl WorkbookEvent {
    /// Returns a stable event name for reports.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Self::WorkbookOpen => "Workbook_Open".to_string(),
            Self::WorkbookBeforeClose => "Workbook_BeforeClose".to_string(),
            Self::WorkbookBeforeSave { .. } => "Workbook_BeforeSave".to_string(),
            Self::SheetChange { .. } => "SheetChange".to_string(),
            Self::SheetCalculate { .. } => "SheetCalculate".to_string(),
            Self::Application { name } => format!("Application_{name}"),
            Self::Custom { name } => name.clone(),
        }
    }
}

/// Report for one event dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventDispatchReport {
    /// Event name.
    pub event: String,
    /// Handlers invoked, `<Module>.<Procedure>` in deterministic order.
    pub handlers: Vec<String>,
    /// Whether any handler set `Cancel = True`.
    pub cancelled: bool,
    /// Reason dispatch was skipped, if any (`events_disabled`,
    /// `reentrancy_suppressed`).
    pub skipped_reason: Option<String>,
}

/// Dispatches an event to interpreter handlers (sync path used by sessions and
/// public `Interpreter::trigger_event`).
pub(crate) fn dispatch_event_interpreter(
    interpreter: &mut Interpreter,
    event: &WorkbookEvent,
    extra_args: &[Value],
) -> Result<Value, RuntimeError> {
    let report = dispatch_event_impl(interpreter, event, extra_args, None)?;
    let _ = report;
    Ok(Value::Empty)
}

// Local alias to keep imports tidy for callers that only need the event type.
use crate::value::Value;

fn dispatch_event_impl(
    interpreter: &mut Interpreter,
    event: &WorkbookEvent,
    extra_args: &[Value],
    chart: Option<(&str, Option<usize>)>,
) -> Result<EventDispatchReport, RuntimeError> {
    let limits = interpreter.event_limits().clone();
    let mut report = EventDispatchReport {
        event: event.name(),
        ..EventDispatchReport::default()
    };
    if !interpreter.object_model().events_enabled() {
        report.skipped_reason = Some("events_disabled".to_string());
        interpreter.set_last_event_report(report.clone());
        return Ok(report);
    }
    if interpreter.event_depth() >= limits.max_depth {
        return Err(RuntimeError::Unsupported {
            code: "vba.events.depth_limit",
            feature: "event dispatch".to_string(),
            detail: format!(
                "event nesting depth {} reached limit {}",
                interpreter.event_depth(),
                limits.max_depth
            ),
        });
    }
    let depth_guard = interpreter.event_depth();
    interpreter.set_event_depth(depth_guard + 1);
    let result = (|| -> Result<EventDispatchReport, RuntimeError> {
        match event {
            WorkbookEvent::WorkbookOpen => {
                let targets = workbook_handlers(interpreter, "Workbook_Open");
                invoke_handlers(interpreter, &targets, &[], &limits, &mut report, None)?;
            }
            WorkbookEvent::WorkbookBeforeClose => {
                let targets = workbook_handlers(interpreter, "Workbook_BeforeClose");
                invoke_handlers(
                    interpreter,
                    &targets,
                    &[Value::Bool(false)],
                    &limits,
                    &mut report,
                    Some(0),
                )?;
            }
            WorkbookEvent::WorkbookBeforeSave { save_as_ui } => {
                let targets = workbook_handlers(interpreter, "Workbook_BeforeSave");
                invoke_handlers(
                    interpreter,
                    &targets,
                    &[Value::Bool(*save_as_ui), Value::Bool(false)],
                    &limits,
                    &mut report,
                    Some(1),
                )?;
            }
            WorkbookEvent::SheetChange { sheet, range } => {
                let sheet_name =
                    interpreter
                        .object_model()
                        .resolve_sheet(sheet)
                        .ok_or_else(|| {
                            RuntimeError::vba(9, format!("worksheet '{sheet}' not found"))
                        })?;
                let workbook_targets = workbook_handlers(interpreter, "Workbook_SheetChange");
                if !workbook_targets.is_empty() {
                    let worksheet_obj = interpreter.object_model_mut().alloc_worksheet(&sheet_name);
                    let range_obj = interpreter
                        .object_model_mut()
                        .alloc_range(&sheet_name, *range);
                    let args = vec![
                        Value::Object(Some(worksheet_obj)),
                        Value::Object(Some(range_obj)),
                    ];
                    invoke_handlers(
                        interpreter,
                        &workbook_targets,
                        &args,
                        &limits,
                        &mut report,
                        None,
                    )?;
                }
                let sheet_targets =
                    worksheet_handlers(interpreter, "Worksheet_Change", &sheet_name);
                if !sheet_targets.is_empty() {
                    let range_obj = interpreter
                        .object_model_mut()
                        .alloc_range(&sheet_name, *range);
                    invoke_handlers(
                        interpreter,
                        &sheet_targets,
                        &[Value::Object(Some(range_obj))],
                        &limits,
                        &mut report,
                        None,
                    )?;
                }
            }
            WorkbookEvent::SheetCalculate { sheet } => {
                let sheet_name =
                    interpreter
                        .object_model()
                        .resolve_sheet(sheet)
                        .ok_or_else(|| {
                            RuntimeError::vba(9, format!("worksheet '{sheet}' not found"))
                        })?;
                let workbook_targets = workbook_handlers(interpreter, "Workbook_SheetCalculate");
                if !workbook_targets.is_empty() {
                    let worksheet_obj = interpreter.object_model_mut().alloc_worksheet(&sheet_name);
                    invoke_handlers(
                        interpreter,
                        &workbook_targets,
                        &[Value::Object(Some(worksheet_obj))],
                        &limits,
                        &mut report,
                        None,
                    )?;
                }
                let sheet_targets =
                    worksheet_handlers(interpreter, "Worksheet_Calculate", &sheet_name);
                if !sheet_targets.is_empty() {
                    invoke_handlers(interpreter, &sheet_targets, &[], &limits, &mut report, None)?;
                }
            }
            WorkbookEvent::Application { name } => {
                let proc_name = format!("Application_{name}");
                let targets = handlers_in_modules(interpreter, &proc_name, |_| true);
                invoke_handlers(
                    interpreter,
                    &targets,
                    extra_args,
                    &limits,
                    &mut report,
                    None,
                )?;
            }
            WorkbookEvent::Custom { name } => {
                let (targets, cancel) = if let Some((module, cancel)) = chart {
                    let index = interpreter
                        .program_modules()
                        .iter()
                        .position(|m| {
                            m.kind == crate::module::ModuleKind::Document
                                && m.name.eq_ignore_ascii_case(module)
                        })
                        .ok_or_else(|| RuntimeError::vba(9, "Missing chart document module"))?;
                    (
                        handlers_for_proc_in_module(interpreter, name, index)
                            .into_iter()
                            .collect(),
                        cancel,
                    )
                } else {
                    (handlers_in_document_like_modules(interpreter, name), None)
                };
                invoke_handlers(
                    interpreter,
                    &targets,
                    extra_args,
                    &limits,
                    &mut report,
                    cancel,
                )?;
            }
        }
        Ok(report)
    })();
    interpreter.set_event_depth(depth_guard);
    match result {
        Ok(report) => {
            interpreter.set_last_event_report(report.clone());
            Ok(report)
        }
        Err(error) => Err(error),
    }
}

type HandlerTarget = (usize, usize, String);

fn invoke_handlers(
    interpreter: &mut Interpreter,
    targets: &[(usize, usize, String)],
    base_args: &[Value],
    limits: &EventLimits,
    report: &mut EventDispatchReport,
    cancel_index: Option<usize>,
) -> Result<(), RuntimeError> {
    limits.check_handlers(targets.len())?;
    let _pin = interpreter.pin_values(base_args);
    for (_, proc_index, label) in targets {
        let args = base_args.to_vec();
        let results = interpreter.invoke_event_handler(*proc_index, &args)?;
        report.handlers.push(label.clone());
        if let Some(index) = cancel_index
            && let Some(value) = results.get(index)
            && value.to_bool().unwrap_or(false)
        {
            report.cancelled = true;
        }
    }
    Ok(())
}

fn module_has_proc(interpreter: &Interpreter, module_idx: usize, proc_name: &str) -> Option<usize> {
    let lower = proc_name.to_ascii_lowercase();
    let module = interpreter.program_modules().get(module_idx)?;
    let group = module.methods.get(&lower)?;
    group
        .sub_indices
        .first()
        .or_else(|| group.function_indices.first())
        .copied()
}

fn handlers_for_proc_in_module(
    interpreter: &Interpreter,
    proc_name: &str,
    module_idx: usize,
) -> Option<HandlerTarget> {
    let proc_index = module_has_proc(interpreter, module_idx, proc_name)?;
    let module = &interpreter.program_modules()[module_idx];
    Some((
        module_idx,
        proc_index,
        format!("{}.{}", module.name, proc_name),
    ))
}

fn handlers_in_modules(
    interpreter: &Interpreter,
    proc_name: &str,
    filter: impl Fn(&crate::module::ModuleKind) -> bool,
) -> Vec<HandlerTarget> {
    let modules = interpreter.program_modules();
    let mut targets = Vec::new();
    for (module_idx, module) in modules.iter().enumerate() {
        if !filter(&module.kind) {
            continue;
        }
        if let Some(target) = handlers_for_proc_in_module(interpreter, proc_name, module_idx) {
            targets.push(target);
        }
    }
    targets
}

fn handlers_in_document_like_modules(
    interpreter: &Interpreter,
    proc_name: &str,
) -> Vec<HandlerTarget> {
    handlers_in_modules(interpreter, proc_name, |kind| {
        matches!(
            kind,
            crate::module::ModuleKind::Document | crate::module::ModuleKind::Form
        )
    })
}

fn workbook_handlers(interpreter: &Interpreter, proc_name: &str) -> Vec<HandlerTarget> {
    let modules = interpreter.program_modules();
    let mut workbook_modules = Vec::new();
    let mut other_documents = Vec::new();
    for (module_idx, module) in modules.iter().enumerate() {
        if module.kind != crate::module::ModuleKind::Document {
            continue;
        }
        let Some(target) = handlers_for_proc_in_module(interpreter, proc_name, module_idx) else {
            continue;
        };
        if matches!(module.name_lower.as_str(), "thisworkbook" | "workbook") {
            workbook_modules.push(target);
        } else {
            other_documents.push(target);
        }
    }
    if workbook_modules.is_empty() {
        other_documents
    } else {
        workbook_modules.extend(other_documents);
        workbook_modules
    }
}

fn worksheet_handlers(
    interpreter: &Interpreter,
    proc_name: &str,
    sheet_name: &str,
) -> Vec<HandlerTarget> {
    let modules = interpreter.program_modules();
    let matching_sheet_modules: Vec<HandlerTarget> = modules
        .iter()
        .enumerate()
        .filter(|(_, module)| module.kind == crate::module::ModuleKind::Document)
        .filter(|(_, module)| module.name.eq_ignore_ascii_case(sheet_name))
        .filter_map(|(module_idx, _)| {
            handlers_for_proc_in_module(interpreter, proc_name, module_idx)
        })
        .collect();
    if !matching_sheet_modules.is_empty() {
        return matching_sheet_modules;
    }
    modules
        .iter()
        .enumerate()
        .filter(|(_, module)| module.kind == crate::module::ModuleKind::Document)
        .filter(|(_, module)| !matches!(module.name_lower.as_str(), "thisworkbook" | "workbook"))
        .filter_map(|(module_idx, _)| {
            handlers_for_proc_in_module(interpreter, proc_name, module_idx)
        })
        .collect()
}

impl Interpreter {
    /// Public helper used by the interpreter to dispatch an event
    /// synchronously (non-session use). For suspendable events wrap the
    /// interpreter in a [`crate::resume::VbaSession`] and call
    /// [`crate::resume::VbaSession::trigger_event`].
    ///
    /// # Errors
    ///
    /// Returns errors from the first failing handler, or typed event limit
    /// diagnostics.
    pub fn trigger_event(
        &mut self,
        event: &WorkbookEvent,
    ) -> Result<EventDispatchReport, RuntimeError> {
        self.reset_interaction();
        self.reset_run_state();
        dispatch_event_impl(self, event, &[], None)
    }

    /// Deliver an explicit chart event to one chart document module.
    /// Supply the event suffix and the numeric arguments in VBA order.
    /// The dispatcher supplies Cancel for BeforeDoubleClick and BeforeRightClick.
    ///
    /// # Errors
    /// Invalid event names, argument counts, missing modules, handler errors
    /// and event limits return a typed runtime error.
    pub fn trigger_chart_event(
        &mut self,
        module: &str,
        event: &str,
        args: &[i32],
    ) -> Result<EventDispatchReport, RuntimeError> {
        let (suffix, count, cancellable) = match event.to_ascii_lowercase().as_str() {
            "activate" => ("Activate", 0, false),
            "deactivate" => ("Deactivate", 0, false),
            "calculate" => ("Calculate", 0, false),
            "resize" => ("Resize", 0, false),
            "select" => ("Select", 3, false),
            "serieschange" => ("SeriesChange", 2, false),
            "mousedown" => ("MouseDown", 4, false),
            "mousemove" => ("MouseMove", 4, false),
            "mouseup" => ("MouseUp", 4, false),
            "beforedoubleclick" => ("BeforeDoubleClick", 3, true),
            "beforerightclick" => ("BeforeRightClick", 0, true),
            _ => return Err(RuntimeError::vba(5, "Unknown chart event")),
        };
        if args.len() != count {
            return Err(RuntimeError::vba(450, "Invalid chart event arguments"));
        }
        let mut values: Vec<_> = args.iter().copied().map(Value::Long).collect();
        if cancellable {
            values.push(Value::Bool(false));
        }
        self.reset_interaction();
        self.reset_run_state();
        dispatch_event_impl(
            self,
            &WorkbookEvent::Custom {
                name: format!("Chart_{suffix}"),
            },
            &values,
            Some((module, cancellable.then_some(count))),
        )
    }

    /// Dispatches an automatic `SheetChange` event from a macro mutation,
    /// applying the non-reentrant reentrancy guard.
    ///
    /// Handler errors, denials and suspensions reach the statement that made
    /// the change. A resumed session replays the macro and the handler.
    pub(crate) fn notify_sheet_change(
        &mut self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<(), RuntimeError> {
        if !self.program.has_sheet_change_handlers
            || !self.model.events_enabled()
            || self.event_depth > 0
        {
            return Ok(());
        }
        let event = WorkbookEvent::SheetChange {
            sheet: sheet.to_string(),
            range,
        };
        dispatch_event_impl(self, &event, &[], None).map(|_| ())
    }

    /// Dispatches an automatic `SheetCalculate` event from a recalc boundary,
    /// applying the non-reentrant reentrancy guard.
    /// Errors propagate as in [`Self::notify_sheet_change`].
    pub(crate) fn notify_sheet_calculate(&mut self, sheet: &str) -> Result<(), RuntimeError> {
        if !self.program.has_sheet_calculate_handlers
            || !self.model.events_enabled()
            || self.event_depth > 0
        {
            return Ok(());
        }
        let event = WorkbookEvent::SheetCalculate {
            sheet: sheet.to_string(),
        };
        dispatch_event_impl(self, &event, &[], None).map(|_| ())
    }

    /// Returns the last event dispatch report.
    #[must_use]
    pub fn last_event_report(&self) -> Option<&EventDispatchReport> {
        self.last_event_report.as_ref()
    }

    /// Returns the currently registered `WithEvents` sinks (for diagnostics).
    #[must_use]
    pub fn with_events_sink_count(&self) -> usize {
        self.event_sinks.len()
    }
}
