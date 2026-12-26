//! Core V2/V3 Excel object-model bridge.
//!
//! The interpreter talks to a workbook exclusively through [`WorkbookHost`].
//! The bridge provides three workbook hosts:
//!
//! - [`MemoryWorkbook`]: deterministic in-memory cells, names, tables, and
//!   minimal evaluation hooks for tests and headless scenarios.
//! - [`CoreWorkbookHost`]: operates on `teburu_core::Workbook`.
//! - [`DocumentWorkbookHost`]: operates on `teburu_core::WorkbookDocument`
//!   through its lossless `apply_a1_edit` API (never touching OOXML or
//!   `vbaProject.bin`).
//!
//! [`crate::runtime_host::RuntimeWorkbookHost`] connects the host to calculation and runtime services.
//! Structural edits (adding/removing sheets or rows) fail closed
//! until F3; formatting/validation/comments/shapes metadata is not persisted by
//! this bridge and returns typed unsupported-member diagnostics.

use crate::value::{ArrayDim, ObjectRef, Value, VbaArray, VbaType, error_number};

mod advanced_filter;
mod arena;
mod books;
mod collections;
mod comments;
mod conversion;
mod core_host;
mod dispatch;
mod document_host;
mod drawing;
mod evaluation;
mod form_controls;
mod formatting;
mod host;
mod http;
mod hyperlinks;
mod memory;
mod nodes;
pub use nodes::ShapeNode;
mod fills;
pub use fills::FillSource;
mod objects;
mod output;
mod scheduling;
pub use output::{OutputKind, OutputRequest};
mod presentation;
pub use presentation::PresentationHost;
mod properties;
mod range_methods;
mod range_properties;
mod ranges;
mod records;
mod references;
mod search_format;
mod shapes;
mod sort;
mod streams;
mod tables;
mod validation;
mod windows;
mod workbook;
mod worksheet_methods;

use dispatch::arg_string;
pub use dispatch::{call_method, collect_items, set_default_indexed};
pub use host::{MAX_BRIDGE_RANGE_CELLS, WorkbookHost};
pub use objects::{
    AdoStreamState, ApplicationState, CollectionKind, DictionaryState, FormRuntimeState,
    HostObject, RangeAxis, RangeObject, TextStreamState, XmlHttpState,
};
pub use records::{
    AutoFilterCriterion, AutoFilterInfo, BorderFormat, CellSnapshot, ChartInfo, CommentInfo,
    ConditionalFormatRule, FontFormat, HostError, InteriorFormat, NameInfo, ObjectEffect,
    ShapeInfo, SheetProtection, SortKeySpec, TableColumnInfo, TableInfo, ValidationRule,
    WindowInfo, WorkbookProtection,
};

use collections::{
    call_collection_method, collection_item, collection_positive_index, collection_value_id,
};
use comments::{
    collection_sheet, comment_object, filter_info, filter_member, filter_object,
    get_comment_member, set_comment_member,
};
pub(crate) use conversion::array_to_bytes;
use conversion::{array_to_cells, cells_to_array};
pub use conversion::{
    cell_to_display_text, cell_to_value, excel_error_to_vba, value_to_cell, vba_error_to_excel,
};
pub use core_host::CoreWorkbookHost;
pub use document_host::DocumentWorkbookHost;
use drawing::{
    get_chart_member, get_chart_record, get_shape_member, get_shape_record, set_chart_member,
    set_chart_source, set_shape_member,
};
use evaluation::{simple_evaluate, simple_worksheet_function};
use form_controls::{call_form_method, get_form_member, set_form_member};
use formatting::{
    get_border_member, get_font_member, get_interior_member, set_border_property, set_font_member,
    set_interior_member, validate_border_edge, validate_color_index, validate_error_style,
    validate_font_size, validate_pattern, validate_underline, validate_validation_operator,
    validate_validation_type,
};
use http::{call_clipboard_object, call_xmlhttp, get_xmlhttp_member, set_xmlhttp_member};
pub use memory::MemoryWorkbook;
pub use properties::{get_member, set_member};
use range_methods::{call_range_method, cell_from_row_col};
use range_properties::{
    get_range_member, r1c1_address, range_address, set_range_member, single_cell_argument,
    write_range_values,
};
pub use references::parse_range_reference;
pub(crate) use streams::MAX_STREAM_BYTES;
use streams::{
    call_ado_stream, call_dictionary, call_fso, call_text_stream, get_ado_stream_member,
    get_text_stream_member, set_ado_stream_member, set_text_stream_member,
};
use tables::{
    TOTAL_FUNCTIONS, find_name, find_table, get_list_column_member, get_list_object_member,
    get_list_row_member, get_name_member, names_in, table_data_body_range,
};
use validation::{
    get_conditional_rule, get_conditional_rules, get_validation_member, set_validation_member,
    update_conditional_rule,
};
use windows::{get_window_at, get_window_member, set_window_member, window_state};
use workbook::{
    call_application_method, call_workbook_method, call_worksheet_method, collection_len,
    get_application_member, get_collection_member, get_workbook_member, get_worksheet_member,
};
use worksheet_methods::{
    call_chart_objects_method, call_document_properties_method, call_format_conditions_method,
    call_panes_method, call_shapes_method, call_windows_method, extract_sort_column,
    method_unsupported,
};

