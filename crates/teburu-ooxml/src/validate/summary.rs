use super::{
    BTreeMap, BTreeSet, CalcMode, CellAddr, CellValue, DateSystem, DefinedNameScope,
    ExternalTargetMode, FormulaKind, Limits, OoxmlPackage, OoxmlResult, SheetKind, SheetVisibility,
    Workbook, WorkbookDocument, import_workbook,
};

/// Normalized formula description inside a cell summary.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaSnapshot {
    /// Raw formula text as stored in OOXML (without a leading `<f>` wrapper).
    pub raw_text: String,
    /// Formula form (normal/shared/array/data-table/dynamic-array).
    pub kind: FormulaKind,
    /// Optional cached result value.
    pub cached_value: Option<CellValue>,
}

/// Normalized cell summary. Logical identity is `(sheet name, address)`; sheet
/// IDs derived from mutable workbook XML are intentionally excluded so
/// re-import after `calcPr` patching still compares equal.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSnapshot {
    /// Cell address.
    pub addr: CellAddr,
    /// Scalar value for value cells (`None` for formula cells).
    pub value: Option<CellValue>,
    /// Formula description for formula cells (`None` for value cells).
    pub formula: Option<FormulaSnapshot>,
    /// Style index (`s` attribute), if present.
    pub style_index: Option<u32>,
    /// Cell metadata index (`cm` attribute), if present.
    pub metadata_cm: Option<u32>,
    /// Value metadata index (`vm` attribute), if present.
    pub metadata_vm: Option<u32>,
}

/// Normalized sheet summary in workbook tab order.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetSnapshot {
    /// Sheet name (case-preserving).
    pub name: String,
    /// Sheet kind.
    pub kind: SheetKind,
    /// Visibility state.
    pub visibility: SheetVisibility,
    /// Cells in deterministic row-major address order.
    pub cells: Vec<CellSnapshot>,
}

impl SheetSnapshot {
    /// Returns the stored cell count.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Looks up a cell by address.
    #[must_use]
    pub fn cell(&self, addr: CellAddr) -> Option<&CellSnapshot> {
        self.cells.iter().find(|cell| cell.addr == addr)
    }
}

/// Normalized defined-name summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedNameSnapshot {
    /// Defined name text.
    pub name: String,
    /// Sheet scope name, or `None` for workbook-scoped names.
    pub scope_sheet: Option<String>,
    /// Hidden flag.
    pub hidden: bool,
    /// Built-in `_xlnm.*` flag.
    pub builtin: bool,
    /// Raw `refers_to` text.
    pub refers_to: String,
    /// Optional comment.
    pub comment: Option<String>,
}

/// Normalized table column summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumnSnapshot {
    /// Column id.
    pub id: u32,
    /// Column name.
    pub name: String,
    /// Totals-row aggregation function name, if any.
    pub totals_row_function: Option<String>,
    /// Totals-row label, if any.
    pub totals_row_label: Option<String>,
    /// Calculated-column formula raw text, if any.
    pub calculated_column_formula: Option<String>,
}

/// Normalized table (`ListObject`) summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSnapshot {
    /// Table id.
    pub id: u32,
    /// Table name.
    pub name: String,
    /// Owning sheet name.
    pub sheet: String,
    /// Table reference range in A1 notation.
    pub reference: String,
    /// Header-row count.
    pub header_row_count: u32,
    /// Totals-row count.
    pub totals_row_count: u32,
    /// Columns in order.
    pub columns: Vec<TableColumnSnapshot>,
}

/// Normalized external-link summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalLinkSnapshot {
    /// 1-based external link index.
    pub index: u32,
    /// External workbook target text.
    pub target: String,
    /// Relationship id, if present.
    pub relationship_id: Option<String>,
    /// Explicit target mode, if present.
    pub target_mode: Option<ExternalTargetMode>,
    /// Cached sheet names.
    pub sheet_names: Vec<String>,
}

/// Normalized calculation settings summary.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcSettingsSnapshot {
    /// Calculation mode.
    pub mode: CalcMode,
    /// Iterative calculation enabled.
    pub iterate: bool,
    /// Iteration count.
    pub iterate_count: u32,
    /// Iteration maximum change.
    pub iterate_delta: f64,
    /// Full recalculation on load flag.
    pub full_calc_on_load: bool,
    /// Workbook date system.
    pub date_system: DateSystem,
}

/// Normalized semantic workbook summary used for snapshot and diff checks.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookSummary {
    /// Calculation settings and date system.
    pub calc_settings: CalcSettingsSnapshot,
    /// Sheets in workbook tab order.
    pub sheets: Vec<SheetSnapshot>,
    /// Defined names sorted by scope then case-insensitive name.
    pub defined_names: Vec<DefinedNameSnapshot>,
    /// Tables sorted by case-insensitive name then id.
    pub tables: Vec<TableSnapshot>,
    /// External links sorted by index.
    pub external_links: Vec<ExternalLinkSnapshot>,
}

