//! Bounded indexes for the first row or column of a stable lookup table.
//! Positions always refer to the original range, including duplicate keys.

use super::{CellAddr, CellContent, Evaluator, Value};
use crate::value::Area;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, DefaultHasher};

const MAX_KEYS: usize = 65_536;
const MAX_TABLES: usize = 8;
const MAX_TEXT: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Number(u64),
    Text(String),
    Bool(bool),
    Blank,
}

impl Key {
    // Approximate searches compare only values of the same type.
    fn lane(&self) -> Option<usize> {
        match self {
            Self::Number(_) => Some(0),
            Self::Text(_) => Some(1),
            Self::Bool(_) => Some(2),
            Self::Blank => None,
        }
    }

    fn new(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) if n.is_finite() => {
                // Map IEEE sign/magnitude to increasing integers. Both zeros compare equal.
                let bits = if *n == 0. { 0 } else { n.to_bits() };
                Some(Self::Number(if bits >> 63 == 1 {
                    !bits
                } else {
                    bits ^ (1 << 63)
                }))
            }
            Value::Text(s) if s.len() <= MAX_TEXT => Some(Self::Text(s.to_lowercase())),
            Value::Bool(v) => Some(Self::Bool(*v)),
            Value::Empty => Some(Self::Blank),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct Table {
    area: Area,
    horizontal: bool,
    exact: HashMap<Key, usize, BuildHasherDefault<DefaultHasher>>,
    ordered: [Vec<(Key, usize)>; 3],
    text: usize,
    formulas: bool,
}

impl Table {
    fn len(&self) -> usize {
        (if self.horizontal {
            self.area.bounds.col_count()
        } else {
            self.area.bounds.row_count()
        }) as usize
    }
}

#[derive(Debug)]
pub(super) struct Indexes {
    tables: VecDeque<Table>,
    remaining: u64,
}

impl Indexes {
    pub(super) fn new(steps: u64) -> Self {
        Self {
            tables: VecDeque::new(),
            remaining: steps.min((MAX_TABLES * MAX_KEYS) as u64),
        }
    }
}

impl Evaluator<'_> {
    fn build_table(&self, area: &Area, horizontal: bool, len: usize) -> Option<Table> {
        let sheet = self.workbook.sheet(&area.sheet_id)?;
        let top = area.top_left();
        let mut table = Table {
            area: area.clone(),
            horizontal,
            exact: HashMap::default(),
            ordered: Default::default(),
            text: 0,
            formulas: false,
        };
        // A table with formulas is eligible only once every producer has finished.
        // Never consult cached results from the input file.
        for (addr, cell) in sheet.data().iter_range_compact(area.bounds) {
            if matches!(cell.content(), CellContent::Formula(_)) {
                self.scheduled_values.get(&(area.sheet_id.clone(), addr))?;
                table.formulas = true;
            }
        }
        for i in 0..len {
            let addr = CellAddr::new(
                top.row() + if horizontal { 0 } else { i as u32 },
                top.col() + if horizontal { i as u32 } else { 0 },
            )
            .ok()?;
            let value = match sheet
                .data()
                .get_compact(addr)
                .as_deref()
                .map(teburu_core::Cell::content)
            {
                Some(CellContent::Value(v)) => Value::from(v.clone()),
                Some(CellContent::Formula(_)) => self
                    .scheduled_values
                    .get(&(area.sheet_id.clone(), addr))?
                    .clone(),
                None => Value::Empty,
            };
            let key = Key::new(&value)?;
            if let Key::Text(s) = &key {
                table.text += s.len();
                if table.text > MAX_TEXT {
                    return None;
                }
            }
            if let Some(lane) = key.lane() {
                // A later key <= an earlier one wins every search that could
                // select the earlier key. Each position is pushed and popped at most once.
                let ordered = &mut table.ordered[lane];
                while ordered.last().is_some_and(|(last, _)| last >= &key) {
                    ordered.pop();
                }
                ordered.push((key.clone(), i));
            }
            table.exact.entry(key).or_insert(i);
        }
        Some(table)
    }

    pub(super) fn find_key(
        &mut self,
        area: &Area,
        horizontal: bool,
        value: &Value,
        approximate: bool,
        table_read: bool,
    ) -> Option<usize> {
        let len = if horizontal {
            area.bounds.col_count()
        } else {
            area.bounds.row_count()
        } as usize;
        let cells = area.bounds.cell_count();
        if !(16..=MAX_KEYS).contains(&len)
            || cells > self.limits.max_array_cells
            || cells > self.fuel.remaining()
            || !self.overlays.is_empty()
            || !self.cycle_overrides.is_empty()
            || !self.spill_child_values.is_empty()
            || !self.known_spill_owner.is_empty()
        {
            return None;
        }
        let key = Key::new(value)?;
        let same = |t: &Table| {
            t.horizontal == horizontal
                && (&t.area == area
                    || (!table_read
                        && !t.formulas
                        && t.area.sheet_id == area.sheet_id
                        && t.area.top_left() == area.top_left()
                        && t.len() == len))
        };
        let pos = if let Some(pos) = self.indexes.tables.iter().position(same) {
            if let Some((_, profile)) = &mut self.profile {
                profile.lookup_hits += 1;
            }
            pos
        } else {
            // Reserve both the formula check and key scan before either can fail.
            // Exhaustion disables new builds without consuming formula fuel.
            self.indexes.remaining = self.indexes.remaining.checked_sub(cells + len as u64)?;
            let table = self.build_table(area, horizontal, len)?;
            if let Some((_, profile)) = &mut self.profile {
                profile.lookup_builds += 1;
            }
            let tables = &mut self.indexes.tables;
            while tables.len() >= MAX_TABLES
                || tables.iter().map(|t| t.text).sum::<usize>() + table.text > MAX_TEXT
                || tables.iter().map(Table::len).sum::<usize>() + len > MAX_KEYS
            {
                tables.pop_front()?;
            }
            tables.push_back(table);
            tables.len() - 1
        };
        let table = &self.indexes.tables[pos];
        if table.formulas && (!table_read || !self.trace_covers(area)) {
            return None;
        }
        let result = if approximate {
            let ordered = &table.ordered[key.lane()?];
            let end = ordered.partition_point(|(candidate, _)| candidate <= &key);
            ordered[..end].last().map(|(_, i)| *i)
        } else {
            table.exact.get(&key).copied()
        };
        // Offset by the extra cell reads charged for materializing formula tables.
        if table_read && table.formulas {
            self.fuel.consume(cells).ok()?;
        }
        Some(result.unwrap_or(len))
    }
}
