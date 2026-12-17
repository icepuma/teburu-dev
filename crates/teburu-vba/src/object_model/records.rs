use super::{Arrowhead, CellValue, RangeRef, ShapePaint, fmt};

/// Snapshot of one cell for object-model reads.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSnapshot {
    /// Cell value (formula cached value or literal value); `Empty` if blank or
    /// only a formula without cache.
    pub value: CellValue,
    /// Raw formula text (including leading `=`) when the cell contains a
    /// formula.
    pub formula: Option<String>,
}

impl CellSnapshot {
    /// Creates a snapshot with only a value.
    #[must_use]
    pub fn value(value: CellValue) -> Self {
        Self {
            value,
            formula: None,
        }
    }
}

/// Defined-name metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameInfo {
    /// Name text.
    pub name: String,
    /// Raw `RefersTo` formula/reference text.
    pub refers_to: String,
    /// Optional sheet scope.
    pub scope_sheet: Option<String>,
    /// Whether hidden.
    pub hidden: bool,
}

/// Table column metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumnInfo {
    /// Column name.
    pub name: String,
    /// 1-based column index.
    pub index: usize,
    /// Optional calculated column formula.
    pub calculated_formula: Option<String>,
    /// Optional totals row function.
    pub totals_function: Option<String>,
}

/// Table metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableInfo {
    /// Table name.
    pub name: String,
    /// Worksheet name.
    pub sheet: String,
    /// Full table reference.
    pub range: RangeRef,
    /// Whether the table has a header row.
    pub has_header: bool,
    /// Whether the table has a totals row.
    pub has_totals: bool,
    /// Columns in order.
    pub columns: Vec<TableColumnInfo>,
}

/// Deterministic in-memory V3 edit/effect record produced by a workbook host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectEffect {
    /// Stable effect category (for example `interior.set`, `validation.set`).
    pub kind: String,
    /// Deterministic target (for example `Sheet1!$A$1`).
    pub target: String,
    /// Human-readable deterministic detail.
    pub detail: String,
}

/// Interior formatting metadata for a cell/range.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InteriorFormat {
    /// Fill color value (`RGB(...)`/Excel color integer), if set.
    pub color: Option<i32>,
    /// Color index (`1..=56`, `-4142` none, `-4105` automatic), if set.
    pub color_index: Option<i32>,
    /// Pattern constant (`-4142` none or `1..=18`), if set.
    pub pattern: Option<i32>,
    /// Pattern color index, if set.
    pub pattern_color_index: Option<i32>,
}

/// Font formatting metadata for a cell/range.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FontFormat {
    /// Font family name.
    pub name: Option<String>,
    /// Font size in points (`> 0`, `<= 409`).
    pub size: Option<f64>,
    /// Bold flag.
    pub bold: Option<bool>,
    /// Italic flag.
    pub italic: Option<bool>,
    /// Underline style constant (`-4142` none, `2` single, `-4119` double, `4`, `5`).
    pub underline: Option<i32>,
    /// Strikethrough flag.
    pub strikethrough: Option<bool>,
    /// Font color.
    pub color: Option<i32>,
    /// Font color index.
    pub color_index: Option<i32>,
    /// Superscript flag.
    pub superscript: Option<bool>,
    /// Subscript flag.
    pub subscript: Option<bool>,
}

impl FontFormat {
    /// Returns the deterministic default font used when no formatting was set.
    #[must_use]
    pub fn default_style() -> Self {
        Self {
            name: Some("Calibri".to_string()),
            size: Some(11.0),
            bold: Some(false),
            italic: Some(false),
            underline: Some(-4142),
            strikethrough: Some(false),
            color: Some(0),
            color_index: Some(-4105),
            superscript: Some(false),
            subscript: Some(false),
        }
    }
}

/// Border formatting metadata for one edge of a cell/range.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BorderFormat {
    /// Line style constant (`-4142` none, `1..=13`).
    pub line_style: Option<i32>,
    /// Border weight (`1..=4`).
    pub weight: Option<i32>,
    /// Border color.
    pub color: Option<i32>,
    /// Border color index.
    pub color_index: Option<i32>,
}

