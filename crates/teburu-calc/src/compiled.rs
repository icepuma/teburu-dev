//! Compact flat-arena internal IR for bound workbook formulas.
//!
//! `BoundFormula` trees carry per-node heap allocations, full `SheetId` digests,
//! and repeated raw formula/function strings. During workbook evaluation and
//! inside [`crate::engine::WorkbookSession`], formulas are compiled one cell at
//! a time into [`CompiledWorkbook`] so peak memory stays proportional to compact
//! 16-byte arena nodes plus interned tables. Rare constructs (`LET`, `LAMBDA`,
//! names, structured/3D/external references, array constants, expression calls)
//! remain exact [`BoundExpr`] fallbacks stored out-of-line in `rare`.

use std::collections::HashMap;

use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::diagnostic::Diagnostic;
use teburu_core::ids::SheetId;
use teburu_formula::{BinaryOp, ErrorLiteral, UnaryOp};

use crate::binder::BoundCellFormula;
use crate::functions::FunctionOrigin;
use crate::ir::{
    BoundExpr, BoundExprKind, CallTarget, FormulaContext, ReferenceResolution, SheetTarget,
};
use crate::registry::{ArgMode, FunctionRegistry, RegisteredFunction};

/// Hot lazy built-in dispatched inline without allocating `CallArg` vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineLazy {
    If,
    IfError,
    IfNa,
    Ifs,
    Switch,
}

/// Dense index into [`CompiledWorkbook::exprs`].
pub(crate) type ExprId = u32;

/// Interned function metadata referenced by [`CompactExpr::Call`].
#[derive(Debug, Clone)]
pub(crate) struct CompiledFunc {
    pub(crate) canonical: Box<str>,
    pub(crate) raw: Box<str>,
    pub(crate) origin: FunctionOrigin,
    pub(crate) resolved: Option<RegisteredFunction>,
    pub(crate) inline_lazy: Option<InlineLazy>,
}

/// Out-of-line metadata for [`CompactExpr::Spill`].
#[derive(Debug, Clone)]
pub(crate) struct CompactSpill {
    pub(crate) operand: ExprId,
    pub(crate) valid: bool,
    pub(crate) reason: Option<u32>,
}

/// Compact 16-byte expression node stored in a flat arena.
#[derive(Debug, Clone, Copy)]
pub(crate) enum CompactExpr {
    Number(f64),
    Bool(bool),
    Error(ErrorLiteral),
    Missing,
    Text(u32),
    Local(u32),
    CellRef {
        sheet: u32,
        addr: CellAddr,
    },
    Range(u32),
    Unary(UnaryOp, ExprId),
    Binary(BinaryOp, ExprId, ExprId),
    Percent(ExprId),
    ImplicitIntersection(ExprId),
    Call {
        func: u32,
        args_start: u32,
        args_len: u16,
    },
    Spill(u32),
    Rare(u32),
}

/// Compiled entry for one formula cell in deterministic sheet/row-major order.
#[derive(Debug, Clone)]
pub(crate) struct CompiledCell {
    pub(crate) sheet: u32,
    pub(crate) root: Option<ExprId>,
    pub(crate) context: FormulaContext,
}

#[derive(Debug, Clone, Default)]
struct BuildMaps {
    sheets: HashMap<SheetId, u32>,
    funcs: HashMap<(Box<str>, Box<str>, FunctionOrigin), u32>,
    strings: HashMap<Box<str>, u32>,
}

/// Flat-arena representation of all bound formulas in a workbook.
#[derive(Debug, Clone, Default)]
pub(crate) struct CompiledWorkbook {
    pub(crate) sheets: Vec<(SheetId, Box<str>)>,
    functions: Vec<CompiledFunc>,
    strings: Vec<Box<str>>,
    ranges: Vec<(u32, RangeRef)>,
    spills: Vec<CompactSpill>,
    rare: Vec<BoundExpr>,
    exprs: Vec<CompactExpr>,
    args: Vec<ExprId>,
    pub(crate) cells: Vec<CompiledCell>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// Imported dynamic-array anchors carrying an OOXML spill range (`SheetId`, anchor, range).
    pub(crate) imported_spill_ranges: Vec<(SheetId, CellAddr, RangeRef)>,
    maps: Option<Box<BuildMaps>>,
}