impl WorkbookSummary {
    /// Returns the total stored cell count across all sheets.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.sheets.iter().map(SheetSnapshot::cell_count).sum()
    }

    /// Returns the number of formula cells across all sheets.
    #[must_use]
    pub fn formula_count(&self) -> usize {
        self.sheets
            .iter()
            .flat_map(|sheet| sheet.cells.iter())
            .filter(|cell| cell.formula.is_some())
            .count()
    }

    /// Looks up a sheet by name (exact, case-sensitive normalized snapshot
    /// identity).
    #[must_use]
    pub fn sheet(&self, name: &str) -> Option<&SheetSnapshot> {
        self.sheets.iter().find(|sheet| sheet.name == name)
    }
}

/// Produces a normalized semantic summary from an imported [`Workbook`].
#[must_use]
pub fn summarize_workbook(workbook: &Workbook) -> WorkbookSummary {
    let sheet_names: BTreeMap<_, _> = workbook
        .sheets()
        .iter()
        .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned()))
        .collect();

    let sheets = workbook
        .sheets()
        .iter()
        .map(|sheet| {
            let cells = sheet
                .data()
                .iter_compact()
                .map(|(addr, cell)| CellSnapshot {
                    addr,
                    value: cell.value().cloned(),
                    formula: cell.formula().map(|formula| FormulaSnapshot {
                        raw_text: formula.raw_text().to_owned(),
                        kind: formula.kind(),
                        cached_value: formula.cached_value().cloned(),
                    }),
                    style_index: cell.style_index(),
                    metadata_cm: cell.metadata_cm(),
                    metadata_vm: cell.metadata_vm(),
                })
                .collect();
            SheetSnapshot {
                name: sheet.name().as_str().to_owned(),
                kind: sheet.kind(),
                visibility: sheet.visibility(),
                cells,
            }
        })
        .collect();

    let mut defined_names: Vec<DefinedNameSnapshot> = workbook
        .defined_names()
        .iter()
        .map(|defined| DefinedNameSnapshot {
            name: defined.name().to_owned(),
            scope_sheet: match defined.scope() {
                DefinedNameScope::Workbook => None,
                DefinedNameScope::Sheet(id) => Some(
                    sheet_names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string()),
                ),
            },
            hidden: defined.is_hidden(),
            builtin: defined.is_builtin(),
            refers_to: defined.refers_to().to_owned(),
            comment: defined.comment().map(str::to_owned),
        })
        .collect();
    defined_names.sort_by(|left, right| {
        left.scope_sheet
            .cmp(&right.scope_sheet)
            .then_with(|| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
            })
            .then_with(|| left.name.cmp(&right.name))
    });

    let mut tables: Vec<TableSnapshot> = workbook
        .tables()
        .iter()
        .map(|table| TableSnapshot {
            id: table.id(),
            name: table.name().to_owned(),
            sheet: sheet_names
                .get(table.sheet())
                .cloned()
                .unwrap_or_else(|| table.sheet().to_string()),
            reference: table.reference().to_string(),
            header_row_count: table.header_row_count(),
            totals_row_count: table.totals_row_count(),
            columns: table
                .columns()
                .iter()
                .map(|column| TableColumnSnapshot {
                    id: column.id(),
                    name: column.name().to_owned(),
                    totals_row_function: column.totals_row_function().map(str::to_owned),
                    totals_row_label: column.totals_row_label().map(str::to_owned),
                    calculated_column_formula: column
                        .calculated_column_formula()
                        .map(|formula| formula.raw_text().to_owned()),
                })
                .collect(),
        })
        .collect();
    tables.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });

    let mut external_links: Vec<ExternalLinkSnapshot> = workbook
        .external_links()
        .iter()
        .map(|link| ExternalLinkSnapshot {
            index: link.index(),
            target: link.book().target().to_owned(),
            relationship_id: link.book().relationship_id().map(str::to_owned),
            target_mode: link.book().target_mode(),
            sheet_names: link.book().sheet_names().to_vec(),
        })
        .collect();
    external_links.sort_by_key(|link| link.index);

    let settings = workbook.calc_settings();
    WorkbookSummary {
        calc_settings: CalcSettingsSnapshot {
            mode: settings.mode(),
            iterate: settings.iterate(),
            iterate_count: settings.iterate_count(),
            iterate_delta: settings.iterate_delta(),
            full_calc_on_load: settings.full_calc_on_load(),
            date_system: settings.date_system(),
        },
        sheets,
        defined_names,
        tables,
        external_links,
    }
}

