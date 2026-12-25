#![forbid(unsafe_code)]

use crate::address::{col_index_to_letters, CellCoord, CellRef, MAX_CALC_COLS, MAX_CALC_ROWS};
use crate::value::{CalcError, CalcMatrix, CalcValue, CriteriaPredicate};
use std::cmp::Ordering;

/// Constant `LOGIC_LOOKUP_FUNCTION_NAMES` (LOGIC LOOKUP FUNCTION NAMES).
pub const LOGIC_LOOKUP_FUNCTION_NAMES: &[&str] = &[
    "IF",
    "IFS",
    "IFERROR",
    "IFNA",
    "SWITCH",
    "AND",
    "OR",
    "XOR",
    "NOT",
    "TRUE",
    "FALSE",
    "ISBLANK",
    "ISERR",
    "ISERROR",
    "ISNA",
    "ISLOGICAL",
    "ISNUMBER",
    "ISTEXT",
    "ISNONTEXT",
    "ISEVEN",
    "ISODD",
    "ISDATE",
    "ISDURATION",
    "ERROR.TYPE",
    "TYPE",
    "N",
    "NA",
    "COALESCE",
    "VLOOKUP",
    "HLOOKUP",
    "XLOOKUP",
    "LOOKUP",
    "INDEX",
    "MATCH",
    "XMATCH",
    "CHOOSE",
    "ROW",
    "COLUMN",
    "ROWS",
    "COLUMNS",
    "ADDRESS",
    "TRANSPOSE",
    "MMULT",
    "MDETERM",
    "MINVERSE",
    "MUNIT",
    "UNIQUE",
    "SORT",
    "FILTER",
    "TAKE",
    "DROP",
    "FLATTEN",
    "TOCOL",
    "TOROW",
    "SEQUENCE",
    "HSTACK",
    "VSTACK",
    "CHOOSECOLS",
];

fn as_matrix(v: &CalcValue) -> Result<CalcMatrix, CalcError> {
    match v {
        CalcValue::Error(e) => Err(*e),
        CalcValue::Array(m) => Ok(m.clone()),
        other => Ok(CalcMatrix::single(other.clone())),
    }
}

fn collect_bool_args(args: &[CalcValue]) -> Result<Vec<bool>, CalcError> {
    let mut out = Vec::new();
    for a in args {
        match a {
            CalcValue::Error(e) => return Err(*e),
            CalcValue::Array(m) => {
                let mut flat = Vec::with_capacity(m.values.len());
                m.flatten_scalars(&mut flat);
                for cell in flat {
                    match cell {
                        CalcValue::Error(e) => return Err(e),
                        CalcValue::Bool(b) => out.push(b),
                        CalcValue::Number(n) | CalcValue::DateSerial(n) => {
                            if n.is_nan() {
                                return Err(CalcError::Num);
                            }
                            out.push(n != 0.0);
                        }
                        CalcValue::DurationSec(s) => out.push(s != 0.0),
                        _ => {}
                    }
                }
            }
            CalcValue::Empty => {}
            other => out.push(other.coerce_bool()?),
        }
    }
    Ok(out)
}

fn matrix_to_vector(m: &CalcMatrix) -> Vec<CalcValue> {
    m.values.clone()
}

fn vector_match_index(
    lookup: &CalcValue,
    vec: &[CalcValue],
    match_mode: i32,
    search_mode: i32,
) -> Result<usize, CalcError> {
    let lk = lookup.scalar();
    if let CalcValue::Error(e) = lk {
        return Err(e);
    }
    if vec.is_empty() {
        return Err(CalcError::Na);
    }

    let indices: Vec<usize> = if search_mode < 0 {
        (0..vec.len()).rev().collect()
    } else {
        (0..vec.len()).collect()
    };

    if match_mode == 2 {
        let pred = CriteriaPredicate::compile(&lk);
        for idx in indices {
            if pred.matches(&vec[idx]) {
                return Ok(idx);
            }
        }
        return Err(CalcError::Na);
    }

    if match_mode == 0 {
        let use_wildcard = matches!(&lk, CalcValue::Text(s) if s.contains('*') || s.contains('?') || s.contains('~'));
        if use_wildcard {
            let pred = CriteriaPredicate::compile(&lk);
            for idx in indices {
                if pred.matches(&vec[idx]) {
                    return Ok(idx);
                }
            }
            return Err(CalcError::Na);
        }
        for idx in indices {
            let cand = vec[idx].scalar();
            if matches!(cand, CalcValue::Error(_)) {
                continue;
            }
            if same_kind_for_lookup(&lk, &cand) && lk.spreadsheet_cmp(&cand)? == Ordering::Equal {
                return Ok(idx);
            }
        }
        return Err(CalcError::Na);
    }

    if match_mode > 0 {
        let mut best: Option<(usize, CalcValue)> = None;
        for idx in indices {
            let cand = vec[idx].scalar();
            if matches!(cand, CalcValue::Error(_) | CalcValue::Empty) {
                continue;
            }
            if !same_kind_for_lookup(&lk, &cand) {
                continue;
            }
            let ord = cand.spreadsheet_cmp(&lk)?;
            if ord == Ordering::Equal {
                return Ok(idx);
            }
            if match_mode == 1 && ord == Ordering::Greater {
                match &best {
                    None => best = Some((idx, cand)),
                    Some((_, prev)) => {
                        if cand.spreadsheet_cmp(prev)? == Ordering::Less {
                            best = Some((idx, cand));
                        }
                    }
                }
            }
        }
        if let Some((idx, _)) = best {
            return Ok(idx);
        }
        return Err(CalcError::Na);
    }

    let mut best: Option<(usize, CalcValue)> = None;
    for idx in indices {
        let cand = vec[idx].scalar();
        if matches!(cand, CalcValue::Error(_) | CalcValue::Empty) {
            continue;
        }
        if !same_kind_for_lookup(&lk, &cand) {
            continue;
        }
        let ord = cand.spreadsheet_cmp(&lk)?;
        if ord == Ordering::Equal {
            return Ok(idx);
        }
        if ord == Ordering::Less {
            match &best {
                None => best = Some((idx, cand)),
                Some((_, prev)) => {
                    if cand.spreadsheet_cmp(prev)? == Ordering::Greater {
                        best = Some((idx, cand));
                    }
                }
            }
        }
    }
    best.map(|(i, _)| i).ok_or(CalcError::Na)
}

