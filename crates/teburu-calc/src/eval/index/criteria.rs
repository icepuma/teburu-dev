//! Repeat-query criteria aggregate indexes and zero-allocation streaming scans.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher};

use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::sheet::CellContent;
use teburu_core::value::{CellValue, ExcelError};

use super::{Key, MAX_KEYS, MAX_SUM_TABLES, MAX_TEXT, PENDING, SEARCH_STEPS, remember};
use crate::coerce::Locale;
use crate::criteria::Criteria;
use crate::error::EvalError;
use crate::eval::Evaluator;
use crate::registry::CriteriaAggregateOp;
use crate::value::{Area, Value};

pub(super) const MAX_SEEN_CRITERIA: usize = 64;

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct CriteriaBucket {
    count: u64,
    sum: f64,
    num_count: u64,
    min: f64,
    max: f64,
    first_error: Option<ExcelError>,
}

impl CriteriaBucket {
    pub(super) fn record_number(&mut self, n: f64) {
        self.sum += n;
        self.num_count += 1;
        if self.num_count == 1 {
            self.min = n;
            self.max = n;
        } else {
            self.min = self.min.min(n);
            self.max = self.max.max(n);
        }
    }

    fn record_target(&mut self, target: ResolvedCell<'_>) {
        match target.target_number_or_error() {
            Some(Ok(n)) => self.record_number(n),
            Some(Err(err)) => {
                self.first_error.get_or_insert(err);
            }
            None => {}
        }
    }

    pub(super) fn evaluate(self, op: CriteriaAggregateOp, extra_blanks: u64) -> Value {
        match op {
            CriteriaAggregateOp::Count => {
                finite_number_value(self.count.saturating_add(extra_blanks) as f64)
            }
            CriteriaAggregateOp::Sum => {
                if let Some(err) = self.first_error {
                    Value::Error(err)
                } else {
                    finite_number_value(self.sum)
                }
            }
            CriteriaAggregateOp::Average => {
                if let Some(err) = self.first_error {
                    Value::Error(err)
                } else if self.num_count == 0 {
                    Value::Error(ExcelError::Div0)
                } else {
                    finite_number_value(self.sum / self.num_count as f64)
                }
            }
            CriteriaAggregateOp::Min => {
                if let Some(err) = self.first_error {
                    Value::Error(err)
                } else if self.num_count == 0 {
                    Value::Number(0.0)
                } else {
                    finite_number_value(self.min)
                }
            }
            CriteriaAggregateOp::Max => {
                if let Some(err) = self.first_error {
                    Value::Error(err)
                } else if self.num_count == 0 {
                    Value::Number(0.0)
                } else {
                    finite_number_value(self.max)
                }
            }
        }
    }
}

#[derive(Debug)]
pub(super) struct CriteriaTable {
    pub(super) criteria: Area,
    pub(super) target: Option<Area>,
    pub(super) locale: Locale,
    num_buckets: HashMap<u64, CriteriaBucket, BuildHasherDefault<DefaultHasher>>,
    text_buckets: HashMap<Box<str>, CriteriaBucket, BuildHasherDefault<DefaultHasher>>,
    bool_buckets: [CriteriaBucket; 2],
    blank_bucket: CriteriaBucket,
    pub(super) text: usize,
    has_numeric_text: bool,
    criteria_formulas: bool,
    target_formulas: bool,
}

impl CriteriaTable {
    pub(super) fn key_count(&self) -> usize {
        self.num_buckets.len()
            + self.text_buckets.len()
            + usize::from(self.bool_buckets[0].count > 0)
            + usize::from(self.bool_buckets[1].count > 0)
            + usize::from(self.blank_bucket.count > 0)
    }

    fn bucket_for(&self, key: &Key) -> CriteriaBucket {
        match key {
            Key::Number(bits) => self.num_buckets.get(bits).copied().unwrap_or_default(),
            Key::Text(text) => self
                .text_buckets
                .get(text.as_str())
                .copied()
                .unwrap_or_default(),
            Key::Bool(b) => self.bool_buckets[usize::from(*b)],
            Key::Blank => self.blank_bucket,
        }
    }

