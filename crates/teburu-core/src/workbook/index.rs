//! Lookup keys for duplicate checks while sheets, names and tables are added.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::OnceLock;

use super::{DefinedNameScope, Workbook, fold_name};
use crate::ids::SheetId;
use crate::sheet::SheetKind;

/// Case-folded names and ids already used by a workbook.
pub(super) struct Keys {
    pub(super) sheets: BTreeMap<SheetId, SheetKind>,
    pub(super) sheet_names: BTreeSet<String>,
    pub(super) defined: BTreeSet<(DefinedNameScope, String)>,
    pub(super) tables: BTreeSet<String>,
    pub(super) table_ids: BTreeSet<u32>,
}

/// Lazily built [`Keys`]. They derive from the workbook contents, so they take
/// no part in equality and a clone builds its own.
#[derive(Default)]
pub(super) struct KeyIndex(OnceLock<Keys>);

impl KeyIndex {
    pub(super) fn get(&self, workbook: &Workbook) -> &Keys {
        self.0.get_or_init(|| Keys {
            sheets: workbook
                .sheets
                .iter()
                .map(|sheet| (sheet.id().clone(), sheet.kind()))
                .collect(),
            sheet_names: workbook
                .sheets
                .iter()
                .map(|sheet| fold_name(sheet.name().as_str()))
                .collect(),
            defined: workbook
                .defined_names
                .iter()
                .map(|name| (name.scope().clone(), fold_name(name.name())))
                .collect(),
            tables: workbook
                .tables
                .iter()
                .map(|table| fold_name(table.name()))
                .collect(),
            table_ids: workbook.tables.iter().map(super::Table::id).collect(),
        })
    }

    /// Records an addition if the keys are already built.
    pub(super) fn update(&mut self, add: impl FnOnce(&mut Keys)) {
        if let Some(keys) = self.0.get_mut() {
            add(keys);
        }
    }

    /// Drops the keys because a caller can replace a sheet by reference.
    pub(super) fn invalidate(&mut self) {
        self.0.take();
    }
}

impl Clone for KeyIndex {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for KeyIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl fmt::Debug for KeyIndex {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("KeyIndex")
    }
}