fn legacy_match_index(
    lookup: &CalcValue,
    vec: &[CalcValue],
    match_type: i32,
) -> Result<usize, CalcError> {
    match match_type {
        0 => vector_match_index(lookup, vec, 0, 1),
        v if v > 0 => vector_match_index(lookup, vec, -1, 1),
        _ => vector_match_index(lookup, vec, 1, 1),
    }
}

fn same_kind_for_lookup(a: &CalcValue, b: &CalcValue) -> bool {
    matches!(
        (a, b),
        (
            CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_),
            CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_)
        ) | (CalcValue::Text(_), CalcValue::Text(_))
            | (CalcValue::Bool(_), CalcValue::Bool(_))
            | (CalcValue::Empty, CalcValue::Empty)
    )
}

fn matrix_to_f64_grid(m: &CalcMatrix) -> Result<Vec<Vec<f64>>, CalcError> {
    let mut rows = Vec::with_capacity(m.rows);
    for r in 0..m.rows {
        let mut row = Vec::with_capacity(m.cols);
        for c in 0..m.cols {
            let v = m.get(r, c);
            if matches!(v, CalcValue::Empty) {
                return Err(CalcError::Value);
            }
            row.push(v.coerce_f64()?);
        }
        rows.push(row);
    }
    Ok(rows)
}

fn lu_determinant(mut a: Vec<Vec<f64>>) -> Result<f64, CalcError> {
    let n = a.len();
    if n == 0 || a.iter().any(|r| r.len() != n) {
        return Err(CalcError::Value);
    }
    let mut sign = 1.0f64;
    for col in 0..n {
        let mut pivot_row = col;
        let mut max_abs = a[col][col].abs();
        for (r, row) in a.iter().enumerate().take(n).skip(col + 1) {
            let cand = row[col].abs();
            if cand > max_abs {
                max_abs = cand;
                pivot_row = r;
            }
        }
        if max_abs < 1e-15 {
            return Ok(0.0);
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            sign = -sign;
        }
        let piv = a[col][col];
        let pivot_vals: Vec<f64> = a[col][col..n].to_vec();
        for row in a.iter_mut().take(n).skip(col + 1) {
            let factor = row[col] / piv;
            for (dst, &pv) in row[col..n].iter_mut().zip(pivot_vals.iter()) {
                *dst -= factor * pv;
            }
        }
    }
    let mut det = sign;
    for (i, row) in a.iter().enumerate().take(n) {
        det *= row[i];
    }
    if det.is_finite() {
        Ok(det)
    } else {
        Err(CalcError::Num)
    }
}

fn gauss_jordan_inverse(mut a: Vec<Vec<f64>>) -> Result<CalcMatrix, CalcError> {
    let n = a.len();
    if n == 0 || a.iter().any(|r| r.len() != n) {
        return Err(CalcError::Value);
    }
    let mut inv = vec![vec![0.0f64; n]; n];
    for (i, row) in inv.iter_mut().enumerate().take(n) {
        row[i] = 1.0;
    }

    for col in 0..n {
        let mut pivot_row = col;
        let mut max_abs = a[col][col].abs();
        for (r, row) in a.iter().enumerate().take(n).skip(col + 1) {
            let cand = row[col].abs();
            if cand > max_abs {
                max_abs = cand;
                pivot_row = r;
            }
        }
        if max_abs < 1e-13 {
            return Err(CalcError::Num);
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            inv.swap(col, pivot_row);
        }
        let piv = a[col][col];
        for c in 0..n {
            a[col][c] /= piv;
            inv[col][c] /= piv;
        }
        for r in 0..n {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor == 0.0 {
                continue;
            }
            for c in 0..n {
                a[r][c] -= factor * a[col][c];
                inv[r][c] -= factor * inv[col][c];
            }
        }
    }

    let mut out = Vec::with_capacity(n * n);
    for row in inv.iter().take(n) {
        for &val in row.iter().take(n) {
            if !val.is_finite() {
                return Err(CalcError::Num);
            }
            out.push(CalcValue::number(val));
        }
    }
    Ok(CalcMatrix::new(n, n, out))
}

fn mat_or_single_result(m: CalcMatrix) -> CalcValue {
    if m.rows == 1 && m.cols == 1 {
        m.top_left()
    } else {
        CalcValue::Array(m)
    }
}

