//! Zero-allocation streaming criteria scans for first-query, inequality,
//! wildcard, and multi-pair conditional aggregates.

use std::borrow::Cow;
use std::iter::Peekable;

use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::ids::SheetId;
use teburu_core::sheet::{Cell, CellContent, Sheet};
use teburu_core::value::{CellValue, ExcelError};

use super::criteria::{CriteriaBucket, finite_number_value, rel_pos};
use crate::criteria::Criteria;
use crate::error::EvalError;
use crate::eval::Evaluator;
use crate::registry::CriteriaAggregateOp;
use crate::value::{Area, Value};

type CompactCellIter<'a> = Peekable<Box<dyn Iterator<Item = (CellAddr, Cow<'a, Cell>)> + 'a>>;

struct CriteriaStream<'a> {
    sheet_id: SheetId,
    top: CellAddr,
    criteria: &'a Criteria,
    known_complete: bool,
    iter: CompactCellIter<'a>,
}

impl Evaluator<'_> {
    pub(super) fn direct_criteria_scan(
        &mut self,
        op: CriteriaAggregateOp,
        target: Option<&Area>,
        pairs: &[(&Area, &Criteria)],
        cells: u64,
        omitted_blanks: u64,
    ) -> Result<Option<Value>, EvalError> {
        if op == CriteriaAggregateOp::Count && pairs.len() == 1 {
            return self.direct_count_single(pairs[0].0, pairs[0].1, cells, omitted_blanks);
        }
        if let Some(t_area) = target {
            return self.direct_target_scan(op, t_area, pairs);
        }
        self.direct_count_multi(pairs, cells, omitted_blanks)
    }

    fn direct_count_single(
        &mut self,
        c_area: &Area,
        criteria: &Criteria,
        cells: u64,
        omitted_blanks: u64,
    ) -> Result<Option<Value>, EvalError> {
        let Some(sheet) = self.workbook.sheet(&c_area.sheet_id) else {
            return Ok(None);
        };
        let locale = self.environment.locale();
        let budget = self.remaining_fuel();
        let mut count = 0u64;
        let mut visited = 0u64;
        let mut saw_formula = false;
        for (addr, cell) in sheet.data().iter_range_compact(c_area.bounds) {
            visited += 1;
            if visited > budget {
                return Err(self.fuel.consume(visited).unwrap_err());
            }
            let Ok(resolved) = self.resolve_cell(&c_area.sheet_id, addr, &cell, &mut saw_formula)
            else {
                return Ok(None);
            };
            if resolved.matches(criteria, locale) {
                count = count.saturating_add(1);
            }
        }
        let blanks = cells.saturating_sub(visited).saturating_add(omitted_blanks);
        if blanks > 0 && criteria.matches_cell_value(&CellValue::Empty, locale) {
            count = count.saturating_add(blanks);
        }
        self.fuel.consume(visited.max(1))?;
        Ok(Some(finite_number_value(count as f64)))
    }

    fn direct_target_scan(
        &mut self,
        op: CriteriaAggregateOp,
        t_area: &Area,
        pairs: &[(&Area, &Criteria)],
    ) -> Result<Option<Value>, EvalError> {
        let Some(t_sheet) = self.workbook.sheet(&t_area.sheet_id) else {
            return Ok(None);
        };
        let mut same_as_target: Vec<&Criteria> = Vec::new();
        let mut other_areas: Vec<(&Area, &Criteria)> = Vec::new();
        for &(area, criteria) in pairs {
            if area == t_area {
                same_as_target.push(criteria);
            } else {
                other_areas.push((area, criteria));
            }
        }

        if other_areas.is_empty() {
            return self.direct_target_only_scan(op, t_area, t_sheet, &same_as_target);
        }

        if let [(c_area, c_crit)] = other_areas.as_slice()
            && c_area.sheet_id == t_area.sheet_id
            && t_area.bounds.col_count() == 1
            && c_area.bounds.col_count() == 1
            && t_area.bounds.top_left().row() == c_area.bounds.top_left().row()
            && t_area.bounds.bottom_right().row() == c_area.bounds.bottom_right().row()
        {
            let t_col = t_area.bounds.top_left().col();
            let c_col = c_area.bounds.top_left().col();
            if t_col.abs_diff(c_col) == 1 {
                return self.direct_same_sheet_column_pair_scan(
                    op,
                    t_area,
                    t_sheet,
                    t_col,
                    c_col,
                    c_crit,
                    &same_as_target,
                );
            }
        }

        let locale = self.environment.locale();
        let budget = self.remaining_fuel();
        let t_top = t_area.bounds.top_left();

        let mut other_pairs: Vec<CriteriaStream<'_>> = Vec::with_capacity(other_areas.len());
        for (area, criteria) in other_areas {
            let Some(sheet) = self.workbook.sheet(&area.sheet_id) else {
                return Ok(None);
            };
            let known_complete = self.indexes.complete.contains(area);
            let iter: Box<dyn Iterator<Item = (CellAddr, Cow<'_, Cell>)> + '_> =
                Box::new(sheet.data().iter_range_compact(area.bounds));
            other_pairs.push(CriteriaStream {
                sheet_id: area.sheet_id.clone(),
                top: area.bounds.top_left(),
                criteria,
                known_complete,
                iter: iter.peekable(),
            });
        }

        let mut bucket = CriteriaBucket::default();
        let mut steps = 0u64;
        let mut saw_formula = false;

        for (t_addr, t_cell) in t_sheet.data().iter_range_compact(t_area.bounds) {
            steps += 1;
            if steps > budget {
                return Err(self.fuel.consume(steps).unwrap_err());
            }
            let Ok(t_res) = self.resolve_cell(&t_area.sheet_id, t_addr, &t_cell, &mut saw_formula)
            else {
                return Ok(None);
            };
            let Some(t_val) = t_res.target_number_or_error() else {
                continue;
            };
            if !same_as_target.iter().all(|c| t_res.matches(c, locale)) {
                continue;
            }
            let t_rel = rel_pos(t_addr, t_top);
            let mut matched = true;
            for stream in &mut other_pairs {
                while let Some(&(p_addr, _)) = stream.iter.peek() {
                    if rel_pos(p_addr, stream.top) >= t_rel {
                        break;
                    }
                    let (skip_addr, skip_cell) = stream.iter.next().expect("peeked");
                    steps += 1;
                    if steps > budget {
                        return Err(self.fuel.consume(steps).unwrap_err());
                    }
                    if matches!(skip_cell.content(), CellContent::Formula(_))
                        && self
                            .scheduled_value(&(stream.sheet_id.clone(), skip_addr))
                            .is_none()
                    {
                        return Ok(None);
                    }
                }
                if let Some(&(p_addr, _)) = stream.iter.peek()
                    && rel_pos(p_addr, stream.top) == t_rel
                {
                    let (p_addr, p_cell) = stream.iter.next().expect("peeked");
                    steps += 1;
                    if steps > budget {
                        return Err(self.fuel.consume(steps).unwrap_err());
                    }
                    let Ok(p_res) =
                        self.resolve_cell(&stream.sheet_id, p_addr, &p_cell, &mut saw_formula)
                    else {
                        return Ok(None);
                    };
                    if !p_res.matches(stream.criteria, locale) {
                        matched = false;
                        break;
                    }
                } else if !stream
                    .criteria
                    .matches_cell_value(&CellValue::Empty, locale)
                {
                    matched = false;
                    break;
                }
            }
            if matched {
                match t_val {
                    Err(err) => {
                        self.fuel.consume(steps.max(1))?;
                        return Ok(Some(Value::Error(err)));
                    }
                    Ok(n) => bucket.record_number(n),
                }
            }
        }

        // Verify no pending formulas exist in unvisited tails of criteria ranges.
        for stream in &mut other_pairs {
            if stream.known_complete {
                continue;
            }
            for (p_addr, p_cell) in stream.iter.by_ref() {
                steps += 1;
                if steps > budget {
                    return Err(self.fuel.consume(steps).unwrap_err());
                }
                if matches!(p_cell.content(), CellContent::Formula(_))
                    && self
                        .scheduled_value(&(stream.sheet_id.clone(), p_addr))
                        .is_none()
                {
                    return Ok(None);
                }
            }
        }

        self.fuel.consume(steps.max(1))?;
        Ok(Some(bucket.evaluate(op, 0)))
    }

    fn direct_target_only_scan(
        &mut self,
        op: CriteriaAggregateOp,
        t_area: &Area,
        t_sheet: &Sheet,
        same_as_target: &[&Criteria],
    ) -> Result<Option<Value>, EvalError> {
        let locale = self.environment.locale();
        let budget = self.remaining_fuel();
        let mut bucket = CriteriaBucket::default();
        let mut steps = 0u64;
        let mut saw_formula = false;
        for (t_addr, t_cell) in t_sheet.data().iter_range_compact(t_area.bounds) {
            steps += 1;
            if steps > budget {
                return Err(self.fuel.consume(steps).unwrap_err());
            }
            let Ok(t_res) = self.resolve_cell(&t_area.sheet_id, t_addr, &t_cell, &mut saw_formula)
            else {
                return Ok(None);
            };
            let Some(t_val) = t_res.target_number_or_error() else {
                continue;
            };
            if same_as_target.iter().all(|c| t_res.matches(c, locale)) {
                match t_val {
                    Err(err) => {
                        self.fuel.consume(steps.max(1))?;
                        return Ok(Some(Value::Error(err)));
                    }
                    Ok(n) => bucket.record_number(n),
                }
            }
        }
        self.fuel.consume(steps.max(1))?;
        Ok(Some(bucket.evaluate(op, 0)))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal single-pass same-sheet column-pair criteria scan"
    )]
    fn direct_same_sheet_column_pair_scan(
        &mut self,
        op: CriteriaAggregateOp,
        t_area: &Area,
        sheet: &Sheet,
        t_col: u32,
        c_col: u32,
        c_crit: &Criteria,
        same_as_target: &[&Criteria],
    ) -> Result<Option<Value>, EvalError> {
        let top_row = t_area.bounds.top_left().row();
        let bot_row = t_area.bounds.bottom_right().row();
        let (Ok(start), Ok(end)) = (
            CellAddr::new(top_row, t_col.min(c_col)),
            CellAddr::new(bot_row, t_col.max(c_col)),
        ) else {
            return Ok(None);
        };
        let Ok(span) = RangeRef::from_addrs(start, end) else {
            return Ok(None);
        };
        let locale = self.environment.locale();
        let budget = self.remaining_fuel();
        let c_matches_empty = c_crit.matches_cell_value(&CellValue::Empty, locale);
        let mut bucket = CriteriaBucket::default();
        let mut steps = 0u64;
        let mut saw_formula = false;
        let mut cur_row = 0u32;
        let mut cur_target: Option<Result<f64, ExcelError>> = None;
        let mut cur_c_matched: Option<bool> = None;

        for (addr, cell) in sheet.data().iter_range_compact(span) {
            let col = addr.col();
            if col != t_col && col != c_col {
                continue;
            }
            if addr.row() != cur_row {
                if let Some(t_val) = cur_target.take()
                    && cur_c_matched.unwrap_or(c_matches_empty)
                {
                    match t_val {
                        Err(err) => {
                            self.fuel.consume(steps.max(1))?;
                            return Ok(Some(Value::Error(err)));
                        }
                        Ok(n) => bucket.record_number(n),
                    }
                }
                cur_c_matched = None;
                cur_row = addr.row();
            }
            steps += 1;
            if steps > budget {
                return Err(self.fuel.consume(steps).unwrap_err());
            }
            let Ok(res) = self.resolve_cell(&t_area.sheet_id, addr, &cell, &mut saw_formula) else {
                return Ok(None);
            };
            if col == c_col {
                cur_c_matched = Some(res.matches(c_crit, locale));
            } else if let Some(val) = res.target_number_or_error()
                && same_as_target.iter().all(|c| res.matches(c, locale))
            {
                cur_target = Some(val);
            }
        }
        if let Some(t_val) = cur_target.take()
            && cur_c_matched.unwrap_or(c_matches_empty)
        {
            match t_val {
                Err(err) => {
                    self.fuel.consume(steps.max(1))?;
                    return Ok(Some(Value::Error(err)));
                }
                Ok(n) => bucket.record_number(n),
            }
        }
        self.fuel.consume(steps.max(1))?;
        Ok(Some(bucket.evaluate(op, 0)))
    }

    fn direct_count_multi(
        &mut self,
        pairs: &[(&Area, &Criteria)],
        cells: u64,
        omitted_blanks: u64,
    ) -> Result<Option<Value>, EvalError> {
        let locale = self.environment.locale();
        let budget = self.remaining_fuel();
        let mut iters: Vec<CriteriaStream<'_>> = Vec::with_capacity(pairs.len());
        for &(area, criteria) in pairs {
            let Some(sheet) = self.workbook.sheet(&area.sheet_id) else {
                return Ok(None);
            };
            let iter: Box<dyn Iterator<Item = (CellAddr, Cow<'_, Cell>)> + '_> =
                Box::new(sheet.data().iter_range_compact(area.bounds));
            iters.push(CriteriaStream {
                sheet_id: area.sheet_id.clone(),
                top: area.bounds.top_left(),
                criteria,
                known_complete: false,
                iter: iter.peekable(),
            });
        }

        let all_match_empty = pairs
            .iter()
            .all(|(_, c)| c.matches_cell_value(&CellValue::Empty, locale));
        let mut count = 0u64;
        let mut visited_positions = 0u64;
        let mut steps = 0u64;
        let mut saw_formula = false;

        loop {
            let mut min_rel: Option<(u32, u32)> = None;
            for stream in &mut iters {
                if let Some(&(addr, _)) = stream.iter.peek() {
                    let rel = rel_pos(addr, stream.top);
                    min_rel = Some(min_rel.map_or(rel, |cur| cur.min(rel)));
                }
            }
            let Some(target_rel) = min_rel else {
                break;
            };
            visited_positions += 1;
            let mut matched = true;
            for stream in &mut iters {
                if let Some(&(addr, _)) = stream.iter.peek()
                    && rel_pos(addr, stream.top) == target_rel
                {
                    let (addr, cell) = stream.iter.next().expect("peeked");
                    steps += 1;
                    if steps > budget {
                        return Err(self.fuel.consume(steps).unwrap_err());
                    }
                    let Ok(resolved) =
                        self.resolve_cell(&stream.sheet_id, addr, &cell, &mut saw_formula)
                    else {
                        return Ok(None);
                    };
                    if matched && !resolved.matches(stream.criteria, locale) {
                        matched = false;
                    }
                } else if matched
                    && !stream
                        .criteria
                        .matches_cell_value(&CellValue::Empty, locale)
                {
                    matched = false;
                }
            }
            if matched {
                count = count.saturating_add(1);
            }
        }

        if all_match_empty {
            let blanks = cells
                .saturating_sub(visited_positions)
                .saturating_add(omitted_blanks);
            count = count.saturating_add(blanks);
        }
        self.fuel.consume(steps.max(1))?;
        Ok(Some(finite_number_value(count as f64)))
    }
}