pub use shapes::{Arrowhead, PaintHandle, ShapePaint};

pub use ranges::ProtectionFlag;
use ranges::check_size;
use std::collections::BTreeMap;
use std::fmt;

use teburu_core::{
    Cell, CellAddr, CellEdit, CellValue, DefinedName, DefinedNameScope, ExcelError, Formula,
    RangeRef, SheetId, WorkbookDocument,
};

use crate::capability::FormSpec;
use crate::forms::{FormDefinition, validate_form_response};

fn validate_shape(shape: &ShapeInfo) -> Result<(), String> {
    if shape.name.trim().is_empty() || shape.name.len() > 255 || shape.name.contains('\0') {
        return Err("shape name must be 1..=255 characters".to_string());
    }
    if !(1..=5).contains(&shape.line_style)
        || !(1..=8).contains(&shape.dash_style)
        || !shape.begin_arrowhead.valid()
        || !shape.end_arrowhead.valid()
    {
        return Err("Invalid line or arrowhead style".into());
    }
    if !shape.fill.valid()
        || !shape.line.valid()
        || !shape.line_weight.is_finite()
        || shape.line_weight < 0.0
    {
        return Err("Invalid shape color, transparency or weight".into());
    }
    if !shape.left.is_finite()
        || !shape.top.is_finite()
        || !shape.width.is_finite()
        || !shape.height.is_finite()
        || shape.width < 0.0
        || shape.height < 0.0
    {
        return Err("shape geometry must be finite and non-negative".to_string());
    }
    Ok(())
}

fn validate_chart(chart: &ChartInfo) -> Result<(), String> {
    if chart.name.trim().is_empty() || chart.name.len() > 255 || chart.name.contains('\0') {
        return Err("chart name must be 1..=255 characters".to_string());
    }
    if !chart.left.is_finite()
        || !chart.top.is_finite()
        || !chart.width.is_finite()
        || !chart.height.is_finite()
        || chart.width < 0.0
        || chart.height < 0.0
    {
        return Err("chart geometry must be finite and non-negative".to_string());
    }
    Ok(())
}

fn compare_cell_values(
    left: &CellValue,
    right: &CellValue,
    match_case: bool,
) -> std::cmp::Ordering {
    fn rank(value: &CellValue) -> u8 {
        match value {
            CellValue::Empty => 0,
            CellValue::Number(_) => 1,
            CellValue::Text(_) => 2,
            CellValue::Bool(_) => 3,
            CellValue::Error(_) => 4,
        }
    }
    let left_rank = rank(left);
    let right_rank = rank(right);
    if left_rank != right_rank {
        return left_rank.cmp(&right_rank);
    }
    match (left, right) {
        (CellValue::Number(a), CellValue::Number(b)) => {
            a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)
        }
        (CellValue::Text(a), CellValue::Text(b)) => {
            if match_case {
                a.cmp(b)
            } else {
                a.to_lowercase().cmp(&b.to_lowercase())
            }
        }
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        (CellValue::Error(a), CellValue::Error(b)) => format!("{a:?}").cmp(&format!("{b:?}")),
        _ => std::cmp::Ordering::Equal,
    }
}

