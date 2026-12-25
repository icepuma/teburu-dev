use super::{BTreeMap, PaintHandle, RangeRef, Value};

/// Axis view for `Range.Rows` / `Range.Columns`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeAxis {
    /// The range itself.
    None,
    /// Rows of the range (`Range.Rows`).
    Rows,
    /// Columns of the range (`Range.Columns`).
    Columns,
}

/// Range object state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeObject {
    /// Worksheet name.
    pub sheet: String,
    /// Areas (`Range` with comma-separated areas or multiple areas).
    pub areas: Vec<RangeRef>,
    /// Axis view.
    pub axis: RangeAxis,
}

impl RangeObject {
    /// Creates a single-area range.
    #[must_use]
    pub fn new(sheet: impl Into<String>, range: RangeRef) -> Self {
        Self {
            sheet: sheet.into(),
            areas: vec![range],
            axis: RangeAxis::None,
        }
    }

    /// Primary (first) area.
    #[must_use]
    pub fn primary(&self) -> RangeRef {
        self.areas[0]
    }
}

/// Collection kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    /// `Application.Workbooks`.
    Workbooks,
    /// `Workbook.Worksheets`.
    Worksheets,
    /// `Workbook.Sheets` (all sheet kinds).
    Sheets,
    /// `Workbook.Names`.
    Names,
    /// `Worksheet.ListObjects`.
    ListObjects,
    /// `ListObject.ListColumns`.
    ListColumns,
    /// `ListObject.ListRows`.
    ListRows,
    /// Notes attached to cells on one worksheet.
    Comments,
    /// Columns of an AutoFilter range, including inactive fields.
    Filters,
    /// `Range.Areas`.
    Areas,
}