    fn record_pair(
        &mut self,
        c_cell: ResolvedCell<'_>,
        t_cell: Option<ResolvedCell<'_>>,
        scratch: &mut String,
    ) -> Result<(), &'static str> {
        let bucket = match c_cell {
            ResolvedCell::Stored(CellValue::Error(_)) | ResolvedCell::Computed(Value::Error(_)) => {
                return Ok(());
            }
            ResolvedCell::Stored(CellValue::Empty)
            | ResolvedCell::Computed(Value::Empty | Value::Missing) => &mut self.blank_bucket,
            ResolvedCell::Stored(CellValue::Text(s)) | ResolvedCell::Computed(Value::Text(s))
                if s.is_empty() =>
            {
                &mut self.blank_bucket
            }
            ResolvedCell::Stored(CellValue::Bool(b)) | ResolvedCell::Computed(Value::Bool(b)) => {
                &mut self.bool_buckets[usize::from(*b)]
            }
            ResolvedCell::Stored(CellValue::Number(n))
            | ResolvedCell::Computed(Value::Number(n)) => {
                let bits = Key::number_bits(*n).ok_or("unsupported_key")?;
                self.num_buckets.entry(bits).or_default()
            }
            ResolvedCell::Stored(CellValue::Text(s)) | ResolvedCell::Computed(Value::Text(s)) => {
                if s.len() > MAX_TEXT {
                    return Err("unsupported_key");
                }
                let lowered = lowercase_into(s, scratch);
                if self.text_buckets.contains_key(lowered) {
                    self.text_buckets
                        .get_mut(lowered)
                        .expect("key was just verified")
                } else {
                    self.text += lowered.len();
                    if self.text > MAX_TEXT {
                        return Err("too_much_text");
                    }
                    if !self.has_numeric_text
                        && s.bytes().any(|b| b.is_ascii_digit())
                        && crate::coerce::parse_number_text(s, &self.locale).is_ok()
                    {
                        self.has_numeric_text = true;
                    }
                    let owned: Box<str> = lowered.into();
                    self.text_buckets.entry(owned).or_default()
                }
            }
            ResolvedCell::Computed(_) => return Err("unsupported_key"),
        };
        bucket.count += 1;
        if let Some(target) = t_cell {
            bucket.record_target(target);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum ResolvedCell<'a> {
    Stored(&'a CellValue),
    Computed(&'a Value),
}

impl ResolvedCell<'_> {
    pub(super) fn matches(self, criteria: &Criteria, locale: &Locale) -> bool {
        match self {
            Self::Stored(v) => criteria.matches_cell_value(v, locale),
            Self::Computed(v) => criteria.matches(v, locale),
        }
    }

    pub(super) fn target_number_or_error(self) -> Option<Result<f64, ExcelError>> {
        match self {
            Self::Stored(CellValue::Number(n)) | Self::Computed(Value::Number(n)) => Some(Ok(*n)),
            Self::Stored(CellValue::Error(e)) | Self::Computed(Value::Error(e)) => Some(Err(*e)),
            _ => None,
        }
    }
}

fn lowercase_into<'a>(s: &'a str, scratch: &'a mut String) -> &'a str {
    if s.is_ascii() {
        if s.bytes().any(|b| b.is_ascii_uppercase()) {
            scratch.clear();
            scratch.push_str(s);
            scratch.make_ascii_lowercase();
            scratch.as_str()
        } else {
            s
        }
    } else {
        scratch.clear();
        for ch in s.chars() {
            for lc in ch.to_lowercase() {
                scratch.push(lc);
            }
        }
        scratch.as_str()
    }
}

pub(super) fn finite_number_value(value: f64) -> Value {
    if !value.is_finite() {
        Value::Error(ExcelError::Num)
    } else if value == 0.0 {
        Value::Number(0.0)
    } else {
        Value::Number(value)
    }
}

pub(super) fn rel_pos(addr: CellAddr, top: CellAddr) -> (u32, u32) {
    (addr.row() - top.row(), addr.col() - top.col())
}

impl Evaluator<'_> {
    pub(super) fn resolve_cell<'a>(
        &'a self,
        sheet_id: &SheetId,
        addr: CellAddr,
        cell: &'a teburu_core::Cell,
        saw_formula: &mut bool,
    ) -> Result<ResolvedCell<'a>, ()> {
        match cell.content() {
            CellContent::Value(v) => Ok(ResolvedCell::Stored(v)),
            CellContent::Formula(_) => {
                *saw_formula = true;
                self.scheduled_value(&(sheet_id.clone(), addr))
                    .map(ResolvedCell::Computed)
                    .ok_or(())
            }
        }
    }

    fn build_criteria_table(
        &self,
        criteria: &Area,
        target: Option<&Area>,
    ) -> Result<CriteriaTable, &'static str> {
        let c_sheet = self
            .workbook
            .sheet(&criteria.sheet_id)
            .ok_or("missing_sheet")?;
        let cells = criteria.bounds.cell_count();
        let mut table = CriteriaTable {
            criteria: criteria.clone(),
            target: target.cloned(),
            locale: self.environment.locale().clone(),
            num_buckets: HashMap::default(),
            text_buckets: HashMap::default(),
            bool_buckets: [CriteriaBucket::default(); 2],
            blank_bucket: CriteriaBucket::default(),
            text: 0,
            has_numeric_text: false,
            criteria_formulas: false,
            target_formulas: false,
        };
        let mut scratch = String::new();
        let mut visited = 0u64;

        if target.is_none() || target == Some(criteria) {
            let with_target = target.is_some();
            for (addr, cell) in c_sheet.data().iter_range_compact(criteria.bounds) {
                visited += 1;
                let mut saw_f = false;
                let resolved = self
                    .resolve_cell(&criteria.sheet_id, addr, &cell, &mut saw_f)
                    .map_err(|()| PENDING)?;
                if saw_f {
                    table.criteria_formulas = true;
                    if with_target {
                        table.target_formulas = true;
                    }
                }
                table.record_pair(resolved, with_target.then_some(resolved), &mut scratch)?;
            }
        } else if let Some(t_area) = target {
            let t_sheet = self
                .workbook
                .sheet(&t_area.sheet_id)
                .ok_or("missing_sheet")?;
            let c_top = criteria.bounds.top_left();
            let t_top = t_area.bounds.top_left();
            let mut c_iter = c_sheet
                .data()
                .iter_range_compact(criteria.bounds)
                .peekable();
            let mut t_iter = t_sheet.data().iter_range_compact(t_area.bounds).peekable();
            loop {
                let c_rel = c_iter.peek().map(|(a, _)| rel_pos(*a, c_top));
                let t_rel = t_iter.peek().map(|(a, _)| rel_pos(*a, t_top));
                match (c_rel, t_rel) {
                    (None, None) => break,
                    (Some(_), None) => {
                        let (addr, cell) = c_iter.next().expect("peeked");
                        visited += 1;
                        let resolved = self
                            .resolve_cell(
                                &criteria.sheet_id,
                                addr,
                                &cell,
                                &mut table.criteria_formulas,
                            )
                            .map_err(|()| PENDING)?;
                        table.record_pair(
                            resolved,
                            Some(ResolvedCell::Stored(&CellValue::Empty)),
                            &mut scratch,
                        )?;
                    }
                    (None, Some(_)) => {
                        let (addr, cell) = t_iter.next().expect("peeked");
                        visited += 1;
                        let resolved = self
                            .resolve_cell(&t_area.sheet_id, addr, &cell, &mut table.target_formulas)
                            .map_err(|()| PENDING)?;
                        table.record_pair(
                            ResolvedCell::Stored(&CellValue::Empty),
                            Some(resolved),
                            &mut scratch,
                        )?;
                    }
                    (Some(cr), Some(tr)) if cr < tr => {
                        let (addr, cell) = c_iter.next().expect("peeked");
                        visited += 1;
                        let resolved = self
                            .resolve_cell(
                                &criteria.sheet_id,
                                addr,
                                &cell,
                                &mut table.criteria_formulas,
                            )
                            .map_err(|()| PENDING)?;
                        table.record_pair(
                            resolved,
                            Some(ResolvedCell::Stored(&CellValue::Empty)),
                            &mut scratch,
                        )?;
                    }
                    (Some(cr), Some(tr)) if tr < cr => {
                        let (addr, cell) = t_iter.next().expect("peeked");
                        visited += 1;
                        let resolved = self
                            .resolve_cell(&t_area.sheet_id, addr, &cell, &mut table.target_formulas)
                            .map_err(|()| PENDING)?;
                        table.record_pair(
                            ResolvedCell::Stored(&CellValue::Empty),
                            Some(resolved),
                            &mut scratch,
                        )?;
                    }
                    (Some(_), Some(_)) => {
                        let (c_addr, c_cell) = c_iter.next().expect("peeked");
                        let (t_addr, t_cell) = t_iter.next().expect("peeked");
                        visited += 1;
                        let c_res = self
                            .resolve_cell(
                                &criteria.sheet_id,
                                c_addr,
                                &c_cell,
                                &mut table.criteria_formulas,
                            )
                            .map_err(|()| PENDING)?;
                        let t_res = self
                            .resolve_cell(
                                &t_area.sheet_id,
                                t_addr,
                                &t_cell,
                                &mut table.target_formulas,
                            )
                            .map_err(|()| PENDING)?;
                        table.record_pair(c_res, Some(t_res), &mut scratch)?;
                    }
                }
            }
        }
        table.blank_bucket.count = table
            .blank_bucket
            .count
            .saturating_add(cells.saturating_sub(visited));
        Ok(table)
    }

    fn find_or_build_criteria_table(
        &mut self,
        c_area: &Area,
        target: Option<&Area>,
        cells: u64,
        allow_build_first: bool,
    ) -> Option<usize> {
        let locale = self.environment.locale();
        let existing = self.indexes.criteria_tables.iter().position(|t| {
            t.locale == *locale
                && t.criteria == *c_area
                && match target {
                    Some(ta) => t.target.as_ref() == Some(ta),
                    None => true,
                }
        });
        if let Some(pos) = existing {
            if let Some((_, profile)) = &mut self.profile {
                profile.sum_hits += 1;
            }
            return Some(pos);
        }
        if self
            .indexes
            .criteria_refused
            .iter()
            .any(|(c, t)| c == c_area && t.as_ref() == target)
        {
            return None;
        }
        let already_seen = self
            .indexes
            .seen_criteria
            .iter()
            .any(|(c, t)| c == c_area && t.as_ref() == target);
        if !allow_build_first && !already_seen {
            if self.indexes.seen_criteria.len() == MAX_SEEN_CRITERIA {
                self.indexes.seen_criteria.pop_front();
            }
            self.indexes
                .seen_criteria
                .push_back((c_area.clone(), target.cloned()));
            return None;
        }
        let cost = cells.saturating_mul(if target.is_some() { 2 } else { 1 });
        let remaining = self.indexes.remaining.checked_sub(cost)?;
        self.indexes.remaining = remaining;
        let table = match self.build_criteria_table(c_area, target) {
            Ok(table) => table,
            Err(reason) => {
                if reason != PENDING {
                    remember(
                        &mut self.indexes.criteria_refused,
                        (c_area.clone(), target.cloned()),
                    );
                }
                return None;
            }
        };
        let tables = &mut self.indexes.criteria_tables;
        while tables.len() >= MAX_SUM_TABLES
            || tables.iter().map(|t| t.text).sum::<usize>() + table.text > MAX_TEXT
            || tables.iter().map(CriteriaTable::key_count).sum::<usize>() + table.key_count()
                > MAX_KEYS
        {
            tables.pop_front()?;
        }
        tables.push_back(table);
        Some(tables.len() - 1)
    }

    pub(in crate::eval) fn sum_if_indexed(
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
        let pos = self.find_or_build_criteria_table(criteria, Some(sum), cells, true)?;
        let table = &self.indexes.criteria_tables[pos];
        if table.has_numeric_text && matches!(key, Key::Number(_)) {
            return None;
        }
        if (table.criteria_formulas && !self.trace_covers(criteria))
            || (table.target_formulas && !self.trace_covers(sum))
        {
            return None;
        }
        let bucket = table.bucket_for(&key);
        if bucket.first_error.is_some() || !bucket.sum.is_finite() {
            return None;
        }
        self.fuel.consume(SEARCH_STEPS).ok()?;
        Some(bucket.sum)
    }

    pub(in crate::eval) fn eval_criteria_aggregate_inner(
        &mut self,
        op: CriteriaAggregateOp,
        target: Option<&Area>,
        pairs: &[(&Area, &Criteria)],
        omitted_blanks: u64,
    ) -> Result<Option<Value>, EvalError> {
        let Some((first_area, _)) = pairs.first() else {
            return Ok(None);
        };
        let rows = first_area.bounds.row_count();
        let cols = first_area.bounds.col_count();
        let cells = first_area.bounds.cell_count();
        if cells > self.limits.max_array_cells {
            return Ok(None);
        }
        if let Some(t_area) = target {
            if t_area.bounds.row_count() != rows
                || t_area.bounds.col_count() != cols
                || !self.is_stable(t_area)
                || !self.trace_covers(t_area)
            {
                return Ok(None);
            }
        } else if op != CriteriaAggregateOp::Count {
            return Ok(None);
        }
        for (area, _) in pairs {
            if area.bounds.row_count() != rows
                || area.bounds.col_count() != cols
                || !self.is_stable(area)
                || !self.trace_covers(area)
            {
                return Ok(None);
            }
        }

        // Repeat-query indexed fast path for single-pair exact criteria.
        if pairs.len() == 1
            && cells >= 16
            && cells <= MAX_KEYS as u64
            && let Some(exact) = pairs[0].1.exact_value()
            && let Some(key) = Key::for_criteria(&exact)
            && let Some(pos) = self.find_or_build_criteria_table(pairs[0].0, target, cells, false)
        {
            let table = &self.indexes.criteria_tables[pos];
            let numeric_text_conflict = table.has_numeric_text && matches!(key, Key::Number(_));
            let trace_ok = (!table.criteria_formulas || self.trace_covers(&table.criteria))
                && (target.is_none()
                    || !table.target_formulas
                    || table.target.as_ref().is_none_or(|t| self.trace_covers(t)));
            if !numeric_text_conflict && trace_ok {
                let bucket = table.bucket_for(&key);
                let extra = if op == CriteriaAggregateOp::Count && matches!(key, Key::Blank) {
                    omitted_blanks
                } else {
                    0
                };
                self.fuel.consume(SEARCH_STEPS)?;
                return Ok(Some(bucket.evaluate(op, extra)));
            }
        }

        self.direct_criteria_scan(op, target, pairs, cells, omitted_blanks)
    }
}
