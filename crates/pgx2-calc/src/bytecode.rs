#![forbid(unsafe_code)]

use crate::address::{CellCoord, CellRef, FullAxisRef, RangeRef};
use crate::fn_finance_eng::eval_finance_eng_function;
use crate::fn_logic_lookup::eval_logic_lookup_function;
use crate::fn_math::eval_math_function;
use crate::fn_stats::eval_stats_function;
use crate::fn_text_date::eval_text_date_function;
use crate::lexer_parser::{parse_formula_ast, BinaryOp, FormulaExpr, FormulaParseError, UnaryOp};
use crate::value::{CalcError, CalcMatrix, CalcValue, SECONDS_PER_DAY};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::cmp::Ordering;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyFootprint {
    pub cell_refs: Vec<CellRef>,
    pub range_refs: Vec<RangeRef>,
    pub axis_refs: Vec<FullAxisRef>,
    pub is_volatile: bool,
}

impl DependencyFootprint {
    pub fn referenced_coords_on_table(
        &self,
        current_table: &str,
        target_table: &str,
        target_rows: u32,
        target_cols: u32,
    ) -> Vec<CellCoord> {
        let matches_tbl = |qual: Option<&str>| -> bool {
            match qual {
                None => current_table.eq_ignore_ascii_case(target_table),
                Some(q) => q.eq_ignore_ascii_case(target_table),
            }
        };
        let mut out = Vec::new();
        for c in &self.cell_refs {
            if matches_tbl(c.table_name.as_deref())
                && c.coord.row < target_rows
                && c.coord.col < target_cols
            {
                out.push(c.coord);
            }
        }
        for r in &self.range_refs {
            if matches_tbl(r.table_name.as_deref()) && target_rows > 0 && target_cols > 0 {
                let r0 = r.start.row;
                let c0 = r.start.col;
                let r1 = r.end.row.min(target_rows - 1);
                let c1 = r.end.col.min(target_cols - 1);
                if r0 <= r1 && c0 <= c1 {
                    for row in r0..=r1 {
                        for col in c0..=c1 {
                            out.push(CellCoord::new(row, col));
                        }
                    }
                }
            }
        }
        for ax in &self.axis_refs {
            let qual = match ax {
                FullAxisRef::Columns { table_name, .. } => table_name.as_deref(),
                FullAxisRef::Rows { table_name, .. } => table_name.as_deref(),
            };
            if matches_tbl(qual) && target_rows > 0 && target_cols > 0 {
                let bounded = ax.to_bounded_range(target_rows, target_cols);
                for coord in bounded.iter_coords() {
                    out.push(coord);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BytecodeOp {
    PushConst(CalcValue),
    LoadCell(CellRef),
    LoadRange(RangeRef),
    LoadFullAxis(FullAxisRef),
    BuildArray {
        rows: usize,
        cols: usize,
    },
    Unary(UnaryOp),
    Binary(BinaryOp),
    CoerceZeroIfEmpty,
    Jump(usize),
    JumpIfFalsePop(usize),
    JumpIfFalseOrErrPop {
        false_target: usize,
        err_target: usize,
    },
    JumpIfNotErrorKeep(usize),
    JumpIfNotNaKeep(usize),
    CallBuiltin {
        name: String,
        argc: usize,
    },
}

/// Defines the `CellResolver` contract in `bytecode`.
pub trait CellResolver {
    fn current_table_name(&self) -> &str;
    fn table_dimensions(&self, table_name: Option<&str>) -> Option<(u32, u32)>;
    fn resolve_cell(&self, table_name: Option<&str>, coord: CellCoord) -> CalcValue;

    fn epoch_serial_now(&self) -> f64 {
        46_378.0
    }

    fn deterministic_seed(&self, caller: CellCoord, pc: usize) -> u64 {
        let r = (caller.row as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let c = (caller.col as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        r ^ c ^ ((pc as u64).wrapping_mul(0x94D0_49BB_1331_11EB))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledFormula {
    pub ops: Vec<BytecodeOp>,
    pub footprint: DependencyFootprint,
}

impl CompiledFormula {
    pub fn compile_str(raw: &str, budget: &SecurityBudget) -> Result<Self, FormulaParseError> {
        budget.validate()?;
        let ast = parse_formula_ast(raw, budget)?;
        Ok(Self::compile_ast(&ast))
    }

    pub fn compile_ast(ast: &FormulaExpr) -> Self {
        let mut compiler = BytecodeCompiler {
            ops: Vec::with_capacity(16),
            footprint: DependencyFootprint::default(),
        };
        compiler.emit_expr(ast);
        Self {
            ops: compiler.ops,
            footprint: compiler.footprint,
        }
    }

    pub fn execute(
        &self,
        caller: CellCoord,
        resolver: &dyn CellResolver,
        step_counter: &mut usize,
        budget: &SecurityBudget,
    ) -> CalcValue {
        match self.execute_checked(caller, resolver, step_counter, budget) {
            Ok(v) => v,
            Err(_) => CalcValue::Error(CalcError::Budget),
        }
    }

    pub fn execute_checked(
        &self,
        caller: CellCoord,
        resolver: &dyn CellResolver,
        step_counter: &mut usize,
        budget: &SecurityBudget,
    ) -> Result<CalcValue, BudgetViolation> {
        budget.validate()?;
        let mut stack: Vec<CalcValue> = Vec::with_capacity(16);
        let mut pc = 0usize;

        while pc < self.ops.len() {
            *step_counter += 1;
            budget.check_formula_eval_steps(*step_counter)?;

            match &self.ops[pc] {
                BytecodeOp::PushConst(val) => {
                    stack.push(val.clone());
                    pc += 1;
                }
                BytecodeOp::LoadCell(cref) => {
                    let tbl = cref.table_name.as_deref();
                    if let Some((rows, cols)) = resolver.table_dimensions(tbl) {
                        if cref.coord.row >= rows || cref.coord.col >= cols {
                            stack.push(CalcValue::Error(CalcError::Ref));
                        } else {
                            stack.push(resolver.resolve_cell(tbl, cref.coord));
                        }
                    } else {
                        stack.push(CalcValue::Error(CalcError::Ref));
                    }
                    pc += 1;
                }
                BytecodeOp::LoadRange(rref) => {
                    let val = load_range_matrix(rref, resolver, step_counter, budget)?;
                    stack.push(val);
                    pc += 1;
                }
                BytecodeOp::LoadFullAxis(ax) => {
                    let tbl = match ax {
                        FullAxisRef::Columns { table_name, .. } => table_name.as_deref(),
                        FullAxisRef::Rows { table_name, .. } => table_name.as_deref(),
                    };
                    if let Some((rows, cols)) = resolver.table_dimensions(tbl) {
                        let bounded = ax.to_bounded_range(rows, cols);
                        let val = load_range_matrix(&bounded, resolver, step_counter, budget)?;
                        stack.push(val);
                    } else {
                        stack.push(CalcValue::Error(CalcError::Ref));
                    }
                    pc += 1;
                }
                BytecodeOp::BuildArray { rows, cols } => {
                    let count = (*rows).saturating_mul(*cols);
                    if stack.len() < count {
                        stack.push(CalcValue::Error(CalcError::Value));
                    } else {
                        let split_at = stack.len() - count;
                        let elems = stack.split_off(split_at);
                        if *rows == 1 && *cols == 1 {
                            stack.push(elems.into_iter().next().unwrap_or(CalcValue::Empty));
                        } else {
                            stack.push(CalcValue::Array(CalcMatrix::new(*rows, *cols, elems)));
                        }
                    }
                    pc += 1;
                }
                BytecodeOp::Unary(op) => {
                    let v = stack.pop().unwrap_or(CalcValue::Empty);
                    stack.push(eval_unary_broadcast(*op, v));
                    pc += 1;
                }
                BytecodeOp::Binary(op) => {
                    let rhs = stack.pop().unwrap_or(CalcValue::Empty);
                    let lhs = stack.pop().unwrap_or(CalcValue::Empty);
                    stack.push(eval_binary_broadcast(*op, lhs, rhs));
                    pc += 1;
                }
                BytecodeOp::CoerceZeroIfEmpty => {
                    if let Some(top) = stack.last_mut() {
                        if matches!(top, CalcValue::Empty) {
                            *top = CalcValue::Number(0.0);
                        }
                    }
                    pc += 1;
                }
                BytecodeOp::Jump(target) => {
                    pc = *target;
                }
                BytecodeOp::JumpIfFalsePop(target) => {
                    let cond = stack.pop().unwrap_or(CalcValue::Empty);
                    match cond.coerce_bool() {
                        Ok(true) => pc += 1,
                        Ok(false) => pc = *target,
                        Err(e) => {
                            stack.push(CalcValue::Error(e));
                            return Ok(CalcValue::Error(e));
                        }
                    }
                }
                BytecodeOp::JumpIfFalseOrErrPop {
                    false_target,
                    err_target,
                } => {
                    let cond = stack.pop().unwrap_or(CalcValue::Empty);
                    match cond.coerce_bool() {
                        Ok(true) => pc += 1,
                        Ok(false) => pc = *false_target,
                        Err(e) => {
                            stack.push(CalcValue::Error(e));
                            pc = *err_target;
                        }
                    }
                }
                BytecodeOp::JumpIfNotErrorKeep(target) => {
                    let is_err = stack
                        .last()
                        .map(|v| matches!(v.scalar(), CalcValue::Error(_)))
                        .unwrap_or(false);
                    if is_err {
                        stack.pop();
                        pc += 1;
                    } else {
                        pc = *target;
                    }
                }
                BytecodeOp::JumpIfNotNaKeep(target) => {
                    let top_scalar = stack.last().map(|v| v.scalar()).unwrap_or(CalcValue::Empty);
                    if matches!(top_scalar, CalcValue::Error(CalcError::Na)) {
                        stack.pop();
                        pc += 1;
                    } else {
                        pc = *target;
                    }
                }
                BytecodeOp::CallBuiltin { name, argc } => {
                    let ac = *argc;
                    let args = if stack.len() >= ac {
                        stack.split_off(stack.len() - ac)
                    } else {
                        return Ok(CalcValue::Error(CalcError::Value));
                    };
                    let seed = resolver.deterministic_seed(caller, pc);
                    let now_serial = resolver.epoch_serial_now();
                    let result = dispatch_builtin_function(name, &args, caller, seed, now_serial);
                    stack.push(result);
                    pc += 1;
                }
            }
        }

        let final_val = stack.pop().unwrap_or(CalcValue::Empty);
        Ok(if matches!(final_val, CalcValue::Empty) {
            CalcValue::Number(0.0)
        } else {
            final_val
        })
    }
}

fn load_range_matrix(
    rref: &RangeRef,
    resolver: &dyn CellResolver,
    step_counter: &mut usize,
    budget: &SecurityBudget,
) -> Result<CalcValue, BudgetViolation> {
    let tbl = rref.table_name.as_deref();
    let Some((sheet_rows, sheet_cols)) = resolver.table_dimensions(tbl) else {
        return Ok(CalcValue::Error(CalcError::Ref));
    };
    if sheet_rows == 0
        || sheet_cols == 0
        || rref.start.row >= sheet_rows
        || rref.start.col >= sheet_cols
    {
        return Ok(CalcValue::Error(CalcError::Ref));
    }
    let end_r = rref.end.row.min(sheet_rows - 1);
    let end_c = rref.end.col.min(sheet_cols - 1);
    let rows = (end_r - rref.start.row + 1) as usize;
    let cols = (end_c - rref.start.col + 1) as usize;
    let total = rows.saturating_mul(cols);
    *step_counter = step_counter.saturating_add(total / 16);
    budget.check_formula_eval_steps(*step_counter)?;

    let mut vals = Vec::with_capacity(total);
    for r in rref.start.row..=end_r {
        for c in rref.start.col..=end_c {
            vals.push(resolver.resolve_cell(tbl, CellCoord::new(r, c)));
        }
    }
    Ok(CalcValue::Array(CalcMatrix::new(rows, cols, vals)))
}

pub fn dispatch_builtin_function(
    name: &str,
    args: &[CalcValue],
    caller: CellCoord,
    rng_seed: u64,
    epoch_serial_now: f64,
) -> CalcValue {
    if let Some(v) = eval_math_function(name, args, rng_seed) {
        return v;
    }
    if let Some(v) = eval_stats_function(name, args) {
        return v;
    }
    if let Some(v) = eval_logic_lookup_function(name, args, caller) {
        return v;
    }
    if let Some(v) = eval_text_date_function(name, args, epoch_serial_now) {
        return v;
    }
    if let Some(v) = eval_finance_eng_function(name, args) {
        return v;
    }
    CalcValue::Error(CalcError::Name)
}

fn eval_unary_scalar(op: UnaryOp, v: &CalcValue) -> CalcValue {
    let s = v.scalar();
    if let CalcValue::Error(e) = s {
        return CalcValue::Error(e);
    }
    match op {
        UnaryOp::Plus => match s {
            CalcValue::DurationSec(sec) => CalcValue::DurationSec(sec),
            CalcValue::DateSerial(d) => CalcValue::DateSerial(d),
            other => match other.coerce_f64() {
                Ok(n) => CalcValue::number(n),
                Err(e) => CalcValue::Error(e),
            },
        },
        UnaryOp::Neg => match s {
            CalcValue::DurationSec(sec) => CalcValue::DurationSec(-sec),
            other => match other.coerce_f64() {
                Ok(n) => CalcValue::number(-n),
                Err(e) => CalcValue::Error(e),
            },
        },
        UnaryOp::Percent => match s.coerce_f64() {
            Ok(n) => CalcValue::number(n / 100.0),
            Err(e) => CalcValue::Error(e),
        },
    }
}

fn eval_unary_broadcast(op: UnaryOp, v: CalcValue) -> CalcValue {
    match v {
        CalcValue::Array(m) => {
            let mapped: Vec<CalcValue> = m
                .values
                .iter()
                .map(|el| eval_unary_scalar(op, el))
                .collect();
            CalcValue::Array(CalcMatrix::new(m.rows, m.cols, mapped))
        }
        other => eval_unary_scalar(op, &other),
    }
}

fn eval_binary_scalar(op: BinaryOp, a: &CalcValue, b: &CalcValue) -> CalcValue {
    let sa = a.scalar();
    let sb = b.scalar();
    if let CalcValue::Error(e) = sa {
        return CalcValue::Error(e);
    }
    if let CalcValue::Error(e) = sb {
        return CalcValue::Error(e);
    }

    match op {
        BinaryOp::Concat => {
            let la = match sa.coerce_string() {
                Ok(s) => s,
                Err(e) => return CalcValue::Error(e),
            };
            let lb = match sb.coerce_string() {
                Ok(s) => s,
                Err(e) => return CalcValue::Error(e),
            };
            CalcValue::Text(format!("{}{}", la, lb))
        }
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            match sa.spreadsheet_cmp(&sb) {
                Ok(ord) => {
                    let res = match op {
                        BinaryOp::Eq => ord == Ordering::Equal,
                        BinaryOp::Ne => ord != Ordering::Equal,
                        BinaryOp::Lt => ord == Ordering::Less,
                        BinaryOp::Le => ord != Ordering::Greater,
                        BinaryOp::Gt => ord == Ordering::Greater,
                        BinaryOp::Ge => ord != Ordering::Less,
                        _ => false,
                    };
                    CalcValue::Bool(res)
                }
                Err(e) => CalcValue::Error(e),
            }
        }
        BinaryOp::Add => match (&sa, &sb) {
            (CalcValue::DurationSec(s1), CalcValue::DurationSec(s2)) => {
                CalcValue::DurationSec(s1 + s2)
            }
            (CalcValue::DateSerial(d), CalcValue::DurationSec(s))
            | (CalcValue::DurationSec(s), CalcValue::DateSerial(d)) => {
                CalcValue::DateSerial(d + (s / SECONDS_PER_DAY))
            }
            (CalcValue::DateSerial(d), CalcValue::Number(n))
            | (CalcValue::Number(n), CalcValue::DateSerial(d)) => CalcValue::DateSerial(d + n),
            _ => match (sa.coerce_f64(), sb.coerce_f64()) {
                (Ok(na), Ok(nb)) => CalcValue::number(na + nb),
                (Err(e), _) | (_, Err(e)) => CalcValue::Error(e),
            },
        },
        BinaryOp::Sub => match (&sa, &sb) {
            (CalcValue::DurationSec(s1), CalcValue::DurationSec(s2)) => {
                CalcValue::DurationSec(s1 - s2)
            }
            (CalcValue::DateSerial(d), CalcValue::DurationSec(s)) => {
                CalcValue::DateSerial(d - (s / SECONDS_PER_DAY))
            }
            (CalcValue::DateSerial(d), CalcValue::Number(n)) => CalcValue::DateSerial(d - n),
            _ => match (sa.coerce_f64(), sb.coerce_f64()) {
                (Ok(na), Ok(nb)) => CalcValue::number(na - nb),
                (Err(e), _) | (_, Err(e)) => CalcValue::Error(e),
            },
        },
        BinaryOp::Mul => match (&sa, &sb) {
            (CalcValue::DurationSec(s), CalcValue::Number(n))
            | (CalcValue::Number(n), CalcValue::DurationSec(s)) => CalcValue::DurationSec(s * n),
            _ => match (sa.coerce_f64(), sb.coerce_f64()) {
                (Ok(na), Ok(nb)) => CalcValue::number(na * nb),
                (Err(e), _) | (_, Err(e)) => CalcValue::Error(e),
            },
        },
        BinaryOp::Div => match (&sa, &sb) {
            (CalcValue::DurationSec(s), CalcValue::Number(n)) => {
                if *n == 0.0 {
                    CalcValue::Error(CalcError::DivZero)
                } else {
                    CalcValue::DurationSec(s / n)
                }
            }
            (CalcValue::DurationSec(s1), CalcValue::DurationSec(s2)) => {
                if *s2 == 0.0 {
                    CalcValue::Error(CalcError::DivZero)
                } else {
                    CalcValue::number(s1 / s2)
                }
            }
            _ => match (sa.coerce_f64(), sb.coerce_f64()) {
                (Ok(na), Ok(nb)) => {
                    if nb == 0.0 {
                        CalcValue::Error(CalcError::DivZero)
                    } else {
                        CalcValue::number(na / nb)
                    }
                }
                (Err(e), _) | (_, Err(e)) => CalcValue::Error(e),
            },
        },
        BinaryOp::Pow => match (sa.coerce_f64(), sb.coerce_f64()) {
            (Ok(na), Ok(nb)) => CalcValue::number(na.powf(nb)),
            (Err(e), _) | (_, Err(e)) => CalcValue::Error(e),
        },
    }
}

fn eval_binary_broadcast(op: BinaryOp, lhs: CalcValue, rhs: CalcValue) -> CalcValue {
    match (&lhs, &rhs) {
        (CalcValue::Array(ma), CalcValue::Array(mb)) => {
            let rows = ma.rows.max(mb.rows);
            let cols = ma.cols.max(mb.cols);
            let mut out = Vec::with_capacity(rows * cols);
            for r in 0..rows {
                for c in 0..cols {
                    let va = if ma.rows == 1 && ma.cols == 1 {
                        ma.get(0, 0)
                    } else if ma.rows == 1 && c < ma.cols {
                        ma.get(0, c)
                    } else if ma.cols == 1 && r < ma.rows {
                        ma.get(r, 0)
                    } else if r < ma.rows && c < ma.cols {
                        ma.get(r, c)
                    } else {
                        &CalcValue::Error(CalcError::Na)
                    };
                    let vb = if mb.rows == 1 && mb.cols == 1 {
                        mb.get(0, 0)
                    } else if mb.rows == 1 && c < mb.cols {
                        mb.get(0, c)
                    } else if mb.cols == 1 && r < mb.rows {
                        mb.get(r, 0)
                    } else if r < mb.rows && c < mb.cols {
                        mb.get(r, c)
                    } else {
                        &CalcValue::Error(CalcError::Na)
                    };
                    out.push(eval_binary_scalar(op, va, vb));
                }
            }
            CalcValue::Array(CalcMatrix::new(rows, cols, out))
        }
        (CalcValue::Array(ma), scalar) => {
            let out: Vec<CalcValue> = ma
                .values
                .iter()
                .map(|el| eval_binary_scalar(op, el, scalar))
                .collect();
            CalcValue::Array(CalcMatrix::new(ma.rows, ma.cols, out))
        }
        (scalar, CalcValue::Array(mb)) => {
            let out: Vec<CalcValue> = mb
                .values
                .iter()
                .map(|el| eval_binary_scalar(op, scalar, el))
                .collect();
            CalcValue::Array(CalcMatrix::new(mb.rows, mb.cols, out))
        }
        _ => eval_binary_scalar(op, &lhs, &rhs),
    }
}

struct BytecodeCompiler {
    ops: Vec<BytecodeOp>,
    footprint: DependencyFootprint,
}

impl BytecodeCompiler {
    fn emit_expr(&mut self, expr: &FormulaExpr) {
        match expr {
            FormulaExpr::EmptyArg => self.ops.push(BytecodeOp::PushConst(CalcValue::Empty)),
            FormulaExpr::Number(n) => self.ops.push(BytecodeOp::PushConst(CalcValue::number(*n))),
            FormulaExpr::Text(s) => {
                self.ops
                    .push(BytecodeOp::PushConst(CalcValue::Text(s.clone())));
            }
            FormulaExpr::Bool(b) => self.ops.push(BytecodeOp::PushConst(CalcValue::Bool(*b))),
            FormulaExpr::Error(e) => self.ops.push(BytecodeOp::PushConst(CalcValue::Error(*e))),
            FormulaExpr::Cell(cref) => {
                self.footprint.cell_refs.push(cref.clone());
                self.ops.push(BytecodeOp::LoadCell(cref.clone()));
            }
            FormulaExpr::Range(rref) => {
                self.footprint.range_refs.push(rref.clone());
                self.ops.push(BytecodeOp::LoadRange(rref.clone()));
            }
            FormulaExpr::FullAxis(ax) => {
                self.footprint.axis_refs.push(ax.clone());
                self.ops.push(BytecodeOp::LoadFullAxis(ax.clone()));
            }
            FormulaExpr::ArrayLiteral {
                rows,
                cols,
                elements,
            } => {
                for el in elements {
                    self.emit_expr(el);
                }
                self.ops.push(BytecodeOp::BuildArray {
                    rows: *rows,
                    cols: *cols,
                });
            }
            FormulaExpr::Unary { op, expr } => {
                self.emit_expr(expr);
                self.ops.push(BytecodeOp::Unary(*op));
            }
            FormulaExpr::Binary { op, lhs, rhs } => {
                self.emit_expr(lhs);
                self.emit_expr(rhs);
                self.ops.push(BytecodeOp::Binary(*op));
            }
            FormulaExpr::FunctionCall { name, args } => {
                let upper = name.to_ascii_uppercase();
                if matches!(upper.as_str(), "RAND" | "RANDBETWEEN" | "TODAY" | "NOW") {
                    self.footprint.is_volatile = true;
                }
                if upper == "IF" && !args.is_empty() && args.len() <= 3 {
                    self.emit_short_circuit_if(args);
                    return;
                }
                if upper == "IFS" && args.len() >= 2 && args.len().is_multiple_of(2) {
                    self.emit_short_circuit_ifs(args);
                    return;
                }
                if upper == "IFERROR" && args.len() == 2 {
                    self.emit_short_circuit_iferror(args, false);
                    return;
                }
                if upper == "IFNA" && args.len() == 2 {
                    self.emit_short_circuit_iferror(args, true);
                    return;
                }
                if (upper == "ROW" || upper == "COLUMN")
                    && args.len() == 1
                    && self.try_emit_ref_coord(&upper, &args[0])
                {
                    return;
                }
                for a in args {
                    self.emit_expr(a);
                }
                self.ops.push(BytecodeOp::CallBuiltin {
                    name: upper,
                    argc: args.len(),
                });
            }
        }
    }

    fn emit_short_circuit_if(&mut self, args: &[FormulaExpr]) {
        self.emit_expr(&args[0]);
        let jfalse_idx = self.ops.len();
        self.ops.push(BytecodeOp::JumpIfFalseOrErrPop {
            false_target: 0,
            err_target: 0,
        });

        if let Some(t_expr) = args.get(1) {
            if matches!(t_expr, FormulaExpr::EmptyArg) {
                self.ops.push(BytecodeOp::PushConst(CalcValue::Number(0.0)));
            } else {
                self.emit_expr(t_expr);
                self.ops.push(BytecodeOp::CoerceZeroIfEmpty);
            }
        } else {
            self.ops.push(BytecodeOp::PushConst(CalcValue::Bool(true)));
        }

        let jend_idx = self.ops.len();
        self.ops.push(BytecodeOp::Jump(0));

        let else_pc = self.ops.len();

        if let Some(f_expr) = args.get(2) {
            if matches!(f_expr, FormulaExpr::EmptyArg) {
                self.ops.push(BytecodeOp::PushConst(CalcValue::Number(0.0)));
            } else {
                self.emit_expr(f_expr);
                self.ops.push(BytecodeOp::CoerceZeroIfEmpty);
            }
        } else {
            self.ops.push(BytecodeOp::PushConst(CalcValue::Bool(false)));
        }

        let end_pc = self.ops.len();
        self.ops[jfalse_idx] = BytecodeOp::JumpIfFalseOrErrPop {
            false_target: else_pc,
            err_target: end_pc,
        };
        self.ops[jend_idx] = BytecodeOp::Jump(end_pc);
    }

    fn emit_short_circuit_ifs(&mut self, args: &[FormulaExpr]) {
        let pair_count = args.len() / 2;
        let mut cond_jumps: Vec<(usize, usize)> = Vec::with_capacity(pair_count);
        let mut end_jumps: Vec<usize> = Vec::with_capacity(pair_count);

        for p in 0..pair_count {
            self.emit_expr(&args[p * 2]);
            let j_idx = self.ops.len();
            self.ops.push(BytecodeOp::JumpIfFalseOrErrPop {
                false_target: 0,
                err_target: 0,
            });
            let val_expr = &args[p * 2 + 1];
            if matches!(val_expr, FormulaExpr::EmptyArg) {
                self.ops.push(BytecodeOp::PushConst(CalcValue::Number(0.0)));
            } else {
                self.emit_expr(val_expr);
                self.ops.push(BytecodeOp::CoerceZeroIfEmpty);
            }
            let end_j = self.ops.len();
            self.ops.push(BytecodeOp::Jump(0));
            end_jumps.push(end_j);
            let next_pc = self.ops.len();
            cond_jumps.push((j_idx, next_pc));
        }

        self.ops
            .push(BytecodeOp::PushConst(CalcValue::Error(CalcError::Na)));
        let end_pc = self.ops.len();

        for (j_idx, next_pc) in cond_jumps {
            self.ops[j_idx] = BytecodeOp::JumpIfFalseOrErrPop {
                false_target: next_pc,
                err_target: end_pc,
            };
        }
        for end_j in end_jumps {
            self.ops[end_j] = BytecodeOp::Jump(end_pc);
        }
    }

    fn emit_short_circuit_iferror(&mut self, args: &[FormulaExpr], na_only: bool) {
        self.emit_expr(&args[0]);
        let jkeep_idx = self.ops.len();
        if na_only {
            self.ops.push(BytecodeOp::JumpIfNotNaKeep(0));
        } else {
            self.ops.push(BytecodeOp::JumpIfNotErrorKeep(0));
        }
        self.emit_expr(&args[1]);
        self.ops.push(BytecodeOp::CoerceZeroIfEmpty);
        let end_pc = self.ops.len();
        if na_only {
            self.ops[jkeep_idx] = BytecodeOp::JumpIfNotNaKeep(end_pc);
        } else {
            self.ops[jkeep_idx] = BytecodeOp::JumpIfNotErrorKeep(end_pc);
        }
    }

    fn try_emit_ref_coord(&mut self, upper_name: &str, arg: &FormulaExpr) -> bool {
        match arg {
            FormulaExpr::Cell(cref) => {
                let n = if upper_name == "ROW" {
                    (cref.coord.row + 1) as f64
                } else {
                    (cref.coord.col + 1) as f64
                };
                self.ops.push(BytecodeOp::PushConst(CalcValue::Number(n)));
                true
            }
            FormulaExpr::Range(rref) => {
                if upper_name == "ROW" {
                    let rc = rref.row_count() as usize;
                    if rc == 1 {
                        self.ops.push(BytecodeOp::PushConst(CalcValue::Number(
                            (rref.start.row + 1) as f64,
                        )));
                    } else {
                        let vals: Vec<CalcValue> = (rref.start.row..=rref.end.row)
                            .map(|r| CalcValue::Number((r + 1) as f64))
                            .collect();
                        self.ops
                            .push(BytecodeOp::PushConst(CalcValue::Array(CalcMatrix::new(
                                rc, 1, vals,
                            ))));
                    }
                } else {
                    let cc = rref.col_count() as usize;
                    if cc == 1 {
                        self.ops.push(BytecodeOp::PushConst(CalcValue::Number(
                            (rref.start.col + 1) as f64,
                        )));
                    } else {
                        let vals: Vec<CalcValue> = (rref.start.col..=rref.end.col)
                            .map(|c| CalcValue::Number((c + 1) as f64))
                            .collect();
                        self.ops
                            .push(BytecodeOp::PushConst(CalcValue::Array(CalcMatrix::new(
                                1, cc, vals,
                            ))));
                    }
                }
                true
            }
            _ => false,
        }
    }
}