fn host_error_vba(error: HostError) -> ObjectError {
    match error {
        HostError::Unrepresentable(detail) => ObjectError::Unsupported {
            code: "vba.object.unrepresentable",
            feature: "host persistence".to_string(),
            detail,
        },
        other => ObjectError::Vba {
            number: 1004,
            description: other.to_string(),
        },
    }
}

/// Object-model dispatch error.
#[derive(Debug, Clone, PartialEq)]
pub enum ObjectError {
    /// Catchable VBA runtime error.
    Vba {
        /// VBA error number.
        number: i32,
        /// Description.
        description: String,
    },
    /// Typed unsupported-member diagnostic (never catchable).
    Unsupported {
        /// Stable diagnostic code.
        code: &'static str,
        /// Member/feature name.
        feature: String,
        /// Explanation.
        detail: String,
    },
    /// Sandbox denial (never catchable).
    Denied {
        /// Stable diagnostic code.
        code: &'static str,
        /// Construct.
        construct: String,
        /// Explanation.
        detail: String,
    },
}

impl ObjectError {
    fn unsupported(feature: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::Unsupported {
            code: "vba.object.unsupported_member",
            feature: feature.into(),
            detail: detail.into(),
        }
    }

    fn denied(code: &'static str, construct: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::Denied {
            code,
            construct: construct.into(),
            detail: detail.into(),
        }
    }

    fn unsupported_code(
        code: &'static str,
        feature: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self::Unsupported {
            code,
            feature: feature.into(),
            detail: detail.into(),
        }
    }

    /// Converts to a runtime error.
    #[must_use]
    pub fn into_runtime(self) -> crate::interpreter::RuntimeError {
        match self {
            Self::Vba {
                number,
                description,
            } => crate::interpreter::RuntimeError::vba(number, description),
            Self::Unsupported {
                code,
                feature,
                detail,
            } => crate::interpreter::RuntimeError::Unsupported {
                code,
                feature,
                detail,
            },
            Self::Denied {
                code,
                construct,
                detail,
            } => crate::interpreter::RuntimeError::Denied {
                code,
                construct,
                detail,
            },
        }
    }
}

#[derive(Debug, Clone)]
struct DictIndex {
    compare_mode: i32,
    entries_len: usize,
    positions: BTreeMap<String, usize>,
}

/// Object model runtime state owned by the interpreter.
pub struct ObjectModelState {
    books: books::Books,
    services: scheduling::Services,
    output: output::OutputQueue,
    enabled: bool,
    host: Box<dyn WorkbookHost>,
    app: ApplicationState,
    visible: bool,
    window_state: i32,
    active_chart: Option<usize>,
    search: ranges::SearchOptions,
    formats: [search_format::Style; 2],
    sorts: BTreeMap<String, sort::Settings>,
    objects: Vec<Option<HostObject>>,
    free_slots: Vec<usize>,
    live_objects: usize,
    dict_indexes: BTreeMap<usize, DictIndex>,
    active_dict_slot: Option<usize>,
    forms: BTreeMap<String, FormDefinition>,
    form_state: BTreeMap<String, FormRuntimeState>,
    form_order: Vec<String>,
    creation_count: usize,
}

impl fmt::Debug for ObjectModelState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObjectModelState")
            .field("host", &self.host)
            .field("app", &self.app)
            .field("objects", &self.objects)
            .field("forms", &self.forms.keys().collect::<Vec<_>>())
            .field("form_state", &self.form_state)
            .finish()
    }
}