/// Computes or performs `eval_logic_lookup_function` in `fn_logic_lookup`.
pub fn eval_logic_lookup_function(
    name: &str,
    args: &[CalcValue],
    caller: CellCoord,
) -> Option<CalcValue> {
    let res: Result<CalcValue, CalcError> = (|| match name {
        "TRUE" => Ok(CalcValue::Bool(true)),
        "FALSE" => Ok(CalcValue::Bool(false)),
        "NOT" => {
            let b = args.first().ok_or(CalcError::Value)?.coerce_bool()?;
            Ok(CalcValue::Bool(!b))
        }
        "AND" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let bs = collect_bool_args(args)?;
            if bs.is_empty() {
                return Err(CalcError::Value);
            }
            Ok(CalcValue::Bool(bs.into_iter().all(|x| x)))
        }
        "OR" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let bs = collect_bool_args(args)?;
            if bs.is_empty() {
                return Err(CalcError::Value);
            }
            Ok(CalcValue::Bool(bs.into_iter().any(|x| x)))
        }
        "XOR" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let bs = collect_bool_args(args)?;
            if bs.is_empty() {
                return Err(CalcError::Value);
            }
            let ones = bs.into_iter().filter(|&x| x).count();
            Ok(CalcValue::Bool(ones % 2 == 1))
        }
        "IF" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let cond = args[0].coerce_bool()?;
            if cond {
                let tv = args.get(1).cloned().unwrap_or(CalcValue::Bool(true));
                Ok(if matches!(tv, CalcValue::Empty) {
                    CalcValue::Number(0.0)
                } else {
                    tv
                })
            } else {
                let fv = args.get(2).cloned().unwrap_or(CalcValue::Bool(false));
                Ok(if matches!(fv, CalcValue::Empty) {
                    CalcValue::Number(0.0)
                } else {
                    fv
                })
            }
        }
        "IFS" => {
            if args.len() < 2 || !args.len().is_multiple_of(2) {
                return Err(CalcError::Value);
            }
            let mut idx = 0usize;
            while idx + 1 < args.len() {
                if args[idx].coerce_bool()? {
                    return Ok(args[idx + 1].clone());
                }
                idx += 2;
            }
            Err(CalcError::Na)
        }
        "IFERROR" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            match args[0].scalar() {
                CalcValue::Error(_) => Ok(args[1].clone()),
                _ => Ok(args[0].clone()),
            }
        }
        "IFNA" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            match args[0].scalar() {
                CalcValue::Error(CalcError::Na) => Ok(args[1].clone()),
                CalcValue::Error(e) => Err(e),
                _ => Ok(args[0].clone()),
            }
        }
        "SWITCH" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let target = args[0].scalar();
            if let CalcValue::Error(e) = target {
                return Err(e);
            }
            let rem = &args[1..];
            let pair_count = rem.len() / 2;
            for p in 0..pair_count {
                let k = rem[p * 2].scalar();
                if same_kind_for_lookup(&target, &k)
                    && target.spreadsheet_cmp(&k)? == Ordering::Equal
                {
                    return Ok(rem[p * 2 + 1].clone());
                }
            }
            if rem.len() % 2 == 1 {
                Ok(rem[rem.len() - 1].clone())
            } else {
                Err(CalcError::Na)
            }
        }
        "ISBLANK" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(v, CalcValue::Empty)))
        }
        "ISERR" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(
                v,
                CalcValue::Error(e) if e != CalcError::Na
            )))
        }
        "ISERROR" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(v, CalcValue::Error(_))))
        }
        "ISNA" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(
                v,
                CalcValue::Error(CalcError::Na)
            )))
        }
        "ISLOGICAL" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(v, CalcValue::Bool(_))))
        }
        "ISNUMBER" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(
                v,
                CalcValue::Number(_) | CalcValue::DateSerial(_) | CalcValue::DurationSec(_)
            )))
        }
        "ISTEXT" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(v, CalcValue::Text(_))))
        }
        "ISNONTEXT" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(!matches!(v, CalcValue::Text(_))))
        }
        "ISEVEN" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            if matches!(v, CalcValue::Bool(_)) {
                return Err(CalcError::Value);
            }
            let n = v.coerce_f64()?.trunc() as i64;
            Ok(CalcValue::Bool(n % 2 == 0))
        }
        "ISODD" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            if matches!(v, CalcValue::Bool(_)) {
                return Err(CalcError::Value);
            }
            let n = v.coerce_f64()?.trunc() as i64;
            Ok(CalcValue::Bool(n % 2 != 0))
        }
        "ISDATE" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(v, CalcValue::DateSerial(_))))
        }
        "ISDURATION" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            Ok(CalcValue::Bool(matches!(v, CalcValue::DurationSec(_))))
        }
        "ERROR.TYPE" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            match v {
                CalcValue::Error(e) => Ok(CalcValue::Number(e.excel_error_type() as f64)),
                _ => Err(CalcError::Na),
            }
        }
        "TYPE" => {
            let v = args.first().ok_or(CalcError::Value)?;
            let code = match v {
                CalcValue::Array(_) => 64.0,
                CalcValue::Error(_) => 16.0,
                CalcValue::Bool(_) => 4.0,
                CalcValue::Text(_) => 2.0,
                CalcValue::Empty
                | CalcValue::Number(_)
                | CalcValue::DateSerial(_)
                | CalcValue::DurationSec(_) => 1.0,
            };
            Ok(CalcValue::Number(code))
        }
        "N" => {
            let v = args.first().ok_or(CalcError::Value)?.scalar();
            match v {
                CalcValue::Number(n) | CalcValue::DateSerial(n) => Ok(CalcValue::number(n)),
                CalcValue::DurationSec(s) => Ok(CalcValue::number(s / 86_400.0)),
                CalcValue::Bool(b) => Ok(CalcValue::Number(if b { 1.0 } else { 0.0 })),
                CalcValue::Error(e) => Err(e),
                _ => Ok(CalcValue::Number(0.0)),
            }
        }
        "NA" => Err(CalcError::Na),
        "COALESCE" => {
            for a in args {
                let s = a.scalar();
                match s {
                    CalcValue::Error(e) => return Err(e),
                    CalcValue::Empty => continue,
                    CalcValue::Text(ref t) if t.is_empty() => continue,
                    other => return Ok(other),
                }
            }
            Ok(CalcValue::Empty)
        }
        "CHOOSE" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let idx = args[0].coerce_f64()?.trunc() as isize;
            if idx < 1 || (idx as usize) >= args.len() {
                return Err(CalcError::Value);
            }
            Ok(args[idx as usize].clone())
        }
        "ROW" => Ok(CalcValue::Number((caller.row + 1) as f64)),
        "COLUMN" => Ok(CalcValue::Number((caller.col + 1) as f64)),
        "ROWS" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::Number(m.rows as f64))
        }
        "COLUMNS" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            Ok(CalcValue::Number(m.cols as f64))
        }
        "ADDRESS" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let r1 = args[0].coerce_f64()?.trunc() as i64;
            let c1 = args[1].coerce_f64()?.trunc() as i64;
            if r1 < 1 || r1 > (MAX_CALC_ROWS as i64) || c1 < 1 || c1 > (MAX_CALC_COLS as i64) {
                return Err(CalcError::Value);
            }
            let abs_num = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;
            let a1_style = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(true);
            let sheet_opt = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_string())
                .transpose()?;

            let (abs_row, abs_col) = match abs_num {
                1 => (true, true),
                2 => (true, false),
                3 => (false, true),
                4 => (false, false),
                _ => return Err(CalcError::Value),
            };

            if a1_style {
                let cref = CellRef {
                    table_name: sheet_opt.filter(|s| !s.is_empty()),
                    coord: CellCoord::new((r1 - 1) as u32, (c1 - 1) as u32),
                    abs_col,
                    abs_row,
                };
                Ok(CalcValue::Text(cref.format_a1()))
            } else {
                let r_part = if abs_row {
                    format!("R{}", r1)
                } else {
                    format!("R[{}]", r1)
                };
                let c_part = if abs_col {
                    format!("C{}", c1)
                } else {
                    format!("C[{}]", c1)
                };
                let prefix = match sheet_opt {
                    Some(sh) if !sh.is_empty() => format!("{}::", col_or_quote_sheet(&sh)),
                    _ => String::new(),
                };
                Ok(CalcValue::Text(format!("{}{}{}", prefix, r_part, c_part)))
            }
        }
        "INDEX" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mat = as_matrix(&args[0])?;
            let row_num = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as isize;
            let col_num_opt = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .map(|v| v.trunc() as isize);

            if row_num < 0 || col_num_opt.unwrap_or(0) < 0 {
                return Err(CalcError::Value);
            }

            if mat.rows == 1 && col_num_opt.is_none() && row_num >= 1 {
                if (row_num as usize) > mat.cols {
                    return Err(CalcError::Ref);
                }
                return Ok(mat.get(0, (row_num as usize) - 1).clone());
            }

            let col_num = col_num_opt.unwrap_or(if mat.cols == 1 { 1 } else { 0 });

            if row_num == 0 && col_num == 0 {
                return Ok(mat_or_single_result(mat));
            }
            if row_num == 0 {
                let c = (col_num as usize) - 1;
                if c >= mat.cols {
                    return Err(CalcError::Ref);
                }
                let mut col_vals = Vec::with_capacity(mat.rows);
                for r in 0..mat.rows {
                    col_vals.push(mat.get(r, c).clone());
                }
                return Ok(mat_or_single_result(CalcMatrix::new(mat.rows, 1, col_vals)));
            }
            if col_num == 0 {
                let r = (row_num as usize) - 1;
                if r >= mat.rows {
                    return Err(CalcError::Ref);
                }
                let mut row_vals = Vec::with_capacity(mat.cols);
                for c in 0..mat.cols {
                    row_vals.push(mat.get(r, c).clone());
                }
                return Ok(mat_or_single_result(CalcMatrix::new(1, mat.cols, row_vals)));
            }

            let r = (row_num as usize) - 1;
            let c = (col_num as usize) - 1;
            if r >= mat.rows || c >= mat.cols {
                return Err(CalcError::Ref);
            }
            Ok(mat.get(r, c).clone())
        }
        "MATCH" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mat = as_matrix(&args[1])?;
            if mat.rows > 1 && mat.cols > 1 {
                return Err(CalcError::Na);
            }
            let match_type = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;
            let idx = legacy_match_index(&args[0], &mat.values, match_type)?;
            Ok(CalcValue::Number((idx + 1) as f64))
        }
        "XMATCH" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let mat = as_matrix(&args[1])?;
            if mat.rows > 1 && mat.cols > 1 {
                return Err(CalcError::Value);
            }
            let match_mode = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as i32;
            let search_mode = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;
            let idx = vector_match_index(&args[0], &mat.values, match_mode, search_mode)?;
            Ok(CalcValue::Number((idx + 1) as f64))
        }
        "VLOOKUP" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let table = as_matrix(&args[1])?;
            let col_idx1 = args[2].coerce_f64()?.trunc() as isize;
            if col_idx1 < 1 {
                return Err(CalcError::Value);
            }
            let col_idx = (col_idx1 as usize) - 1;
            if col_idx >= table.cols {
                return Err(CalcError::Ref);
            }
            let approx = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(true);
            let mut first_col = Vec::with_capacity(table.rows);
            for r in 0..table.rows {
                first_col.push(table.get(r, 0).clone());
            }
            let row_idx = legacy_match_index(&args[0], &first_col, if approx { 1 } else { 0 })?;
            let val = table.get(row_idx, col_idx).clone();
            Ok(if matches!(val, CalcValue::Empty) {
                CalcValue::Number(0.0)
            } else {
                val
            })
        }
        "HLOOKUP" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let table = as_matrix(&args[1])?;
            let row_idx1 = args[2].coerce_f64()?.trunc() as isize;
            if row_idx1 < 1 {
                return Err(CalcError::Value);
            }
            let row_idx = (row_idx1 as usize) - 1;
            if row_idx >= table.rows {
                return Err(CalcError::Ref);
            }
            let approx = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(true);
            let mut first_row = Vec::with_capacity(table.cols);
            for c in 0..table.cols {
                first_row.push(table.get(0, c).clone());
            }
            let col_idx = legacy_match_index(&args[0], &first_row, if approx { 1 } else { 0 })?;
            let val = table.get(row_idx, col_idx).clone();
            Ok(if matches!(val, CalcValue::Empty) {
                CalcValue::Number(0.0)
            } else {
                val
            })
        }
        "XLOOKUP" => {
            if args.len() < 3 {
                return Err(CalcError::Value);
            }
            let lookup_mat = as_matrix(&args[1])?;
            let return_mat = as_matrix(&args[2])?;
            let not_found = args.get(3).cloned();
            let match_mode = args
                .get(4)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as i32;
            let search_mode = args
                .get(5)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;

            if lookup_mat.rows > 1 && lookup_mat.cols > 1 {
                return Err(CalcError::Value);
            }

            let found = vector_match_index(&args[0], &lookup_mat.values, match_mode, search_mode);
            let idx = match found {
                Ok(i) => i,
                Err(CalcError::Na) => {
                    return match not_found {
                        Some(nf) if !matches!(nf, CalcValue::Empty) => Ok(nf),
                        _ => Err(CalcError::Na),
                    };
                }
                Err(e) => return Err(e),
            };

            if lookup_mat.rows > 1 {
                if return_mat.rows != lookup_mat.rows {
                    return Err(CalcError::Value);
                }
                let mut row_vals = Vec::with_capacity(return_mat.cols);
                for c in 0..return_mat.cols {
                    let cell = return_mat.get(idx, c).clone();
                    row_vals.push(if matches!(cell, CalcValue::Empty) {
                        CalcValue::Number(0.0)
                    } else {
                        cell
                    });
                }
                Ok(mat_or_single_result(CalcMatrix::new(
                    1,
                    return_mat.cols,
                    row_vals,
                )))
            } else {
                if return_mat.cols != lookup_mat.cols {
                    if return_mat.values.len() == lookup_mat.values.len() {
                        let cell = return_mat.values[idx].clone();
                        return Ok(if matches!(cell, CalcValue::Empty) {
                            CalcValue::Number(0.0)
                        } else {
                            cell
                        });
                    }
                    return Err(CalcError::Value);
                }
                let mut col_vals = Vec::with_capacity(return_mat.rows);
                for r in 0..return_mat.rows {
                    let cell = return_mat.get(r, idx).clone();
                    col_vals.push(if matches!(cell, CalcValue::Empty) {
                        CalcValue::Number(0.0)
                    } else {
                        cell
                    });
                }
                Ok(mat_or_single_result(CalcMatrix::new(
                    return_mat.rows,
                    1,
                    col_vals,
                )))
            }
        }
        "LOOKUP" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let second = as_matrix(&args[1])?;
            if let Some(third_arg) = args.get(2) {
                let third = as_matrix(third_arg)?;
                let idx = legacy_match_index(&args[0], &second.values, 1)?;
                let val = third.values.get(idx).cloned().ok_or(CalcError::Na)?;
                Ok(if matches!(val, CalcValue::Empty) {
                    CalcValue::Number(0.0)
                } else {
                    val
                })
            } else if second.cols >= second.rows {
                let mut first_row = Vec::with_capacity(second.cols);
                for c in 0..second.cols {
                    first_row.push(second.get(0, c).clone());
                }
                let col_idx = legacy_match_index(&args[0], &first_row, 1)?;
                Ok(second.get(second.rows - 1, col_idx).clone())
            } else {
                let mut first_col = Vec::with_capacity(second.rows);
                for r in 0..second.rows {
                    first_col.push(second.get(r, 0).clone());
                }
                let row_idx = legacy_match_index(&args[0], &first_col, 1)?;
                Ok(second.get(row_idx, second.cols - 1).clone())
            }
        }
        "TRANSPOSE" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            let mut out = Vec::with_capacity(m.rows * m.cols);
            for c in 0..m.cols {
                for r in 0..m.rows {
                    out.push(m.get(r, c).clone());
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(m.cols, m.rows, out)))
        }
        "MMULT" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let ma = as_matrix(&args[0])?;
            let mb = as_matrix(&args[1])?;
            if ma.cols != mb.rows {
                return Err(CalcError::Value);
            }
            let ga = matrix_to_f64_grid(&ma)?;
            let gb = matrix_to_f64_grid(&mb)?;
            let mut out = Vec::with_capacity(ma.rows * mb.cols);
            for row_a in ga.iter().take(ma.rows) {
                for j in 0..mb.cols {
                    let sum: f64 = row_a
                        .iter()
                        .zip(gb.iter())
                        .take(ma.cols)
                        .map(|(&va, row_b)| va * row_b[j])
                        .sum();
                    out.push(CalcValue::number(sum));
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(ma.rows, mb.cols, out)))
        }
        "MDETERM" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            if m.rows != m.cols {
                return Err(CalcError::Value);
            }
            let g = matrix_to_f64_grid(&m)?;
            Ok(CalcValue::number(lu_determinant(g)?))
        }
        "MINVERSE" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            if m.rows != m.cols {
                return Err(CalcError::Value);
            }
            let g = matrix_to_f64_grid(&m)?;
            Ok(mat_or_single_result(gauss_jordan_inverse(g)?))
        }
        "MUNIT" => {
            let n = args.first().ok_or(CalcError::Value)?.coerce_f64()?.trunc() as isize;
            if n <= 0 || n > 1024 {
                return Err(CalcError::Value);
            }
            let nu = n as usize;
            let mut out = Vec::with_capacity(nu * nu);
            for r in 0..nu {
                for c in 0..nu {
                    out.push(CalcValue::Number(if r == c { 1.0 } else { 0.0 }));
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(nu, nu, out)))
        }
        "UNIQUE" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            let by_col = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);
            let exactly_once = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);

            if !by_col {
                let mut rows_vec: Vec<Vec<CalcValue>> = Vec::with_capacity(m.rows);
                for r in 0..m.rows {
                    let mut rv = Vec::with_capacity(m.cols);
                    for c in 0..m.cols {
                        rv.push(m.get(r, c).clone());
                    }
                    rows_vec.push(rv);
                }
                let kept = dedup_slices(&rows_vec, exactly_once)?;
                if kept.is_empty() {
                    return Err(CalcError::Value);
                }
                let rows_cnt = kept.len();
                let flat: Vec<CalcValue> = kept.into_iter().flatten().collect();
                Ok(mat_or_single_result(CalcMatrix::new(
                    rows_cnt, m.cols, flat,
                )))
            } else {
                let mut cols_vec: Vec<Vec<CalcValue>> = Vec::with_capacity(m.cols);
                for c in 0..m.cols {
                    let mut cv = Vec::with_capacity(m.rows);
                    for r in 0..m.rows {
                        cv.push(m.get(r, c).clone());
                    }
                    cols_vec.push(cv);
                }
                let kept = dedup_slices(&cols_vec, exactly_once)?;
                if kept.is_empty() {
                    return Err(CalcError::Value);
                }
                let cols_cnt = kept.len();
                let mut flat = Vec::with_capacity(m.rows * cols_cnt);
                for r in 0..m.rows {
                    for col_vals in kept.iter().take(cols_cnt) {
                        flat.push(col_vals[r].clone());
                    }
                }
                Ok(mat_or_single_result(CalcMatrix::new(
                    m.rows, cols_cnt, flat,
                )))
            }
        }
        "SORT" => {
            let m = as_matrix(args.first().ok_or(CalcError::Value)?)?;
            let sort_idx1 = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            let sort_order = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as i32;
            let by_col = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);

            if sort_order != 1 && sort_order != -1 {
                return Err(CalcError::Value);
            }

            if !by_col {
                if sort_idx1 < 1 || (sort_idx1 as usize) > m.cols {
                    return Err(CalcError::Value);
                }
                let key_c = (sort_idx1 as usize) - 1;
                let mut order: Vec<usize> = (0..m.rows).collect();
                order.sort_by(|&ra, &rb| {
                    let ord = m
                        .get(ra, key_c)
                        .spreadsheet_cmp(m.get(rb, key_c))
                        .unwrap_or(Ordering::Equal);
                    if sort_order < 0 {
                        ord.reverse()
                    } else {
                        ord
                    }
                });
                let mut flat = Vec::with_capacity(m.rows * m.cols);
                for r in order {
                    for c in 0..m.cols {
                        flat.push(m.get(r, c).clone());
                    }
                }
                Ok(mat_or_single_result(CalcMatrix::new(m.rows, m.cols, flat)))
            } else {
                if sort_idx1 < 1 || (sort_idx1 as usize) > m.rows {
                    return Err(CalcError::Value);
                }
                let key_r = (sort_idx1 as usize) - 1;
                let mut order: Vec<usize> = (0..m.cols).collect();
                order.sort_by(|&ca, &cb| {
                    let ord = m
                        .get(key_r, ca)
                        .spreadsheet_cmp(m.get(key_r, cb))
                        .unwrap_or(Ordering::Equal);
                    if sort_order < 0 {
                        ord.reverse()
                    } else {
                        ord
                    }
                });
                let mut flat = Vec::with_capacity(m.rows * m.cols);
                for r in 0..m.rows {
                    for &c in &order {
                        flat.push(m.get(r, c).clone());
                    }
                }
                Ok(mat_or_single_result(CalcMatrix::new(m.rows, m.cols, flat)))
            }
        }
        "FILTER" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let m = as_matrix(&args[0])?;
            let inc = as_matrix(&args[1])?;
            let if_empty = args.get(2).cloned();

            if inc.rows == m.rows && inc.cols == 1 {
                let mut kept_rows = Vec::new();
                for r in 0..m.rows {
                    if inc.get(r, 0).coerce_bool()? {
                        kept_rows.push(r);
                    }
                }
                if kept_rows.is_empty() {
                    return match if_empty {
                        Some(v) => Ok(v),
                        None => Err(CalcError::Value),
                    };
                }
                let rc = kept_rows.len();
                let mut flat = Vec::with_capacity(rc * m.cols);
                for r in kept_rows {
                    for c in 0..m.cols {
                        flat.push(m.get(r, c).clone());
                    }
                }
                Ok(mat_or_single_result(CalcMatrix::new(rc, m.cols, flat)))
            } else if inc.cols == m.cols && inc.rows == 1 {
                let mut kept_cols = Vec::new();
                for c in 0..m.cols {
                    if inc.get(0, c).coerce_bool()? {
                        kept_cols.push(c);
                    }
                }
                if kept_cols.is_empty() {
                    return match if_empty {
                        Some(v) => Ok(v),
                        None => Err(CalcError::Value),
                    };
                }
                let cc = kept_cols.len();
                let mut flat = Vec::with_capacity(m.rows * cc);
                for r in 0..m.rows {
                    for &c in &kept_cols {
                        flat.push(m.get(r, c).clone());
                    }
                }
                Ok(mat_or_single_result(CalcMatrix::new(m.rows, cc, flat)))
            } else {
                Err(CalcError::Value)
            }
        }
        "TAKE" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let m = as_matrix(&args[0])?;
            let rows_arg = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .map(|v| v.trunc() as isize);
            let cols_arg = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .map(|v| v.trunc() as isize);

            let (r0, r1) = match rows_arg {
                None => (0, m.rows),
                Some(0) => return Err(CalcError::Value),
                Some(k) if k > 0 => (0, (k as usize).min(m.rows)),
                Some(k) => {
                    let take = ((-k) as usize).min(m.rows);
                    (m.rows - take, m.rows)
                }
            };
            let (c0, c1) = match cols_arg {
                None => (0, m.cols),
                Some(0) => return Err(CalcError::Value),
                Some(k) if k > 0 => (0, (k as usize).min(m.cols)),
                Some(k) => {
                    let take = ((-k) as usize).min(m.cols);
                    (m.cols - take, m.cols)
                }
            };
            let nr = r1 - r0;
            let nc = c1 - c0;
            let mut flat = Vec::with_capacity(nr * nc);
            for r in r0..r1 {
                for c in c0..c1 {
                    flat.push(m.get(r, c).clone());
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(nr, nc, flat)))
        }
        "DROP" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let m = as_matrix(&args[0])?;
            let rows_arg = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as isize;
            let cols_arg = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as isize;

            let (r0, r1) = if rows_arg >= 0 {
                ((rows_arg as usize).min(m.rows), m.rows)
            } else {
                let drop = ((-rows_arg) as usize).min(m.rows);
                (0, m.rows - drop)
            };
            let (c0, c1) = if cols_arg >= 0 {
                ((cols_arg as usize).min(m.cols), m.cols)
            } else {
                let drop = ((-cols_arg) as usize).min(m.cols);
                (0, m.cols - drop)
            };
            if r0 >= r1 || c0 >= c1 {
                return Err(CalcError::Value);
            }
            let nr = r1 - r0;
            let nc = c1 - c0;
            let mut flat = Vec::with_capacity(nr * nc);
            for r in r0..r1 {
                for c in c0..c1 {
                    flat.push(m.get(r, c).clone());
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(nr, nc, flat)))
        }
        "FLATTEN" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mut flat = Vec::new();
            for a in args {
                let m = as_matrix(a)?;
                flat.extend(matrix_to_vector(&m));
            }
            if flat.is_empty() {
                return Err(CalcError::Value);
            }
            let len = flat.len();
            Ok(mat_or_single_result(CalcMatrix::new(len, 1, flat)))
        }
        "TOCOL" | "TOROW" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let m = as_matrix(&args[0])?;
            let ignore = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(0.0)
                .trunc() as i32;
            let scan_by_col = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_bool())
                .transpose()?
                .unwrap_or(false);

            let mut flat = Vec::with_capacity(m.rows * m.cols);
            if scan_by_col {
                for c in 0..m.cols {
                    for r in 0..m.rows {
                        push_filtered_cell(&mut flat, m.get(r, c), ignore);
                    }
                }
            } else {
                for r in 0..m.rows {
                    for c in 0..m.cols {
                        push_filtered_cell(&mut flat, m.get(r, c), ignore);
                    }
                }
            }
            if flat.is_empty() {
                return Err(CalcError::Value);
            }
            let len = flat.len();
            if name == "TOCOL" {
                Ok(mat_or_single_result(CalcMatrix::new(len, 1, flat)))
            } else {
                Ok(mat_or_single_result(CalcMatrix::new(1, len, flat)))
            }
        }
        "SEQUENCE" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let rows = args[0].coerce_f64()?.trunc() as isize;
            let cols = args
                .get(1)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0)
                .trunc() as isize;
            let start = args
                .get(2)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0);
            let step = args
                .get(3)
                .filter(|v| !matches!(v, CalcValue::Empty))
                .map(|v| v.coerce_f64())
                .transpose()?
                .unwrap_or(1.0);

            if rows <= 0 || cols <= 0 || (rows * cols) > 262_144 {
                return Err(CalcError::Value);
            }
            let ru = rows as usize;
            let cu = cols as usize;
            let total = ru * cu;
            let mut out = Vec::with_capacity(total);
            for idx in 0..total {
                out.push(CalcValue::number(start + (idx as f64) * step));
            }
            Ok(mat_or_single_result(CalcMatrix::new(ru, cu, out)))
        }
        "HSTACK" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mut mats = Vec::with_capacity(args.len());
            let mut max_rows = 0usize;
            let mut total_cols = 0usize;
            for a in args {
                let m = as_matrix(a)?;
                max_rows = max_rows.max(m.rows);
                total_cols += m.cols;
                mats.push(m);
            }
            let mut flat = Vec::with_capacity(max_rows * total_cols);
            for r in 0..max_rows {
                for m in &mats {
                    for c in 0..m.cols {
                        if r < m.rows {
                            flat.push(m.get(r, c).clone());
                        } else {
                            flat.push(CalcValue::Error(CalcError::Na));
                        }
                    }
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(
                max_rows, total_cols, flat,
            )))
        }
        "VSTACK" => {
            if args.is_empty() {
                return Err(CalcError::Value);
            }
            let mut mats = Vec::with_capacity(args.len());
            let mut total_rows = 0usize;
            let mut max_cols = 0usize;
            for a in args {
                let m = as_matrix(a)?;
                total_rows += m.rows;
                max_cols = max_cols.max(m.cols);
                mats.push(m);
            }
            let mut flat = Vec::with_capacity(total_rows * max_cols);
            for m in &mats {
                for r in 0..m.rows {
                    for c in 0..max_cols {
                        if c < m.cols {
                            flat.push(m.get(r, c).clone());
                        } else {
                            flat.push(CalcValue::Error(CalcError::Na));
                        }
                    }
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(
                total_rows, max_cols, flat,
            )))
        }
        "CHOOSECOLS" => {
            if args.len() < 2 {
                return Err(CalcError::Value);
            }
            let m = as_matrix(&args[0])?;
            let mut chosen = Vec::new();
            for a in &args[1..] {
                let raw = a.coerce_f64()?.trunc() as isize;
                if raw == 0 {
                    return Err(CalcError::Value);
                }
                let col_idx = if raw > 0 {
                    let c = (raw as usize) - 1;
                    if c >= m.cols {
                        return Err(CalcError::Value);
                    }
                    c
                } else {
                    let back = (-raw) as usize;
                    if back > m.cols {
                        return Err(CalcError::Value);
                    }
                    m.cols - back
                };
                chosen.push(col_idx);
            }
            let nc = chosen.len();
            let mut flat = Vec::with_capacity(m.rows * nc);
            for r in 0..m.rows {
                for &c in &chosen {
                    flat.push(m.get(r, c).clone());
                }
            }
            Ok(mat_or_single_result(CalcMatrix::new(m.rows, nc, flat)))
        }
        _ => Err(CalcError::Name),
    })();

    let _ = col_index_to_letters(0);
    match res {
        Ok(v) => Some(v),
        Err(CalcError::Name) => None,
        Err(e) => Some(CalcValue::Error(e)),
    }
}

