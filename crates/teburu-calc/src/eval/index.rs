//! Bounded indexes for the first row or column of a stable lookup table.
//! Positions always refer to the original range, including duplicate keys.

use super::{CellAddr, CellContent, CellKey, Evaluator, RangeRef, SheetId, Value};
use crate::spill::SpillStatus;
use crate::value::Area;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, DefaultHasher};

const MAX_KEYS: usize = 65_536;
const MAX_TABLES: usize = 8;
const MAX_SUM_TABLES: usize = 64;
const MAX_TEXT: usize = 1024 * 1024;
/// Steps for one search, enough for a binary search of `MAX_KEYS` keys.
const SEARCH_STEPS: u64 = 16;
// Remember this many areas that are complete, or that cannot be indexed.
const MAX_NOTES: usize = 32;
// With more spills, treat every area as affected instead of comparing them all.
const MAX_SPILLS: usize = 64;
const PENDING: &str = "pending_formula";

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

    fn for_criteria(value: &Value) -> Option<Self> {
        match value {
            Value::Text(s) if s.is_empty() => Some(Self::Blank),
            other => Self::new(other),
        }
    }
}

#[derive(Debug)]
struct SumTable {
    criteria: Area,
    sum: Area,
    sums: HashMap<Key, f64, BuildHasherDefault<DefaultHasher>>,
    text: usize,
    has_numeric_text: bool,
    formulas: bool,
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
    sum_tables: VecDeque<SumTable>,
    sum_refused: VecDeque<(Area, Area)>,
    remaining: u64,
    // Cells and completed results do not change during a pass. These notes stay valid.
    refused: VecDeque<(Area, bool, &'static str)>,
    complete: VecDeque<Area>,
    // Areas owned by spills of the previous pass. None means too many to compare.
    known_spills: Option<Option<Vec<(SheetId, RangeRef)>>>,
}

fn remember<T>(notes: &mut VecDeque<T>, note: T) {
    if notes.len() == MAX_NOTES {
        notes.pop_front();
    }
    notes.push_back(note);
}

fn overlaps(left: RangeRef, right: RangeRef) -> bool {
    let (a, b) = (left.top_left(), left.bottom_right());
    let (c, d) = (right.top_left(), right.bottom_right());
    a.row() <= d.row() && c.row() <= b.row() && a.col() <= d.col() && c.col() <= b.col()
}

impl Indexes {
    pub(super) fn new(steps: u64) -> Self {
        Self {
            tables: VecDeque::new(),
            sum_tables: VecDeque::new(),
            sum_refused: VecDeque::new(),
            remaining: steps.min((MAX_TABLES * MAX_KEYS) as u64),
            refused: VecDeque::new(),
            complete: VecDeque::new(),
            known_spills: None,
        }
    }
}

impl Evaluator<'_> {
    /// Counts a lookup that falls back to a scan, keyed by `reason`.
    fn refuse(&mut self, reason: &'static str) -> Option<usize> {
        if let Some((_, profile)) = &mut self.profile {
            *profile
                .lookup_refusals
                .entry(reason.to_owned())
                .or_default() += 1;
        }
        None
    }

    fn has_overlay_in(&self, area: &Area) -> bool {
        let (start, end) = (area.top_left(), area.bottom_right());
        start <= end
            && self
                .overlays
                .range((area.sheet_id.clone(), start)..=(area.sheet_id.clone(), end))
                .any(|((_, addr), _)| area.bounds.contains(*addr))
    }

    /// Returns whether ordinary cells and completed results give every value in
    /// `area`. Check this on each use of a retained copy. A spill can start later.
    pub(super) fn is_stable(&mut self, area: &Area) -> bool {
        if !self.cycle_overrides.is_empty() || self.has_overlay_in(area) {
            return false;
        }
        if !self.spill_child_values.is_empty()
            && (self.spill_anchors.len() > MAX_SPILLS
                || self.spill_anchors.iter().any(|((sheet, _), info)| {
                    info.status == SpillStatus::Spilled
                        && *sheet == area.sheet_id
                        && overlaps(info.bounds, area.bounds)
                }))
        {
            return false;
        }
        if self.known_spill_owner.is_empty() {
            return true;
        }
        let owners = &self.known_spill_owner;
        self.indexes
            .known_spills
            .get_or_insert_with(|| {
                let mut spills = std::collections::BTreeMap::<&CellKey, CellAddr>::new();
                for ((_, addr), owner) in owners {
                    let end = spills.entry(owner).or_insert(owner.1);
                    let (row, col) = (end.row().max(addr.row()), end.col().max(addr.col()));
                    *end = CellAddr::new(row, col).ok()?;
                    if spills.len() > MAX_SPILLS {
                        return None;
                    }
                }
                spills
                    .into_iter()
                    .map(|((sheet, start), end)| {
                        Some((sheet.clone(), RangeRef::from_addrs(*start, end).ok()?))
                    })
                    .collect()
            })
            .as_ref()
            .is_some_and(|spills| {
                !spills.iter().any(|(sheet, bounds)| {
                    *sheet == area.sheet_id && overlaps(*bounds, area.bounds)
                })
            })
    }