/// Host object variants owned by [`super::ObjectModelState`].
#[derive(Debug, Clone, PartialEq)]
pub enum HostObject {
    /// `Application`.
    Application,
    /// Application.FindFormat or ReplaceFormat and their style properties.
    SearchFormat {
        /// True for ReplaceFormat.
        replace: bool,
        /// Interior, Font or the root format.
        part: &'static str,
    },
    /// Active/this workbook.
    Workbook,
    /// Handle in a separate in-memory workbook.
    OtherBook {
        /// Workbook slot.
        book: usize,
        /// Object slot within that workbook.
        slot: usize,
    },
    /// Selected worksheets, kept in worksheet order.
    SelectedSheets(Vec<String>),
    /// Collection.
    Collection {
        /// Collection kind.
        kind: CollectionKind,
        /// Optional sheet filter for `ListObjects`.
        sheet: Option<String>,
        /// Optional table name for `ListColumns`/`ListRows`.
        table: Option<String>,
        /// Optional areas for `Areas`.
        areas: Vec<RangeRef>,
        /// Sheet name for `Areas`.
        area_sheet: Option<String>,
    },
    /// `Worksheet`.
    Worksheet {
        /// Sheet name.
        name: String,
    },
    /// `Range`.
    Range(RangeObject),
    /// `Name` object.
    Name {
        /// Name text.
        name: String,
        /// Local worksheet or None for a workbook name.
        scope: Option<String>,
    },
    /// `ListObject`.
    ListObject {
        /// Table name.
        name: String,
    },
    /// `ListColumn`.
    ListColumn {
        /// Table name.
        table: String,
        /// 1-based column index.
        index: usize,
    },
    /// `ListRow`.
    ListRow {
        /// Table name.
        table: String,
        /// 1-based row index inside the data body.
        index: usize,
    },
    /// `WorksheetFunction`.
    WorksheetFunction,
    /// `Scripting.Dictionary`.
    Dictionary(DictionaryState),
    /// `Scripting.FileSystemObject`.
    FileSystemObject,
    /// `FileSystemObject` text stream handle.
    TextStream(TextStreamState),
    /// `ADODB.Stream`.
    AdoStream(AdoStreamState),
    /// `XMLHTTP` / `ServerXMLHTTP` / `WinHttpRequest` object.
    XmlHttp(XmlHttpState),
    /// `Clipboard` / `DataObject` host object.
    ClipboardObject,
    /// `UserForm` instance object.
    Form {
        /// Form name.
        name: String,
    },
    /// `Range.Interior` formatting object.
    Interior {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
    },
    /// `Range.Font` formatting object.
    Font {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
    },
    /// `Range.Borders` collection/object.
    Borders {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
    },
    /// One border edge (`Range.Borders(edge)`).
    Border {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
        /// Edge constant (7..=12, 5, 6).
        edge: i32,
    },
    /// `Range.Validation` object.
    Validation {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
    },
    /// `Range.FormatConditions` collection.
    FormatConditions {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
    },
    /// One `FormatCondition` rule object.
    FormatCondition {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
        /// 1-based rule index.
        index: usize,
    },
    /// `FormatCondition.Interior` formatting object.
    FormatConditionInterior {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
        /// 1-based rule index.
        index: usize,
    },
    /// `FormatCondition.Font` formatting object.
    FormatConditionFont {
        /// Worksheet name.
        sheet: String,
        /// Target range.
        range: RangeRef,
        /// 1-based rule index.
        index: usize,
    },
    /// `Range.Comment` note object.
    Comment {
        /// Worksheet name.
        sheet: String,
        /// Single-cell range.
        range: RangeRef,
    },
    /// A one-based field in a worksheet AutoFilter.
    Filter {
        /// Worksheet name.
        sheet: String,
        /// Field number relative to the filtered range.
        field: i32,
    },
    /// Worksheet sort settings.
    Sort {
        /// Worksheet name.
        sheet: String,
    },
    /// Ordered sort keys for one worksheet.
    SortFields {
        /// Worksheet name.
        sheet: String,
    },
    /// A sort key. Its identity survives priority changes.
    SortField {
        /// Worksheet name.
        sheet: String,
        /// Original object slot.
        id: usize,
    },
    /// `Worksheet.AutoFilter` metadata object.
    AutoFilter {
        /// Worksheet name.
        sheet: String,
    },
    /// `Application.Windows` / `Workbook.Windows` collection.
    Windows,
    /// Workbook window object.
    Window {
        /// 0-based window index.
        index: usize,
    },
    /// `Window.Panes` collection.
    Panes {
        /// 0-based window index.
        window_index: usize,
    },
    /// One pane in a window.
    Pane {
        /// 0-based window index.
        window_index: usize,
        /// 0-based pane index.
        index: usize,
    },
    /// `Worksheet.Shapes` collection.
    Shapes {
        /// Worksheet name.
        sheet: String,
    },
    /// Ordered selection of shapes.
    ShapeRange {
        /// Worksheet name.
        sheet: String,
        /// Selected shape names.
        names: Vec<String>,
    },
    /// A shape's line, fill or color.
    ShapePaint(PaintHandle),
    /// Freeform node collection or an indexed node.
    Nodes {
        /// Owning sheet.
        sheet: String,
        /// Freeform shape.
        name: String,
        /// Zero-based index, absent for the collection.
        index: Option<usize>,
    },
    /// One shape/drawing metadata object.
    Shape {
        /// Worksheet name.
        sheet: String,
        /// Shape name.
        name: String,
    },
    /// Shape link, or the sheet collection when the shape name is absent.
    Hyperlink {
        /// Owner worksheet.
        sheet: String,
        /// Anchor shape.
        name: Option<String>,
    },
    /// Shape text-frame metadata (`Shape.TextFrame`).
    ShapeTextFrame {
        /// Worksheet name.
        sheet: String,
        /// Shape name.
        name: String,
    },
    /// `Worksheet.ChartObjects` collection.
    ChartObjects {
        /// Worksheet name.
        sheet: String,
    },
    /// One chart object metadata handle.
    ChartObject {
        /// Worksheet name.
        sheet: String,
        /// Chart object name.
        name: String,
    },
    /// Chart metadata object (`ChartObject.Chart`).
    Chart {
        /// Worksheet name.
        sheet: String,
        /// Chart object name.
        name: String,
    },
    /// `Chart.ChartTitle` metadata object.
    ChartTitle {
        /// Worksheet name.
        sheet: String,
        /// Chart object name.
        name: String,
    },
    /// `Workbook.BuiltinDocumentProperties` collection.
    DocumentProperties,
    /// One built-in document property.
    DocumentProperty {
        /// Property name (for example `Title`).
        name: String,
    },
    /// Host-provided external object capability (registered factory result).
    External {
        /// Registered ProgID.
        prog_id: String,
        /// Opaque host handle.
        handle: String,
        /// String properties exposed by the host.
        properties: BTreeMap<String, String>,
    },
}