impl CompiledWorkbook {
    pub(crate) fn new() -> Self {
        Self {
            maps: Some(Box::default()),
            ..Self::default()
        }
    }

    pub(crate) fn sheet_id(&self, idx: u32) -> &SheetId {
        &self.sheets[idx as usize].0
    }

    pub(crate) fn sheet_name(&self, idx: u32) -> &str {
        &self.sheets[idx as usize].1
    }

    pub(crate) fn func(&self, idx: u32) -> &CompiledFunc {
        &self.functions[idx as usize]
    }

    pub(crate) fn string(&self, idx: u32) -> &str {
        &self.strings[idx as usize]
    }

    pub(crate) fn range(&self, idx: u32) -> &(u32, RangeRef) {
        &self.ranges[idx as usize]
    }

    pub(crate) fn spill(&self, idx: u32) -> &CompactSpill {
        &self.spills[idx as usize]
    }

    pub(crate) fn rare(&self, idx: u32) -> &BoundExpr {
        &self.rare[idx as usize]
    }

    pub(crate) fn expr(&self, id: ExprId) -> &CompactExpr {
        &self.exprs[id as usize]
    }

    pub(crate) fn args(&self, start: u32, len: u16) -> &[ExprId] {
        let s = start as usize;
        &self.args[s..s + usize::from(len)]
    }

    pub(crate) fn cell(&self, index: usize) -> Option<&CompiledCell> {
        self.cells.get(index)
    }

    pub(crate) fn intern_sheet(&mut self, id: &SheetId, name: &str) -> u32 {
        let maps = self.maps.get_or_insert_with(Box::default);
        if let Some(&idx) = maps.sheets.get(id) {
            return idx;
        }
        let idx = u32::try_from(self.sheets.len()).expect("sheet index fits u32");
        self.sheets.push((id.clone(), name.into()));
        maps.sheets.insert(id.clone(), idx);
        idx
    }

    fn intern_string(&mut self, value: &str) -> u32 {
        let maps = self.maps.get_or_insert_with(Box::default);
        if let Some(&idx) = maps.strings.get(value) {
            return idx;
        }
        let idx = u32::try_from(self.strings.len()).expect("string index fits u32");
        let boxed: Box<str> = value.into();
        self.strings.push(boxed.clone());
        maps.strings.insert(boxed, idx);
        idx
    }

    fn intern_func(
        &mut self,
        canonical: &str,
        raw: &str,
        origin: FunctionOrigin,
        registry: &FunctionRegistry,
    ) -> u32 {
        let key: (Box<str>, Box<str>, FunctionOrigin) = (canonical.into(), raw.into(), origin);
        let maps = self.maps.get_or_insert_with(Box::default);
        if let Some(&idx) = maps.funcs.get(&key) {
            return idx;
        }
        let resolved = registry
            .lookup(canonical)
            .or_else(|| registry.lookup(raw))
            .cloned();
        let inline_lazy = if registry.builtin_only
            && let Some(entry) = resolved.as_ref()
            && entry.metadata().arg_mode == ArgMode::Lazy
        {
            match entry.metadata().canonical_name.as_str() {
                "IF" => Some(InlineLazy::If),
                "IFERROR" => Some(InlineLazy::IfError),
                "IFNA" => Some(InlineLazy::IfNa),
                "IFS" => Some(InlineLazy::Ifs),
                "SWITCH" => Some(InlineLazy::Switch),
                _ => None,
            }
        } else {
            None
        };
        let idx = u32::try_from(self.functions.len()).expect("function index fits u32");
        self.functions.push(CompiledFunc {
            canonical: key.0.clone(),
            raw: key.1.clone(),
            origin,
            resolved,
            inline_lazy,
        });
        maps.funcs.insert(key, idx);
        idx
    }