impl Clone for ObjectModelState {
    fn clone(&self) -> Self {
        Self {
            books: self.books.clone(),
            services: self.services.clone(),
            output: self.output.clone(),
            enabled: self.enabled,
            host: self.host.clone_box(),
            app: self.app.clone(),
            visible: self.visible,
            window_state: self.window_state,
            active_chart: self.active_chart,
            search: self.search,
            formats: self.formats.clone(),
            sorts: self.sorts.clone(),
            objects: self.objects.clone(),
            free_slots: self.free_slots.clone(),
            live_objects: self.live_objects,
            dict_indexes: self.dict_indexes.clone(),
            active_dict_slot: None,
            forms: self.forms.clone(),
            form_state: self.form_state.clone(),
            form_order: self.form_order.clone(),
            creation_count: self.creation_count,
        }
    }
}

impl Default for ObjectModelState {
    fn default() -> Self {
        Self::disabled()
    }
}

impl ObjectModelState {
    /// Creates object-model state over a workbook host.
    #[must_use]
    pub fn new(host: Box<dyn WorkbookHost>) -> Self {
        let enable_events = host.enable_events();
        Self {
            books: books::Books::default(),
            services: Default::default(),
            output: output::OutputQueue::default(),
            enabled: true,
            visible: true,
            window_state: -4143,
            active_chart: None,
            search: ranges::SearchOptions::default(),
            formats: Default::default(),
            sorts: BTreeMap::new(),
            host,
            app: ApplicationState {
                enable_events,
                ..ApplicationState::default()
            },
            objects: Vec::new(),
            free_slots: Vec::new(),
            live_objects: 0,
            dict_indexes: BTreeMap::new(),
            active_dict_slot: None,
            forms: BTreeMap::new(),
            form_state: BTreeMap::new(),
            form_order: Vec::new(),
            creation_count: 0,
        }
    }

    /// Creates an object-model state with the V2/V3 object model disabled
    /// (legacy placeholder behavior for host object names).
    #[must_use]
    pub fn disabled() -> Self {
        let mut state = Self::new(Box::new(MemoryWorkbook::default()));
        state.enabled = false;
        state
    }

    /// Returns whether object-model host names are enabled.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Enables the object model with the deterministic in-memory workbook.
    pub fn enable_default(&mut self) {
        if !self.enabled {
            *self = Self::new(Box::new(MemoryWorkbook::default()));
        }
    }

    /// Returns the workbook host.
    #[must_use]
    pub fn host(&self) -> &dyn WorkbookHost {
        self.host.as_ref()
    }

    /// Returns mutable workbook host.
    pub fn host_mut(&mut self) -> &mut dyn WorkbookHost {
        self.host.as_mut()
    }

    /// Replaces the workbook host.
    pub fn set_host(&mut self, host: Box<dyn WorkbookHost>) {
        self.enabled = true;
        self.app.enable_events = host.enable_events();
        self.active_chart = None;
        self.sorts.clear();
        self.books = books::Books::default();
        self.output = output::OutputQueue::default();
        self.host = host;
    }

    /// Returns application state.
    #[must_use]
    pub const fn application_state(&self) -> &ApplicationState {
        &self.app
    }

    /// Returns whether events are enabled (`Application.EnableEvents`).
    #[must_use]
    pub fn events_enabled(&self) -> bool {
        self.app.enable_events
    }

    /// Sets events enabled in both application state and bridge.
    pub fn set_events_enabled(&mut self, enabled: bool) {
        self.app.enable_events = enabled;
        self.host.set_enable_events(enabled);
    }

    /// Installs parsed form definitions.
    pub fn set_forms(&mut self, forms: Vec<FormDefinition>) {
        self.forms.clear();
        self.form_state.clear();
        self.form_order.clear();
        for definition in forms {
            let key = definition.name.to_ascii_lowercase();
            if !self.forms.contains_key(&key) {
                self.form_order.push(key.clone());
            }
            self.forms.insert(key, definition);
        }
        self.form_order.sort();
    }

    /// Returns form definitions in deterministic order.
    #[must_use]
    pub fn forms(&self) -> Vec<&FormDefinition> {
        self.form_order
            .iter()
            .filter_map(|key| self.forms.get(key))
            .collect()
    }