/// Section of a [`SummaryChange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SummarySection {
    /// Calculation settings.
    CalcSettings,
    /// Sheet metadata (kind/visibility/order membership).
    Sheet,
    /// Sheet cell (value/formula/style/metadata).
    Cell,
    /// Defined name.
    DefinedName,
    /// Table.
    Table,
    /// External link.
    ExternalLink,
}

impl SummarySection {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CalcSettings => "calc_settings",
            Self::Sheet => "sheet",
            Self::Cell => "cell",
            Self::DefinedName => "defined_name",
            Self::Table => "table",
            Self::ExternalLink => "external_link",
        }
    }
}

/// Kind of semantic summary change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SummaryChangeKind {
    /// Entity exists only in the after summary.
    Added,
    /// Entity exists only in the before summary.
    Removed,
    /// Entity exists in both summaries with different content.
    Changed,
}

impl SummaryChangeKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }
}

/// One deterministic difference between two normalized workbook summaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryChange {
    /// Section containing the change.
    pub section: SummarySection,
    /// Stable logical key (for example `Sheet1!A1`, `Sheet1`, `Table1`,
    /// `defined:Sheet1:LocalName`, `external_link:1`, `calc_settings`).
    pub key: String,
    /// Change kind.
    pub kind: SummaryChangeKind,
    /// Optional human-readable detail.
    pub detail: Option<String>,
}

/// Deterministic semantic diff between two [`WorkbookSummary`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkbookSummaryDiff {
    /// Changes in deterministic section/key order.
    pub changes: Vec<SummaryChange>,
}

impl WorkbookSummaryDiff {
    /// Returns whether the two summaries are semantically identical.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Returns the number of changes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// Returns changes in the cell section.
    pub fn changes_in(&self, section: SummarySection) -> impl Iterator<Item = &SummaryChange> {
        self.changes
            .iter()
            .filter(move |change| change.section == section)
    }
}

/// Imports a package and returns its normalized semantic summary.
///
/// # Errors
///
/// Returns the same typed import errors as [`crate::import_workbook`].
pub fn summarize_package(package: &OoxmlPackage, limits: &Limits) -> OoxmlResult<WorkbookSummary> {
    let workbook = import_workbook(package, limits)?;
    Ok(summarize_workbook(&workbook))
}

/// Returns the normalized semantic summary of a [`WorkbookDocument`].
#[must_use]
pub fn summarize_document(document: &WorkbookDocument) -> WorkbookSummary {
    summarize_workbook(document.workbook())
}