    fn push_expr(&mut self, expr: CompactExpr) -> ExprId {
        let id = u32::try_from(self.exprs.len()).expect("expression arena fits u32");
        self.exprs.push(expr);
        id
    }

    fn push_rare(&mut self, expr: &BoundExpr) -> ExprId {
        let idx = u32::try_from(self.rare.len()).expect("rare arena fits u32");
        self.rare.push(expr.clone());
        self.push_expr(CompactExpr::Rare(idx))
    }

    pub(crate) fn push_bound_cell(
        &mut self,
        entry: &BoundCellFormula,
        registry: &FunctionRegistry,
    ) -> usize {
        let sheet = self.intern_sheet(&entry.sheet_id, &entry.sheet_name);
        let (root, context) = if let Some(bound) = entry.result.bound.as_ref() {
            let root = self.lower_expr(&bound.root, registry);
            (Some(root), bound.context)
        } else {
            (None, FormulaContext::DynamicArray)
        };
        if let teburu_core::sheet::FormulaKind::DynamicArray { range: Some(range) } =
            entry.formula_kind
        {
            self.imported_spill_ranges
                .push((entry.sheet_id.clone(), entry.address, range));
        }
        let index = self.cells.len();
        self.cells.push(CompiledCell {
            sheet,
            root,
            context,
        });
        index
    }

    fn lower_expr(&mut self, expr: &BoundExpr, registry: &FunctionRegistry) -> ExprId {
        // Left-nested operator chains (e.g. `A1+A2+...`) can be very deep;
        // walk the left spine iteratively so lowering never overflows the stack.
        if matches!(
            expr.kind,
            BoundExprKind::Binary { .. } | BoundExprKind::Percent(_)
        ) {
            return self.lower_chain(expr, registry);
        }
        self.lower_non_chain(expr, registry)
    }

    fn lower_chain(&mut self, expr: &BoundExpr, registry: &FunctionRegistry) -> ExprId {
        let mut chain = Vec::with_capacity(8);
        let mut current = expr;
        while let BoundExprKind::Binary { left, .. } | BoundExprKind::Percent(left) = &current.kind
        {
            chain.push(current);
            current = left;
        }
        let mut acc = self.lower_non_chain(current, registry);
        for node in chain.into_iter().rev() {
            acc = match &node.kind {
                BoundExprKind::Binary { op, right, .. } => {
                    let rhs = self.lower_expr(right, registry);
                    self.push_expr(CompactExpr::Binary(*op, acc, rhs))
                }
                BoundExprKind::Percent(_) => self.push_expr(CompactExpr::Percent(acc)),
                _ => unreachable!("chain contains only Binary and Percent"),
            };
        }
        acc
    }