/// Comment/note metadata attached to a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentInfo {
    /// Note text.
    pub text: String,
    /// Author name.
    pub author: String,
    /// Whether the note is visible.
    pub visible: bool,
}

/// Data-validation rule metadata for a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationRule {
    /// Validation type constant (`0` input-only, `1` whole, `2` decimal,
    /// `3` list, `4` date, `5` time, `6` text length, `7` custom).
    pub rule_type: i32,
    /// Operator constant (`1..=8`).
    pub operator: i32,
    /// First formula/value.
    pub formula1: String,
    /// Optional second formula/value.
    pub formula2: Option<String>,
    /// Ignore blank cells.
    pub ignore_blank: bool,
    /// Show in-cell dropdown.
    pub in_cell_dropdown: bool,
    /// Input prompt title.
    pub input_title: Option<String>,
    /// Input prompt message.
    pub input_message: Option<String>,
    /// Error dialog title.
    pub error_title: Option<String>,
    /// Error dialog message.
    pub error_message: Option<String>,
    /// Show input prompt.
    pub show_input: bool,
    /// Show error alert.
    pub show_error: bool,
    /// Error style (`0` stop, `1` warning, `2` information).
    pub error_style: i32,
}

impl Default for ValidationRule {
    fn default() -> Self {
        Self {
            rule_type: 0,
            operator: 1,
            formula1: String::new(),
            formula2: None,
            ignore_blank: true,
            in_cell_dropdown: true,
            input_title: None,
            input_message: None,
            error_title: None,
            error_message: None,
            show_input: true,
            show_error: true,
            error_style: 0,
        }
    }
}

/// Conditional-formatting rule metadata (cell-value or expression rules).
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionalFormatRule {
    /// Number of colors for a color scale.
    pub color_scale_points: Option<u8>,
    /// Rule type (1 cell value, 2 expression, 3 color scale, 4 data bar, 6 icon set).
    pub rule_type: i32,
    /// Comparison operator for cell-value rules (`1..=8`).
    pub operator: Option<i32>,
    /// First formula/value.
    pub formula1: Option<String>,
    /// Optional second formula/value.
    pub formula2: Option<String>,
    /// Whether the rule is enabled.
    pub enabled: bool,
    /// Stop evaluating lower-priority rules when true.
    pub stop_if_true: bool,
    /// Evaluation priority (1 = highest).
    pub priority: i32,
    /// Interior fill applied when matched.
    pub interior: Option<InteriorFormat>,
    /// Font applied when matched.
    pub font: Option<FontFormat>,
    /// Number format applied when matched.
    pub number_format: Option<String>,
}

/// Worksheet protection metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SheetProtection {
    /// Whether the sheet is protected.
    pub protected: bool,
    /// Optional password verifier token (never plaintext; host-defined).
    pub password: Option<String>,
    /// Protect drawing objects.
    pub drawing_objects: bool,
    /// Protect cell contents.
    pub contents: bool,
    /// Protect scenarios.
    pub scenarios: bool,
    /// UI-only protection.
    pub user_interface_only: bool,
    /// Allow formatting cells.
    pub allow_formatting_cells: bool,
    /// Allow formatting columns.
    pub allow_formatting_columns: bool,
    /// Allow formatting rows.
    pub allow_formatting_rows: bool,
    /// Allow inserting columns.
    pub allow_inserting_columns: bool,
    /// Allow inserting rows.
    pub allow_inserting_rows: bool,
    /// Allow sorting.
    pub allow_sorting: bool,
    /// Allow filtering.
    pub allow_filtering: bool,
    /// Allow using pivot tables.
    pub allow_using_pivot_tables: bool,
    /// Allow editing objects.
    pub allow_edit_objects: bool,
}

/// Workbook structure/windows protection metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkbookProtection {
    /// Protect workbook structure.
    pub structure: bool,
    /// Protect workbook windows.
    pub windows: bool,
    /// Optional password verifier token (never plaintext).
    pub password: Option<String>,
}