    /// Returns a form definition by name (ASCII case-insensitive).
    #[must_use]
    pub fn form(&self, name: &str) -> Option<&FormDefinition> {
        self.forms.get(&name.to_ascii_lowercase())
    }

    /// Returns a clone of the form spec.
    #[must_use]
    pub fn form_spec(&self, name: &str) -> Option<FormSpec> {
        self.form(name).map(|definition| definition.spec.clone())
    }

    /// Returns runtime state for a form.
    #[must_use]
    pub fn form_state(&self, name: &str) -> Option<&FormRuntimeState> {
        self.form_state.get(&name.to_ascii_lowercase())
    }

    /// Returns mutable runtime state for a form, creating it if needed.
    pub fn form_state_mut(&mut self, name: &str) -> &mut FormRuntimeState {
        self.form_state
            .entry(name.to_ascii_lowercase())
            .or_default()
    }

    /// Validates and applies a form submission, returning normalized values
    /// and changed field names.
    ///
    /// # Errors
    ///
    /// Returns `(code, message)` for unknown forms or invalid responses.
    #[expect(
        clippy::type_complexity,
        reason = "type mirrors the underlying DTO/collection shape"
    )]
    pub fn apply_form_response(
        &mut self,
        name: &str,
        response: &crate::capability::FormResponse,
    ) -> Result<(BTreeMap<String, String>, Vec<String>), (&'static str, String)> {
        let Some(definition) = self.forms.get(&name.to_ascii_lowercase()) else {
            return Err((
                "vba.forms.unknown_form",
                format!("form '{name}' is not defined"),
            ));
        };
        let validated = validate_form_response(&definition.spec, response)?;
        let state = self
            .form_state
            .entry(name.to_ascii_lowercase())
            .or_default();
        state.visible = false;
        if response.cancelled {
            // Cancelling preserves values set by Initialize/handlers.
            return Ok((state.values.clone(), Vec::new()));
        }
        state.values = validated.values.clone();
        Ok((validated.values, validated.changed_fields))
    }

    /// Allocates a new host-object slot, reusing reclaimed slots when present.
    pub fn alloc(&mut self, object: HostObject) -> usize {
        self.live_objects = self.live_objects.saturating_add(1);
        if let Some(index) = self.free_slots.pop() {
            self.objects[index] = Some(object);
            self.dict_indexes.remove(&index);
            return index;
        }
        let index = self.objects.len();
        self.objects.push(Some(object));
        index
    }

    /// Bumps the host-object creation counter (limits enforced in interpreter).
    pub fn count_creation(&mut self) -> usize {
        self.creation_count += 1;
        self.creation_count
    }

    /// Returns a host object by slot.
    #[must_use]
    pub fn object(&self, index: usize) -> Option<&HostObject> {
        self.objects.get(index).and_then(Option::as_ref)
    }

    /// Returns the live objects that the macro created.
    pub(crate) fn objects(&self) -> impl Iterator<Item = &HostObject> {
        self.objects.iter().flatten()
    }

    /// Returns a mutable host object by slot.
    pub fn object_mut(&mut self, index: usize) -> Option<&mut HostObject> {
        self.objects.get_mut(index).and_then(Option::as_mut)
    }

    /// Allocates a range object for a sheet/range.
    pub fn alloc_range(&mut self, sheet: &str, range: RangeRef) -> ObjectRef {
        let index = self.alloc(HostObject::Range(RangeObject::new(sheet, range)));
        ObjectRef::HostObject(index)
    }

    /// Allocates a worksheet object.
    pub fn alloc_worksheet(&mut self, sheet: &str) -> ObjectRef {
        let index = self.alloc(HostObject::Worksheet {
            name: sheet.to_string(),
        });
        ObjectRef::HostObject(index)
    }

    /// Allocates a collection object.
    pub fn alloc_collection(&mut self, kind: CollectionKind) -> ObjectRef {
        let index = self.alloc(HostObject::Collection {
            kind,
            sheet: None,
            table: None,
            areas: Vec::new(),
            area_sheet: None,
        });
        ObjectRef::HostObject(index)
    }

    pub(crate) fn active_chart(&self) -> Value {
        Value::Object(self.active_chart.map(ObjectRef::HostObject))
    }

    fn deselect_chart(&mut self, sheet: &str, name: &str) {
        if let Some(HostObject::Chart {
            sheet: owner,
            name: active,
        }) = self.active_chart.and_then(|id| self.object(id))
            && owner.eq_ignore_ascii_case(sheet)
            && active.eq_ignore_ascii_case(name)
        {
            self.active_chart = None;
        }
    }

    /// Resolves the active sheet name, falling back to the first sheet.
    #[must_use]
    pub fn active_sheet_name(&self) -> String {
        let active = self.host.active_sheet();
        if !active.is_empty() && self.host.sheet_names().iter().any(|name| name == &active) {
            active
        } else {
            self.host
                .sheet_names()
                .into_iter()
                .next()
                .unwrap_or_else(|| "Sheet1".to_string())
        }
    }

    /// Resolves a sheet name (case-insensitive) or returns `None`.
    #[must_use]
    pub fn resolve_sheet(&self, name: &str) -> Option<String> {
        self.host
            .sheet_names()
            .into_iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(name))
    }
}