    fn lower_non_chain(&mut self, expr: &BoundExpr, registry: &FunctionRegistry) -> ExprId {
        match &expr.kind {
            BoundExprKind::Number(n) => self.push_expr(CompactExpr::Number(*n)),
            BoundExprKind::Boolean(b) => self.push_expr(CompactExpr::Bool(*b)),
            BoundExprKind::Error(e) => self.push_expr(CompactExpr::Error(*e)),
            BoundExprKind::Missing => self.push_expr(CompactExpr::Missing),
            BoundExprKind::Text(text) => {
                let idx = self.intern_string(text);
                self.push_expr(CompactExpr::Text(idx))
            }
            BoundExprKind::LocalRef(local) => self.push_expr(CompactExpr::Local(local.id)),
            BoundExprKind::Reference(reference) => {
                let ReferenceResolution::Local(SheetTarget::Single {
                    sheet_id,
                    sheet_name,
                }) = &reference.resolution
                else {
                    return self.push_rare(expr);
                };
                let sheet = self.intern_sheet(sheet_id, sheet_name);
                if matches!(
                    reference.bounds,
                    RangeRef::Cells { start, end } if start.addr() == end.addr()
                ) {
                    self.push_expr(CompactExpr::CellRef {
                        sheet,
                        addr: reference.bounds.top_left(),
                    })
                } else {
                    let idx = u32::try_from(self.ranges.len()).expect("range arena fits u32");
                    self.ranges.push((sheet, reference.bounds));
                    self.push_expr(CompactExpr::Range(idx))
                }
            }
            BoundExprKind::Unary { op, operand } => {
                let child = self.lower_expr(operand, registry);
                self.push_expr(CompactExpr::Unary(*op, child))
            }
            BoundExprKind::ImplicitIntersection(operand) => {
                let child = self.lower_expr(operand, registry);
                self.push_expr(CompactExpr::ImplicitIntersection(child))
            }
            BoundExprKind::Call {
                callee: None,
                target: CallTarget::Function(sym),
                args,
            } => {
                let Ok(args_len) = u16::try_from(args.len()) else {
                    return self.push_rare(expr);
                };
                // Keep ArgMode::Lazy functions on BoundExpr so CallArg::Lazy
                // requires no public enum changes; inline only the five hot
                // built-ins when no host/custom function can override them.
                let resolved = registry
                    .lookup(&sym.canonical_name)
                    .or_else(|| registry.lookup(&sym.raw_name));
                if let Some(entry) = resolved
                    && entry.metadata().arg_mode == ArgMode::Lazy
                {
                    let inline_ok = registry.builtin_only
                        && matches!(
                            entry.metadata().canonical_name.as_str(),
                            "IF" | "IFERROR" | "IFNA" | "IFS" | "SWITCH"
                        );
                    if !inline_ok {
                        return self.push_rare(expr);
                    }
                }
                let mut lowered = Vec::with_capacity(args.len());
                for arg in args {
                    lowered.push(self.lower_expr(arg, registry));
                }
                let Ok(args_start) = u32::try_from(self.args.len()) else {
                    return self.push_rare(expr);
                };
                self.args.extend(lowered);
                let func =
                    self.intern_func(&sym.canonical_name, &sym.raw_name, sym.origin, registry);
                self.push_expr(CompactExpr::Call {
                    func,
                    args_start,
                    args_len,
                })
            }
            BoundExprKind::Spill {
                operand,
                valid,
                reason,
                ..
            } => {
                let op = self.lower_expr(operand, registry);
                let reason_id = reason.as_deref().map(|r| self.intern_string(r));
                let idx = u32::try_from(self.spills.len()).expect("spill arena fits u32");
                self.spills.push(CompactSpill {
                    operand: op,
                    valid: *valid,
                    reason: reason_id,
                });
                self.push_expr(CompactExpr::Spill(idx))
            }
            BoundExprKind::Binary { .. } | BoundExprKind::Percent(_) => {
                self.lower_chain(expr, registry)
            }
            BoundExprKind::StructuredReference(_)
            | BoundExprKind::Name(_)
            | BoundExprKind::Call { .. }
            | BoundExprKind::Array(_)
            | BoundExprKind::Let { .. }
            | BoundExprKind::Lambda { .. } => self.push_rare(expr),
        }
    }

    pub(crate) fn finish(&mut self, mut diagnostics: Vec<Diagnostic>) {
        self.maps = None;
        diagnostics.sort();
        diagnostics.dedup();
        self.diagnostics = diagnostics;
        self.sheets.shrink_to_fit();
        self.functions.shrink_to_fit();
        self.strings.shrink_to_fit();
        self.ranges.shrink_to_fit();
        self.spills.shrink_to_fit();
        self.rare.shrink_to_fit();
        self.exprs.shrink_to_fit();
        self.args.shrink_to_fit();
        self.cells.shrink_to_fit();
        self.diagnostics.shrink_to_fit();
        self.imported_spill_ranges.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_expr_stays_sixteen_bytes() {
        assert!(std::mem::size_of::<CompactExpr>() <= 16);
    }
}
