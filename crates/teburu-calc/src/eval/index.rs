//! Bounded indexes for the first row or column of a stable lookup table, plus
//! repeat-query criteria aggregate indexes that persist across clean
//! incremental passes.
//! Positions always refer to the original range, including duplicate keys.

mod criteria;
mod scan;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::{BuildHasherDefault, DefaultHasher};

use criteria::CriteriaTable;

use super::{CellAddr, CellContent, CellKey, Evaluator, RangeRef, SheetId, Value};
use crate::coerce::Locale;
use crate::spill::SpillStatus;
use crate::value::Area;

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

    fn number_bits(n: f64) -> Option<u64> {
        if !n.is_finite() {
            return None;
        }
        // Map IEEE sign/magnitude to increasing integers. Both zeros compare equal.
        let bits = if n == 0. { 0 } else { n.to_bits() };
        Some(if bits >> 63 == 1 {
            !bits
        } else {
            bits ^ (1 << 63)
        })
    }

    fn lowercase_string(s: &str) -> String {
        if s.is_ascii() {
            if s.bytes().any(|b| b.is_ascii_uppercase()) {
                s.to_ascii_lowercase()
            } else {
                s.to_owned()
            }
        } else {
            s.to_lowercase()
        }
    }

    fn new(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) => Self::number_bits(*n).map(Self::Number),
            Value::Text(s) if s.len() <= MAX_TEXT => Some(Self::Text(Self::lowercase_string(s))),
            Value::Bool(v) => Some(Self::Bool(*v)),
            Value::Empty => Some(Self::Blank),
            _ => None,
        }
    }

    fn from_cell_value(value: &teburu_core::CellValue) -> Option<Self> {
        match value {
            teburu_core::CellValue::Number(n) => Self::number_bits(*n).map(Self::Number),
            teburu_core::CellValue::Text(s) if s.len() <= MAX_TEXT => {
                Some(Self::Text(Self::lowercase_string(s)))
            }
            teburu_core::CellValue::Bool(v) => Some(Self::Bool(*v)),
            teburu_core::CellValue::Empty => Some(Self::Blank),
            teburu_core::CellValue::Text(_) | teburu_core::CellValue::Error(_) => None,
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
struct Table {
    area: Area,
    horizontal: bool,
    exact: HashMap<Key, usize, BuildHasherDefault<DefaultHasher>>,
    ordered: Option<[Vec<(Key, usize)>; 3]>,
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
pub(crate) struct Indexes {
    tables: VecDeque<Table>,
    criteria_tables: VecDeque<CriteriaTable>,
    seen_criteria: VecDeque<(Area, Option<Area>)>,
    criteria_refused: VecDeque<(Area, Option<Area>)>,
    remaining: u64,
    // Cells and completed results do not change during a pass. These notes stay valid.
    refused: VecDeque<(Area, bool, &'static str)>,
    complete: VecDeque<Area>,
    // Areas owned by spills of the previous pass. None means too many to compare.
    known_spills: Option<Option<Vec<(SheetId, RangeRef)>>>,
}

/// Session-owned wrapper around [`Indexes`] that resets to empty on [`Clone`]
/// so [`crate::DetachedSession::clone`] never deep-copies lookup tables while
/// move/attach/detach retain warm indexes at zero cost.
#[derive(Debug)]
pub(crate) struct PersistentIndexes(Indexes);

impl Default for PersistentIndexes {
    fn default() -> Self {
        Self(Indexes::new(0))
    }
}

impl Clone for PersistentIndexes {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PersistentIndexes {
    pub(crate) fn from_indexes(indexes: Indexes) -> Self {
        Self(indexes)
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    pub(crate) fn invalidate_cells(&mut self, keys: &BTreeSet<CellKey>) {
        self.0.invalidate_cells(keys);
    }

    pub(crate) fn invalidate_bounds(&mut self, sheet_id: &SheetId, bounds: RangeRef) {
        self.0.invalidate_bounds(sheet_id, bounds);
    }

    pub(crate) fn take_for_pass(&mut self, steps: u64, locale: &Locale) -> Indexes {
        let mut indexes = std::mem::replace(&mut self.0, Indexes::new(0));
        indexes.begin_pass(steps, locale);
        indexes
    }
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

fn key_strip_and_rest(
    area: &Area,
    horizontal: bool,
) -> Result<(RangeRef, Option<RangeRef>), &'static str> {
    let top = area.top_left();
    let bottom = area.bottom_right();
    if horizontal {
        let key_end = CellAddr::new(top.row(), bottom.col()).map_err(|_| "too_large")?;
        let key_bounds = RangeRef::from_addrs(top, key_end).map_err(|_| "too_large")?;
        let rest = if bottom.row() > top.row() {
            let start = CellAddr::new(top.row() + 1, top.col()).map_err(|_| "too_large")?;
            Some(RangeRef::from_addrs(start, bottom).map_err(|_| "too_large")?)
        } else {
            None
        };
        Ok((key_bounds, rest))
    } else {
        let key_end = CellAddr::new(bottom.row(), top.col()).map_err(|_| "too_large")?;
        let key_bounds = RangeRef::from_addrs(top, key_end).map_err(|_| "too_large")?;
        let rest = if bottom.col() > top.col() {
            let start = CellAddr::new(top.row(), top.col() + 1).map_err(|_| "too_large")?;
            Some(RangeRef::from_addrs(start, bottom).map_err(|_| "too_large")?)
        } else {
            None
        };
        Ok((key_bounds, rest))
    }
}

impl Indexes {
    pub(crate) fn new(steps: u64) -> Self {
        Self {
            tables: VecDeque::new(),
            criteria_tables: VecDeque::new(),
            seen_criteria: VecDeque::new(),
            criteria_refused: VecDeque::new(),
            remaining: steps.min((MAX_TABLES * MAX_KEYS) as u64),
            refused: VecDeque::new(),
            complete: VecDeque::new(),
            known_spills: None,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.tables.clear();
        self.criteria_tables.clear();
        self.seen_criteria.clear();
        self.criteria_refused.clear();
        self.refused.clear();
        self.complete.clear();
        self.known_spills = None;
    }

    pub(crate) fn begin_pass(&mut self, steps: u64, locale: &Locale) {
        self.remaining = steps.min((MAX_TABLES * MAX_KEYS) as u64);
        self.refused.clear();
        self.complete.clear();
        self.criteria_refused.clear();
        self.known_spills = None;
        self.criteria_tables.retain(|t| t.locale == *locale);
    }

    pub(crate) fn invalidate_bounds(&mut self, sheet_id: &SheetId, bounds: RangeRef) {
        let hits = |area: &Area| area.sheet_id == *sheet_id && overlaps(area.bounds, bounds);
        self.tables.retain(|t| !hits(&t.area));
        self.criteria_tables
            .retain(|t| !hits(&t.criteria) && t.target.as_ref().is_none_or(|ta| !hits(ta)));
        self.seen_criteria
            .retain(|(c, t)| !hits(c) && t.as_ref().is_none_or(|ta| !hits(ta)));
    }

    pub(crate) fn invalidate_cells(&mut self, keys: &BTreeSet<CellKey>) {
        if keys.is_empty()
            || (self.tables.is_empty()
                && self.criteria_tables.is_empty()
                && self.seen_criteria.is_empty())
        {
            return;
        }
        if keys.len() <= 64 {
            let hits = |area: &Area| {
                keys.iter()
                    .any(|(sheet, addr)| *sheet == area.sheet_id && area.bounds.contains(*addr))
            };
            self.tables.retain(|t| !hits(&t.area));
            self.criteria_tables
                .retain(|t| !hits(&t.criteria) && t.target.as_ref().is_none_or(|ta| !hits(ta)));
            self.seen_criteria
                .retain(|(c, t)| !hits(c) && t.as_ref().is_none_or(|ta| !hits(ta)));
            return;
        }
        // Compute a per-sheet bounding rectangle so disjoint columns (e.g.
        // dirty lookup outputs in column D vs table in B:C) skip range scans.
        let mut sheet_bounds: BTreeMap<&SheetId, (u32, u32, u32, u32)> = BTreeMap::new();
        for (sheet, addr) in keys {
            sheet_bounds
                .entry(sheet)
                .and_modify(|(r0, c0, r1, c1)| {
                    *r0 = (*r0).min(addr.row());
                    *c0 = (*c0).min(addr.col());
                    *r1 = (*r1).max(addr.row());
                    *c1 = (*c1).max(addr.col());
                })
                .or_insert((addr.row(), addr.col(), addr.row(), addr.col()));
        }
        let hits = |area: &Area| {
            let Some(&(r0, c0, r1, c1)) = sheet_bounds.get(&area.sheet_id) else {
                return false;
            };
            let (start, end) = (area.top_left(), area.bottom_right());
            if start > end
                || end.row() < r0
                || start.row() > r1
                || end.col() < c0
                || start.col() > c1
            {
                return false;
            }
            keys.range((area.sheet_id.clone(), start)..=(area.sheet_id.clone(), end))
                .any(|(_, addr)| area.bounds.contains(*addr))
        };
        self.tables.retain(|t| !hits(&t.area));
        self.criteria_tables
            .retain(|t| !hits(&t.criteria) && t.target.as_ref().is_none_or(|ta| !hits(ta)));
        self.seen_criteria
            .retain(|(c, t)| !hits(c) && t.as_ref().is_none_or(|ta| !hits(ta)));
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
                let mut spills = BTreeMap::<&CellKey, CellAddr>::new();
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
        approximate: bool,
    ) -> Result<Table, &'static str> {
        let sheet = self.workbook.sheet(&area.sheet_id).ok_or("missing_sheet")?;
        let top = area.top_left();
        let (key_bounds, rest_bounds) = key_strip_and_rest(area, horizontal)?;
        let mut formulas = false;
        // A table with formulas is eligible only once every producer has finished.
        // Never consult cached results from the input file.
        if let Some(rest) = rest_bounds {
            for (addr, cell) in sheet.data().iter_range_compact(rest) {
                if matches!(cell.content(), CellContent::Formula(_)) {
                    self.scheduled_value(&(area.sheet_id.clone(), addr))
                        .ok_or(PENDING)?;
                    formulas = true;
                }
            }
        }
        let mut table = Table {
            area: area.clone(),
            horizontal,
            exact: HashMap::with_capacity_and_hasher(len, BuildHasherDefault::default()),
            ordered: None,
            text: 0,
            formulas,
        };
        let mut ordered = approximate.then(<[Vec<(Key, usize)>; 3]>::default);
        let mut expected_i = 0usize;
        for (addr, cell) in sheet.data().iter_range_compact(key_bounds) {
            let i = if horizontal {
                (addr.col() - top.col()) as usize
            } else {
                (addr.row() - top.row()) as usize
            };
            if i > expected_i {
                table.exact.entry(Key::Blank).or_insert(expected_i);
            }
            expected_i = i + 1;
            let key = match cell.content() {
                CellContent::Value(teburu_core::CellValue::Error(_)) => continue,
                CellContent::Value(v) => Key::from_cell_value(v).ok_or("unsupported_key")?,
                CellContent::Formula(_) => {
                    table.formulas = true;
                    let val = self
                        .scheduled_value(&(area.sheet_id.clone(), addr))
                        .ok_or(PENDING)?;
                    match Key::new(val) {
                        Some(key) => key,
                        None if matches!(val, Value::Error(_)) => continue,
                        None => return Err("unsupported_key"),
                    }
                }
            };
            if let Key::Text(s) = &key {
                table.text += s.len();
                if table.text > MAX_TEXT {
                    return Err("too_much_text");
                }
            }
            if let Some(ref mut lanes) = ordered
                && let Some(lane) = key.lane()
            {
                // A later key <= an earlier one wins every search that could
                // select the earlier key. Each position is pushed and popped at most once.
                let lane_vec = &mut lanes[lane];
                while lane_vec.last().is_some_and(|(last, _)| last >= &key) {
                    lane_vec.pop();
                }
                lane_vec.push((key.clone(), i));
            }
            table.exact.entry(key).or_insert(i);
        }
        if expected_i < len {
            table.exact.entry(Key::Blank).or_insert(expected_i);
        }
        table.ordered = ordered;
        Ok(table)
    }

    fn build_ordered(
        &self,
        area: &Area,
        horizontal: bool,
    ) -> Result<[Vec<(Key, usize)>; 3], &'static str> {
        let sheet = self.workbook.sheet(&area.sheet_id).ok_or("missing_sheet")?;
        let top = area.top_left();
        let (key_bounds, _) = key_strip_and_rest(area, horizontal)?;
        let mut lanes: [Vec<(Key, usize)>; 3] = Default::default();
        for (addr, cell) in sheet.data().iter_range_compact(key_bounds) {
            let i = if horizontal {
                (addr.col() - top.col()) as usize
            } else {
                (addr.row() - top.row()) as usize
            };
            let key = match cell.content() {
                CellContent::Value(teburu_core::CellValue::Error(_)) => continue,
                CellContent::Value(v) => Key::from_cell_value(v).ok_or("unsupported_key")?,
                CellContent::Formula(_) => {
                    let val = self
                        .scheduled_value(&(area.sheet_id.clone(), addr))
                        .ok_or(PENDING)?;
                    match Key::new(val) {
                        Some(key) => key,
                        None if matches!(val, Value::Error(_)) => continue,
                        None => return Err("unsupported_key"),
                    }
                }
            };
            if let Some(lane) = key.lane() {
                let lane_vec = &mut lanes[lane];
                while lane_vec.last().is_some_and(|(last, _)| last >= &key) {
                    lane_vec.pop();
                }
                lane_vec.push((key, i));
            }
        }
        Ok(lanes)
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
            let table = match self.build_table(area, horizontal, len, approximate) {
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
        let table_formulas = self.indexes.tables[pos].formulas;
        if table_formulas && !self.trace_covers(area) {
            return self.refuse("untraced_formulas");
        }
        let result = if approximate {
            let Some(lane) = key.lane() else {
                return self.refuse("blank_approximate");
            };
            if self.indexes.tables[pos].ordered.is_none() {
                let Some(remaining) = self.indexes.remaining.checked_sub(len as u64) else {
                    return self.refuse("build_budget");
                };
                self.indexes.remaining = remaining;
                let table_area = self.indexes.tables[pos].area.clone();
                let ordered = match self.build_ordered(&table_area, horizontal) {
                    Ok(ordered) => ordered,
                    Err(reason) => return self.refuse(reason),
                };
                self.indexes.tables[pos].ordered = Some(ordered);
            }
            let ordered = &self.indexes.tables[pos]
                .ordered
                .as_ref()
                .expect("ordered lane populated")[lane];
            let end = ordered.partition_point(|(candidate, _)| candidate <= &key);
            ordered[..end].last().map(|(_, i)| *i)
        } else {
            self.indexes.tables[pos].exact.get(&key).copied()
        };
        // The index budget covers the build. If this fails, the scan fails too.
        self.fuel.consume(SEARCH_STEPS).ok()?;
        Some(result.unwrap_or(len))
    }
}