/// One call argument supplied to host-object dispatch.
#[derive(Debug, Clone, PartialEq)]
pub struct CallArg {
    /// Optional named-argument identifier.
    pub name: Option<String>,
    /// Argument value (`None` = omitted).
    pub value: Option<Value>,
}

impl CallArg {
    /// Positional argument.
    #[must_use]
    pub fn positional(value: Value) -> Self {
        Self {
            name: None,
            value: Some(value),
        }
    }

    /// Omitted argument.
    #[must_use]
    pub fn omitted() -> Self {
        Self {
            name: None,
            value: None,
        }
    }

    /// Named argument.
    #[must_use]
    pub fn named(name: impl Into<String>, value: Option<Value>) -> Self {
        Self {
            name: Some(name.into()),
            value,
        }
    }

    /// Returns the value if present.
    #[must_use]
    pub fn present(&self) -> Option<&Value> {
        self.value.as_ref()
    }
}

/// Binds positional/named/omitted arguments to a method parameter list.
///
/// # Errors
///
/// Returns a VBA error for unknown names, duplicate bindings, too many
/// arguments, or a missing required argument.
pub fn bind_args(
    method: &str,
    params: &[&str],
    required: usize,
    args: &[CallArg],
) -> Result<Vec<Option<Value>>, ObjectError> {
    let mut bound: Vec<Option<Value>> = vec![None; params.len()];
    let mut seen = vec![false; params.len()];
    let mut next_positional = 0usize;
    for arg in args {
        if let Some(name) = &arg.name {
            let Some(index) = params
                .iter()
                .position(|param| param.eq_ignore_ascii_case(name))
            else {
                return Err(ObjectError::Vba {
                    number: error_number::NAMED_ARGUMENT_NOT_FOUND,
                    description: format!("{method} has no named argument '{name}'"),
                });
            };
            if seen[index] {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: format!("argument '{name}' supplied more than once"),
                });
            }
            seen[index] = true;
            bound[index] = arg.value.clone();
        } else {
            while next_positional < params.len() && seen[next_positional] {
                next_positional += 1;
            }
            if arg.value.is_none() && next_positional >= params.len() {
                break;
            }
            if next_positional >= params.len() {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: format!("{method} accepts at most {} arguments", params.len()),
                });
            }
            seen[next_positional] = true;
            bound[next_positional] = arg.value.clone();
            next_positional += 1;
        }
    }
    if args.is_empty() {
        if required > 0 {
            return Err(ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: format!("{method} requires {required} argument(s)"),
            });
        }
        return Ok(bound);
    }
    for index in 0..required {
        if bound[index].is_none() && !seen[index] {
            return Err(ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: format!("{method} requires argument '{}'", params[index]),
            });
        }
    }
    Ok(bound)
}