/// Window/view metadata for a workbook window.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    /// Window caption.
    pub caption: String,
    /// Whether the window is visible.
    pub visible: bool,
    /// Window state constant (`-4143` normal, `-4140` minimized, `-4137` maximized).
    pub window_state: i32,
    /// Freeze panes enabled.
    pub freeze_panes: bool,
    /// Split view enabled.
    pub split: bool,
    /// Horizontal split row.
    pub split_row: u32,
    /// Vertical split column.
    pub split_column: u32,
    /// Zoom percentage (`10..=400`).
    pub zoom: i32,
    /// Active sheet shown in the window.
    pub active_sheet: String,
    /// Top visible row.
    pub scroll_row: u32,
    /// Left visible column.
    pub scroll_column: u32,
    /// Active cell address on the active sheet (A1, e.g. `A1`).
    pub active_cell: String,
}

impl Default for WindowInfo {
    fn default() -> Self {
        Self {
            caption: String::new(),
            visible: true,
            window_state: -4143,
            freeze_panes: false,
            split: false,
            split_row: 0,
            split_column: 0,
            zoom: 100,
            active_sheet: String::new(),
            scroll_row: 1,
            scroll_column: 1,
            active_cell: "A1".to_string(),
        }
    }
}

/// Shape/drawing metadata record.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeInfo {
    /// Shape name.
    pub name: String,
    /// Shape type constant (for example `1` auto shape, `17` text box).
    pub shape_type: i32,
    /// Left position in points.
    pub left: f64,
    /// Top position in points.
    pub top: f64,
    /// Width in points.
    pub width: f64,
    /// Height in points.
    pub height: f64,
    /// Visibility flag.
    pub visible: bool,
    /// Z-order position.
    pub z_order_position: i32,
    /// Alternative text.
    pub alternative_text: String,
    /// Shape title.
    pub title: String,
    /// Gradient or media metadata. File identifiers never trigger I/O.
    pub fill_source: Option<super::FillSource>,
    /// Freeform vertices and curve control points.
    pub nodes: Vec<super::ShapeNode>,
    /// Interior paint.
    pub fill: ShapePaint,
    /// Outline paint.
    pub line: ShapePaint,
    /// Office line style.
    pub line_style: i32,
    /// Office line dash style.
    pub dash_style: i32,
    /// Draw the outline inside the shape boundary.
    pub inset_pen: bool,
    /// Arrowhead at the start of the line.
    pub begin_arrowhead: Arrowhead,
    /// Arrowhead at the end of the line.
    pub end_arrowhead: Arrowhead,
    /// Line weight in points.
    pub line_weight: f64,
    /// Hyperlink address, subaddress and screen tip.
    pub hyperlink: Option<(String, String, String)>,
    /// Shape text (for text-bearing shapes).
    pub text: String,
}

impl ShapeInfo {
    /// Creates a shape metadata record with deterministic defaults.
    #[must_use]
    pub fn new(name: impl Into<String>, shape_type: i32) -> Self {
        Self {
            name: name.into(),
            shape_type,
            hyperlink: None,
            fill_source: None,
            nodes: Vec::new(),
            fill: ShapePaint {
                foreground: 0xffffff,
                ..ShapePaint::default()
            },
            line: ShapePaint::default(),
            line_style: 1,
            dash_style: 1,
            inset_pen: false,
            begin_arrowhead: Arrowhead::default(),
            end_arrowhead: Arrowhead::default(),
            line_weight: 1.0,
            left: 0.0,
            top: 0.0,
            width: 100.0,
            height: 50.0,
            visible: true,
            z_order_position: 1,
            alternative_text: String::new(),
            title: String::new(),
            text: String::new(),
        }
    }
}