    /// Returns whether reading the area now would evaluate no formula. The caller
    /// can then read it after other arguments without changing the results.
    pub(super) fn is_complete(&mut self, area: &Area) -> bool {
        if !self.is_stable(area) {
            return false;
        }
        if self.indexes.complete.contains(area) {
            return true;
        }
        let complete = self.workbook.sheet(&area.sheet_id).is_some_and(|sheet| {
            sheet
                .data()
                .iter_range_compact(area.bounds)
                .all(|(addr, cell)| {
                    cell.formula().is_none()
                        || self
                            .scheduled_value(&(area.sheet_id.clone(), addr))
                            .is_some()
                })
        });
        if complete {
            remember(&mut self.indexes.complete, area.clone());
        }
        complete
    }

    fn build_table(
        &self,
        area: &Area,
        horizontal: bool,
        len: usize,
    ) -> Result<Table, &'static str> {
        let sheet = self.workbook.sheet(&area.sheet_id).ok_or("missing_sheet")?;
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
                self.scheduled_value(&(area.sheet_id.clone(), addr))
                    .ok_or(PENDING)?;
                table.formulas = true;
            }
        }
        for i in 0..len {
            let addr = CellAddr::new(
                top.row() + if horizontal { 0 } else { i as u32 },
                top.col() + if horizontal { i as u32 } else { 0 },
            )
            .map_err(|_| "too_large")?;
            let value = match sheet
                .data()
                .get_compact(addr)
                .as_deref()
                .map(teburu_core::Cell::content)
            {
                Some(CellContent::Value(v)) => Value::from(v.clone()),
                Some(CellContent::Formula(_)) => self
                    .scheduled_value(&(area.sheet_id.clone(), addr))
                    .ok_or(PENDING)?
                    .clone(),
                None => Value::Empty,
            };
            let key = match Key::new(&value) {
                Some(key) => key,
                // No search matches an error.
                None if matches!(value, Value::Error(_)) => continue,
                None => return Err("unsupported_key"),
            };
            if let Key::Text(s) = &key {
                table.text += s.len();
                if table.text > MAX_TEXT {
                    return Err("too_much_text");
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
        Ok(table)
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
        if len < 16 {
            return self.refuse("too_small");
        }
        if len > MAX_KEYS || cells > self.limits.max_array_cells {
            return self.refuse("too_large");
        }
        if !self.is_stable(area) {
            return self.refuse("evaluation_state");
        }
        let Some(key) = Key::new(value) else {
            return self.refuse("unsupported_lookup_value");
        };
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
        } else if let Some(&(_, _, reason)) =
            (self.indexes.refused.iter()).find(|(old, axis, _)| *axis == horizontal && old == area)
        {
            return self.refuse(reason);
        } else {
            // Reserve both the formula check and key scan before either can fail.
            // Exhaustion disables new builds without consuming formula fuel.
            let Some(remaining) = self.indexes.remaining.checked_sub(cells + len as u64) else {
                return self.refuse("build_budget");
            };
            self.indexes.remaining = remaining;
            let table = match self.build_table(area, horizontal, len) {
                Ok(table) => table,
                Err(reason) => {
                    // The range cannot change in this pass, except for pending
                    // formulas. A failure keeps its charge, which bounds retries.
                    if reason != PENDING {
                        remember(
                            &mut self.indexes.refused,
                            (area.clone(), horizontal, reason),
                        );
                    }
                    return self.refuse(reason);
                }
            };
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
        if table.formulas && !self.trace_covers(area) {
            return self.refuse("untraced_formulas");
        }
        let result = if approximate {
            let Some(lane) = key.lane() else {
                return self.refuse("blank_approximate");
            };
            let ordered = &table.ordered[lane];
            let end = ordered.partition_point(|(candidate, _)| candidate <= &key);
            ordered[..end].last().map(|(_, i)| *i)
        } else {
            table.exact.get(&key).copied()
        };
        // The index budget covers the build. If this fails, the scan fails too.
        self.fuel.consume(SEARCH_STEPS).ok()?;
        Some(result.unwrap_or(len))
    }

    fn build_sum_table(&self, criteria: &Area, sum: &Area) -> Result<SumTable, &'static str> {
        let criteria_sheet = self
            .workbook
            .sheet(&criteria.sheet_id)
            .ok_or("missing_sheet")?;
        let sum_sheet = self.workbook.sheet(&sum.sheet_id).ok_or("missing_sheet")?;
        let rows = criteria.bounds.row_count();
        let cols = criteria.bounds.col_count();
        let mut table = SumTable {
            criteria: criteria.clone(),
            sum: sum.clone(),
            sums: HashMap::default(),
            text: 0,
            has_numeric_text: false,
            formulas: false,
        };
        for area in [criteria, sum] {
            let sheet = self.workbook.sheet(&area.sheet_id).ok_or("missing_sheet")?;
            for (addr, cell) in sheet.data().iter_range_compact(area.bounds) {
                if matches!(cell.content(), CellContent::Formula(_)) {
                    self.scheduled_value(&(area.sheet_id.clone(), addr))
                        .ok_or(PENDING)?;
                    table.formulas = true;
                }
            }
        }
        let c_top = criteria.bounds.top_left();
        let s_top = sum.bounds.top_left();
        let locale = self.environment.locale();
        for r in 0..rows {
            for c in 0..cols {
                let c_addr =
                    CellAddr::new(c_top.row() + r, c_top.col() + c).map_err(|_| "too_large")?;
                let s_addr =
                    CellAddr::new(s_top.row() + r, s_top.col() + c).map_err(|_| "too_large")?;
                let c_val = match criteria_sheet
                    .data()
                    .get_compact(c_addr)
                    .as_deref()
                    .map(teburu_core::Cell::content)
                {
                    Some(CellContent::Value(v)) => Value::from(v.clone()),
                    Some(CellContent::Formula(_)) => self
                        .scheduled_value(&(criteria.sheet_id.clone(), c_addr))
                        .ok_or(PENDING)?
                        .clone(),
                    None => Value::Empty,
                };
                if matches!(c_val, Value::Error(_)) {
                    continue;
                }
                if let Value::Text(ref text) = c_val
                    && crate::coerce::parse_number_text(text, locale).is_ok()
                {
                    table.has_numeric_text = true;
                }
                let s_val = match sum_sheet
                    .data()
                    .get_compact(s_addr)
                    .as_deref()
                    .map(teburu_core::Cell::content)
                {
                    Some(CellContent::Value(v)) => Value::from(v.clone()),
                    Some(CellContent::Formula(_)) => self
                        .scheduled_value(&(sum.sheet_id.clone(), s_addr))
                        .ok_or(PENDING)?
                        .clone(),
                    None => Value::Empty,
                };
                if matches!(s_val, Value::Error(_)) {
                    return Err("sum_error");
                }
                let Some(key) = Key::for_criteria(&c_val) else {
                    return Err("unsupported_key");
                };
                if let Key::Text(ref s) = key
                    && !table.sums.contains_key(&key)
                {
                    table.text += s.len();
                    if table.text > MAX_TEXT {
                        return Err("too_much_text");
                    }
                }
                let entry = table.sums.entry(key).or_insert(0.0);
                if let Value::Number(n) = s_val {
                    *entry += n;
                }
            }
        }
        Ok(table)
    }

    pub(super) fn sum_if_indexed(
        &mut self,
        criteria: &Area,
        sum: &Area,
        value: &Value,
    ) -> Option<f64> {
        let cells = criteria.bounds.cell_count();
        if cells < 16
            || cells > MAX_KEYS as u64
            || cells > self.limits.max_array_cells
            || criteria.bounds.row_count() != sum.bounds.row_count()
            || criteria.bounds.col_count() != sum.bounds.col_count()
            || !self.is_stable(criteria)
            || !self.is_stable(sum)
        {
            return None;
        }
        let key = Key::for_criteria(value)?;
        let pos = if let Some(pos) = self
            .indexes
            .sum_tables
            .iter()
            .position(|t| t.criteria == *criteria && t.sum == *sum)
        {
            if let Some((_, profile)) = &mut self.profile {
                profile.sum_hits += 1;
            }
            pos
        } else if self
            .indexes
            .sum_refused
            .iter()
            .any(|(c, s)| c == criteria && s == sum)
        {
            return None;
        } else {
            let remaining = self
                .indexes
                .remaining
                .checked_sub(cells.saturating_mul(2))?;
            self.indexes.remaining = remaining;
            let table = match self.build_sum_table(criteria, sum) {
                Ok(table) => table,
                Err(reason) => {
                    if reason != PENDING {
                        remember(
                            &mut self.indexes.sum_refused,
                            (criteria.clone(), sum.clone()),
                        );
                    }
                    return None;
                }
            };
            let tables = &mut self.indexes.sum_tables;
            while tables.len() >= MAX_SUM_TABLES
                || tables.iter().map(|t| t.text).sum::<usize>() + table.text > MAX_TEXT
                || tables.iter().map(|t| t.sums.len()).sum::<usize>() + table.sums.len() > MAX_KEYS
            {
                tables.pop_front()?;
            }
            tables.push_back(table);
            tables.len() - 1
        };
        let table = &self.indexes.sum_tables[pos];
        if table.has_numeric_text && matches!(key, Key::Number(_)) {
            return None;
        }
        if table.formulas && (!self.trace_covers(criteria) || !self.trace_covers(sum)) {
            return None;
        }
        let total = table.sums.get(&key).copied().unwrap_or(0.0);
        if !total.is_finite() {
            return None;
        }
        self.fuel.consume(SEARCH_STEPS).ok()?;
        Some(total)
    }
}