/// Converts a `Value` to a string using VBA string coercion rules.
fn value_to_string(value: &Value) -> Result<String, ObjectError> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Empty => Ok(String::new()),
        other => other.to_vba_string().map_err(|err| ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: err.to_string(),
        }),
    }
}

fn value_to_f64(value: &Value) -> Result<f64, ObjectError> {
    value
        .to_f64()
        .map_err(|error| vba_error(error.number, error.message))
}

fn value_to_i64(value: &Value) -> Result<i64, ObjectError> {
    value
        .to_rounded_i64(i128::from(i32::MIN), i128::from(i32::MAX))
        .map_err(|err| ObjectError::Vba {
            number: error_number::TYPE_MISMATCH,
            description: err.to_string(),
        })
}

fn value_truthy(value: &Value) -> Result<bool, ObjectError> {
    value.to_bool().map_err(|err| ObjectError::Vba {
        number: error_number::TYPE_MISMATCH,
        description: err.to_string(),
    })
}

fn collection_member_with_args(
    state: &mut ObjectModelState,
    kind: CollectionKind,
    sheet: Option<String>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let collection = HostObject::Collection {
        kind,
        sheet,
        table: None,
        areas: Vec::new(),
        area_sheet: None,
    };
    if args.is_empty() {
        let index = state.alloc(collection);
        return Ok(Value::Object(Some(ObjectRef::HostObject(index))));
    }
    call_collection_method(state, &collection, kind, None, args)
}

fn call_worksheet_function(
    state: &mut ObjectModelState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let Some(name) = name else {
        return Err(ObjectError::Vba {
            number: 5,
            description: "WorksheetFunction requires a function name".to_string(),
        });
    };
    let mut cell_args = Vec::new();
    for arg in args {
        let Some(value) = &arg.value else {
            continue;
        };
        match value {
            Value::Array(_) => {
                let cells = array_to_cells(value)?;
                for row in cells {
                    for item in row {
                        cell_args.push(value_to_cell(&item)?);
                    }
                }
            }
            scalar => cell_args.push(value_to_cell(scalar)?),
        }
    }
    let result = state
        .host
        .worksheet_function(name, &cell_args)
        .map_err(|error| match error {
            HostError::Unsupported(detail) => ObjectError::Unsupported {
                code: "vba.object.worksheet_function_unavailable",
                feature: format!("WorksheetFunction.{name}"),
                detail,
            },
            other => host_error_vba(other),
        })?;
    Ok(cell_to_value(&result))
}

fn vba_error(number: i32, description: impl Into<String>) -> ObjectError {
    ObjectError::Vba {
        number,
        description: description.into(),
    }
}

fn document_property_names(state: &ObjectModelState) -> Result<Vec<String>, ObjectError> {
    Ok(state
        .host
        .document_properties()
        .map_err(host_error_vba)?
        .into_keys()
        .collect())
}

fn auto_filter_pane_count(info: &WindowInfo) -> usize {
    if info.freeze_panes || (info.split_row > 0 && info.split_column > 0) {
        4
    } else if info.split_row > 0 || info.split_column > 0 {
        2
    } else {
        1
    }
}

impl ObjectModelState {
    /// Reads a VFS file through the optional embedded VFS hook used by
    /// `ADODB.Stream.LoadFromFile`.
    fn read_vfs_file(&mut self, path: &str) -> Result<Vec<u8>, HostError> {
        let _ = path;
        Err(HostError::Unsupported(
            "ADODB.Stream.LoadFromFile requires the VFS bridge".to_string(),
        ))
    }

    /// Writes a VFS file through the optional embedded VFS hook used by
    /// `ADODB.Stream.SaveToFile`.
    fn write_vfs_file(&mut self, path: &str, data: &[u8], append: bool) -> Result<(), HostError> {
        let _ = (path, data, append);
        Err(HostError::Unsupported(
            "ADODB.Stream.SaveToFile requires the VFS bridge".to_string(),
        ))
    }
}