/// Ordered key/value dictionary state (`Scripting.Dictionary`).
#[derive(Debug, Clone, PartialEq)]
pub struct DictionaryState {
    /// Your entries in insertion order: `(key, item)`.
    pub entries: Vec<(String, Value)>,
    /// Key comparison mode: `0` binary, `1` text (case-insensitive).
    pub compare_mode: i32,
    /// Maximum entries allowed.
    pub max_entries: usize,
}

impl Default for DictionaryState {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            compare_mode: 0,
            max_entries: 10_000,
        }
    }
}

impl DictionaryState {
    pub(super) fn key_matches(&self, left: &str, right: &str) -> bool {
        if self.compare_mode == 1 {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    }

    pub(super) fn position(&self, key: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|(existing, _)| self.key_matches(existing, key))
    }
}

/// `TextStream` state opened through `FileSystemObject` over the VFS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextStreamState {
    /// Virtual path.
    pub path: String,
    /// Buffered content.
    pub content: Vec<u8>,
    /// Read/write cursor.
    pub position: usize,
    /// Whether opened for reading (`ForReading = 1`) or writing (`2`/`8`).
    pub mode: i32,
    /// Whether modified content is flushed on close.
    pub dirty: bool,
    /// Whether the stream is closed.
    pub closed: bool,
}

/// `ADODB.Stream` state (blob-backed; optional VFS load/save).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoStreamState {
    /// Buffered bytes.
    pub data: Vec<u8>,
    /// Cursor position.
    pub position: usize,
    /// `Type`: 1 binary or 2 text.
    pub stream_type: i32,
    /// Charset name (only UTF-8/ASCII supported deterministically).
    pub charset: String,
    /// Whether open.
    pub open: bool,
}

impl Default for AdoStreamState {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            position: 0,
            stream_type: 1,
            charset: "utf-8".to_string(),
            open: true,
        }
    }
}

/// XMLHTTP/WinHttp host object state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlHttpState {
    /// Registered ProgID used to create the object.
    pub prog_id: String,
    /// HTTP method (default GET).
    pub method: String,
    /// Request URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Request body.
    pub body: Option<Vec<u8>>,
    /// Timeout override in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Last response status.
    pub status: u16,
    /// Last response status text.
    pub status_text: String,
    /// Last response headers.
    pub response_headers: BTreeMap<String, String>,
    /// Last response body.
    pub response_body: Vec<u8>,
}

impl XmlHttpState {
    /// Creates a new empty request object.
    #[must_use]
    pub fn new(prog_id: impl Into<String>) -> Self {
        Self {
            prog_id: prog_id.into(),
            method: "GET".to_string(),
            url: String::new(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            status: 0,
            status_text: String::new(),
            response_headers: BTreeMap::new(),
            response_body: Vec::new(),
        }
    }
}

/// Application-level mutable state.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationState {
    /// `EnableEvents` flag.
    pub enable_events: bool,
    /// `ScreenUpdating` flag (no rendering; stored for parity).
    pub screen_updating: bool,
    /// `DisplayAlerts` flag (no UI; stored for parity).
    pub display_alerts: bool,
    /// `Interactive` flag.
    pub interactive: bool,
    /// `StatusBar` text.
    pub status_bar: String,
    /// `Excel` version string reported by the deterministic host.
    pub version: String,
}

impl Default for ApplicationState {
    fn default() -> Self {
        Self {
            enable_events: true,
            screen_updating: true,
            display_alerts: true,
            interactive: true,
            status_bar: String::new(),
            version: "16.0".to_string(),
        }
    }
}

/// Form runtime state (loaded/visible/initialized/values).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormRuntimeState {
    /// Whether `Load`/first show initialized the form.
    pub initialized: bool,
    /// Whether currently shown.
    pub visible: bool,
    /// Last submitted values.
    pub values: BTreeMap<String, String>,
}