/// Computes a deterministic normalized semantic diff between two summaries.
#[must_use]
pub fn diff_summaries(before: &WorkbookSummary, after: &WorkbookSummary) -> WorkbookSummaryDiff {
    let mut changes = Vec::new();
    if before.calc_settings != after.calc_settings {
        changes.push(SummaryChange {
            section: SummarySection::CalcSettings,
            key: "calc_settings".to_owned(),
            kind: SummaryChangeKind::Changed,
            detail: Some(format!(
                "before={:?} after={:?}",
                before.calc_settings, after.calc_settings
            )),
        });
    }

    let before_sheets: BTreeMap<&str, &SheetSnapshot> = before
        .sheets
        .iter()
        .map(|sheet| (sheet.name.as_str(), sheet))
        .collect();
    let after_sheets: BTreeMap<&str, &SheetSnapshot> = after
        .sheets
        .iter()
        .map(|sheet| (sheet.name.as_str(), sheet))
        .collect();
    let mut sheet_names: BTreeSet<&str> = BTreeSet::new();
    sheet_names.extend(before_sheets.keys().copied());
    sheet_names.extend(after_sheets.keys().copied());
    for name in sheet_names {
        match (before_sheets.get(name), after_sheets.get(name)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::Sheet,
                key: name.to_owned(),
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::Sheet,
                key: name.to_owned(),
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_sheet), Some(after_sheet)) => {
                if before_sheet.kind != after_sheet.kind
                    || before_sheet.visibility != after_sheet.visibility
                {
                    changes.push(SummaryChange {
                        section: SummarySection::Sheet,
                        key: name.to_owned(),
                        kind: SummaryChangeKind::Changed,
                        detail: Some(format!(
                            "kind/visibility before=({}, {}) after=({}, {})",
                            before_sheet.kind,
                            before_sheet.visibility,
                            after_sheet.kind,
                            after_sheet.visibility
                        )),
                    });
                }
                let before_cells: BTreeMap<CellAddr, &CellSnapshot> = before_sheet
                    .cells
                    .iter()
                    .map(|cell| (cell.addr, cell))
                    .collect();
                let after_cells: BTreeMap<CellAddr, &CellSnapshot> = after_sheet
                    .cells
                    .iter()
                    .map(|cell| (cell.addr, cell))
                    .collect();
                let mut addresses: BTreeSet<CellAddr> = BTreeSet::new();
                addresses.extend(before_cells.keys().copied());
                addresses.extend(after_cells.keys().copied());
                for addr in addresses {
                    let key = format!("{name}!{addr}");
                    match (before_cells.get(&addr), after_cells.get(&addr)) {
                        (None, Some(_)) => changes.push(SummaryChange {
                            section: SummarySection::Cell,
                            key,
                            kind: SummaryChangeKind::Added,
                            detail: None,
                        }),
                        (Some(_), None) => changes.push(SummaryChange {
                            section: SummarySection::Cell,
                            key,
                            kind: SummaryChangeKind::Removed,
                            detail: None,
                        }),
                        (Some(before_cell), Some(after_cell)) if before_cell != after_cell => {
                            changes.push(SummaryChange {
                                section: SummarySection::Cell,
                                key,
                                kind: SummaryChangeKind::Changed,
                                detail: Some(format!(
                                    "before={before_cell:?} after={after_cell:?}"
                                )),
                            });
                        }
                        _ => {}
                    }
                }
            }
            (None, None) => {}
        }
    }

    let name_key = |name: &DefinedNameSnapshot| {
        (
            name.scope_sheet
                .clone()
                .unwrap_or_else(|| "workbook".to_owned()),
            name.name.to_ascii_lowercase(),
        )
    };
    let before_names: BTreeMap<(String, String), &DefinedNameSnapshot> = before
        .defined_names
        .iter()
        .map(|n| (name_key(n), n))
        .collect();
    let after_names: BTreeMap<(String, String), &DefinedNameSnapshot> = after
        .defined_names
        .iter()
        .map(|n| (name_key(n), n))
        .collect();
    let mut name_keys: BTreeSet<(String, String)> = BTreeSet::new();
    name_keys.extend(before_names.keys().cloned());
    name_keys.extend(after_names.keys().cloned());
    for key in name_keys {
        let display = format!("defined:{}:{}", key.0, key.1);
        match (before_names.get(&key), after_names.get(&key)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::DefinedName,
                key: display,
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::DefinedName,
                key: display,
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_name), Some(after_name)) if before_name != after_name => {
                changes.push(SummaryChange {
                    section: SummarySection::DefinedName,
                    key: display,
                    kind: SummaryChangeKind::Changed,
                    detail: Some(format!("before={before_name:?} after={after_name:?}")),
                });
            }
            _ => {}
        }
    }

    let before_tables: BTreeMap<String, &TableSnapshot> = before
        .tables
        .iter()
        .map(|table| (table.name.to_ascii_lowercase(), table))
        .collect();
    let after_tables: BTreeMap<String, &TableSnapshot> = after
        .tables
        .iter()
        .map(|table| (table.name.to_ascii_lowercase(), table))
        .collect();
    let mut table_names: BTreeSet<String> = BTreeSet::new();
    table_names.extend(before_tables.keys().cloned());
    table_names.extend(after_tables.keys().cloned());
    for name in table_names {
        let display = format!("table:{name}");
        match (before_tables.get(&name), after_tables.get(&name)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::Table,
                key: display,
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::Table,
                key: display,
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_table), Some(after_table)) if before_table != after_table => {
                changes.push(SummaryChange {
                    section: SummarySection::Table,
                    key: display,
                    kind: SummaryChangeKind::Changed,
                    detail: Some(format!("before={before_table:?} after={after_table:?}")),
                });
            }
            _ => {}
        }
    }

    let before_links: BTreeMap<u32, &ExternalLinkSnapshot> = before
        .external_links
        .iter()
        .map(|link| (link.index, link))
        .collect();
    let after_links: BTreeMap<u32, &ExternalLinkSnapshot> = after
        .external_links
        .iter()
        .map(|link| (link.index, link))
        .collect();
    let mut link_indices: BTreeSet<u32> = BTreeSet::new();
    link_indices.extend(before_links.keys().copied());
    link_indices.extend(after_links.keys().copied());
    for index in link_indices {
        let display = format!("external_link:{index}");
        match (before_links.get(&index), after_links.get(&index)) {
            (None, Some(_)) => changes.push(SummaryChange {
                section: SummarySection::ExternalLink,
                key: display,
                kind: SummaryChangeKind::Added,
                detail: None,
            }),
            (Some(_), None) => changes.push(SummaryChange {
                section: SummarySection::ExternalLink,
                key: display,
                kind: SummaryChangeKind::Removed,
                detail: None,
            }),
            (Some(before_link), Some(after_link)) if before_link != after_link => {
                changes.push(SummaryChange {
                    section: SummarySection::ExternalLink,
                    key: display,
                    kind: SummaryChangeKind::Changed,
                    detail: Some(format!("before={before_link:?} after={after_link:?}")),
                });
            }
            _ => {}
        }
    }

    WorkbookSummaryDiff { changes }
}