/// Chart metadata record.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartInfo {
    /// Chart object name.
    pub name: String,
    /// Chart type constant (for example `4` column clustered, `-4100` default).
    pub chart_type: i32,
    /// Whether the chart has a title.
    pub has_title: bool,
    /// Chart title text.
    pub title: String,
    /// Left position in points.
    pub left: f64,
    /// Top position in points.
    pub top: f64,
    /// Width in points.
    pub width: f64,
    /// Height in points.
    pub height: f64,
    /// Visibility flag.
    pub visible: bool,
    /// Worksheet and data rectangle supplied to SetSourceData.
    pub source: Option<(String, RangeRef)>,
    /// True for xlRows, false for xlColumns.
    pub plot_by_rows: bool,
    /// Series count metadata.
    pub series_count: usize,
}

impl ChartInfo {
    /// Creates an empty chart metadata record with deterministic defaults.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            chart_type: -4100,
            has_title: false,
            title: String::new(),
            left: 0.0,
            top: 0.0,
            width: 300.0,
            height: 200.0,
            visible: true,
            source: None,
            plot_by_rows: false,
            series_count: 0,
        }
    }
}

/// AutoFilter criterion for one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoFilterCriterion {
    /// 1-based field index within the filtered range.
    pub field: i32,
    /// First criteria string/value.
    pub criteria1: Option<String>,
    /// Comparison operator constant (`0` or `1..=8`).
    pub operator: Option<i32>,
    /// Optional second criteria.
    pub criteria2: Option<String>,
    /// Whether the dropdown is visible.
    pub visible_dropdown: bool,
}

/// AutoFilter state for a sheet range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoFilterInfo {
    /// Filtered range.
    pub range: RangeRef,
    /// Field criteria in application order.
    pub criteria: Vec<AutoFilterCriterion>,
}

/// One sort key for deterministic range sorting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKeySpec {
    /// 0-based column offset within the sorted range.
    pub column_offset: u32,
    /// Ascending when true, descending when false.
    pub ascending: bool,
    /// Case-sensitive text comparison when true.
    pub match_case: bool,
}

/// Typed host bridge error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// Unknown sheet name.
    UnknownSheet(String),
    /// Invalid address/reference.
    InvalidReference(String),
    /// Unsupported/structural operation.
    Unsupported(String),
    /// Invalid argument.
    InvalidArgument(String),
    /// Range exceeds configured cell limits.
    RangeTooLarge {
        /// Requested cell count.
        cells: u64,
        /// Limit.
        limit: u64,
    },
    /// Edits are blocked (for example fidelity/edit guardrails).
    EditBlocked(String),
    /// Evaluation/function failure.
    Evaluation(String),
    /// Operation cannot be represented/persisted by this host (fail closed).
    Unrepresentable(String),
}

impl HostError {
    /// Returns a stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnknownSheet(_) => "vba.object.unknown_sheet",
            Self::InvalidReference(_) => "vba.object.invalid_reference",
            Self::Unsupported(_) => "vba.object.unsupported_operation",
            Self::InvalidArgument(_) => "vba.object.invalid_argument",
            Self::RangeTooLarge { .. } => "vba.object.range_too_large",
            Self::EditBlocked(_) => "vba.object.edit_blocked",
            Self::Evaluation(_) => "vba.object.evaluation_failed",
            Self::Unrepresentable(_) => "vba.object.unrepresentable",
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSheet(sheet) => write!(formatter, "unknown worksheet '{sheet}'"),
            Self::InvalidReference(detail) => write!(formatter, "invalid reference: {detail}"),
            Self::Unsupported(detail) => write!(formatter, "unsupported: {detail}"),
            Self::InvalidArgument(detail) => write!(formatter, "invalid argument: {detail}"),
            Self::RangeTooLarge { cells, limit } => {
                write!(
                    formatter,
                    "range has {cells} cells, exceeding limit {limit}"
                )
            }
            Self::EditBlocked(detail) => write!(formatter, "edit blocked: {detail}"),
            Self::Evaluation(detail) => write!(formatter, "evaluation failed: {detail}"),
            Self::Unrepresentable(detail) => {
                write!(formatter, "unrepresentable/unpersisted host edit: {detail}")
            }
        }
    }
}

impl std::error::Error for HostError {}