fn col_or_quote_sheet(sh: &str) -> String {
    if sh
        .chars()
        .any(|c| c.is_whitespace() || c == ':' || c == '!')
    {
        format!("'{}'", sh.replace('\'', "''"))
    } else {
        sh.to_string()
    }
}

fn push_filtered_cell(out: &mut Vec<CalcValue>, cell: &CalcValue, ignore: i32) {
    let is_blank = matches!(cell, CalcValue::Empty);
    let is_err = matches!(cell, CalcValue::Error(_));
    match ignore {
        1 if is_blank => {}
        2 if is_err => {}
        3 if is_blank || is_err => {}
        _ => out.push(cell.clone()),
    }
}

fn slices_equal(a: &[CalcValue], b: &[CalcValue]) -> Result<bool, CalcError> {
    if a.len() != b.len() {
        return Ok(false);
    }
    for (va, vb) in a.iter().zip(b.iter()) {
        if !same_kind_for_lookup(&va.scalar(), &vb.scalar()) {
            return Ok(false);
        }
        if va.spreadsheet_cmp(vb)? != Ordering::Equal {
            return Ok(false);
        }
    }
    Ok(true)
}

fn dedup_slices(
    items: &[Vec<CalcValue>],
    exactly_once: bool,
) -> Result<Vec<Vec<CalcValue>>, CalcError> {
    let mut counts: Vec<(Vec<CalcValue>, usize)> = Vec::new();
    for item in items {
        let mut found = false;
        for (existing, cnt) in &mut counts {
            if slices_equal(existing, item)? {
                *cnt += 1;
                found = true;
                break;
            }
        }
        if !found {
            counts.push((item.clone(), 1));
        }
    }
    let mut out = Vec::new();
    for (v, cnt) in counts {
        if !exactly_once || cnt == 1 {
            out.push(v);
        }
    }
    Ok(out)
}
