#![forbid(unsafe_code)]

use crate::address::{
    parse_bare_axis_token, parse_bare_cell_ref, CellCoord, CellRef, FullAxisRef, RangeRef,
};
use crate::value::CalcError;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use std::fmt;

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaParseError {
    Budget(BudgetViolation),
    UnexpectedChar {
        pos: usize,
        ch: char,
    },
    UnterminatedString {
        pos: usize,
    },
    UnterminatedTableQuote {
        pos: usize,
    },
    ExpectedExpression {
        pos: usize,
    },
    UnclosedParen {
        pos: usize,
    },
    UnclosedArrayBrace {
        pos: usize,
    },
    RaggedArrayLiteral {
        expected_cols: usize,
        got_cols: usize,
    },
    InvalidRangeEndpoint {
        detail: String,
    },
    TrailingTokens {
        pos: usize,
    },
}

impl From<BudgetViolation> for FormulaParseError {
    fn from(b: BudgetViolation) -> Self {
        FormulaParseError::Budget(b)
    }
}

impl fmt::Display for FormulaParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(b) => write!(f, "formula security budget violation: {}", b),
            Self::UnexpectedChar { pos, ch } => {
                write!(f, "unexpected character '{}' at byte {}", ch, pos)
            }
            Self::UnterminatedString { pos } => {
                write!(f, "unterminated string literal starting at byte {}", pos)
            }
            Self::UnterminatedTableQuote { pos } => {
                write!(
                    f,
                    "unterminated quoted table qualifier starting at byte {}",
                    pos
                )
            }
            Self::ExpectedExpression { pos } => {
                write!(f, "expected formula expression at byte {}", pos)
            }
            Self::UnclosedParen { pos } => {
                write!(f, "unclosed parenthesis at byte {}", pos)
            }
            Self::UnclosedArrayBrace { pos } => {
                write!(f, "unclosed array literal brace at byte {}", pos)
            }
            Self::RaggedArrayLiteral {
                expected_cols,
                got_cols,
            } => write!(
                f,
                "ragged array literal: expected {} columns, got {}",
                expected_cols, got_cols
            ),
            Self::InvalidRangeEndpoint { detail } => {
                write!(f, "invalid cell range endpoint: {}", detail)
            }
            Self::TrailingTokens { pos } => {
                write!(f, "unexpected trailing tokens at byte {}", pos)
            }
        }
    }
}

impl std::error::Error for FormulaParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(b) => Some(b),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FormulaToken {
    Number(f64),
    StringLit(String),
    BoolLit(bool),
    ErrorLit(CalcError),
    Ident(String),
    QuotedQualifier(String),
    ScopeSep,
    Colon,
    Comma,
    Semicolon,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Percent,
    Ampersand,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Plus,
    Neg,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl BinaryOp {
    #[inline]
    pub const fn binding_power(self) -> (u8, u8) {
        match self {
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => (10, 11),
            BinaryOp::Concat => (20, 21),
            BinaryOp::Add | BinaryOp::Sub => (30, 31),
            BinaryOp::Mul | BinaryOp::Div => (40, 41),
            BinaryOp::Pow => (51, 50),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FormulaExpr {
    EmptyArg,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(CalcError),
    Cell(CellRef),
    Range(RangeRef),
    FullAxis(FullAxisRef),
    ArrayLiteral {
        rows: usize,
        cols: usize,
        elements: Vec<FormulaExpr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<FormulaExpr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<FormulaExpr>,
        rhs: Box<FormulaExpr>,
    },
    FunctionCall {
        name: String,
        args: Vec<FormulaExpr>,
    },
}

impl FormulaExpr {
    pub fn shift_references(&self, delta_row: i32, delta_col: i32) -> Self {
        match self {
            FormulaExpr::Cell(c) => match c.shifted(delta_row, delta_col) {
                Some(sc) => FormulaExpr::Cell(sc),
                None => FormulaExpr::Error(CalcError::Ref),
            },
            FormulaExpr::Range(r) => {
                let left = CellRef {
                    table_name: r.table_name.clone(),
                    coord: r.start,
                    abs_col: r.abs_start_col,
                    abs_row: r.abs_start_row,
                };
                let right = CellRef {
                    table_name: None,
                    coord: r.end,
                    abs_col: r.abs_end_col,
                    abs_row: r.abs_end_row,
                };
                match (
                    left.shifted(delta_row, delta_col),
                    right.shifted(delta_row, delta_col),
                ) {
                    (Some(l2), Some(r2)) => FormulaExpr::Range(RangeRef::normalized(
                        r.table_name.clone(),
                        l2.coord,
                        r2.coord,
                        (l2.abs_col, l2.abs_row, r2.abs_col, r2.abs_row),
                    )),
                    _ => FormulaExpr::Error(CalcError::Ref),
                }
            }
            FormulaExpr::ArrayLiteral {
                rows,
                cols,
                elements,
            } => FormulaExpr::ArrayLiteral {
                rows: *rows,
                cols: *cols,
                elements: elements
                    .iter()
                    .map(|e| e.shift_references(delta_row, delta_col))
                    .collect(),
            },
            FormulaExpr::Unary { op, expr } => FormulaExpr::Unary {
                op: *op,
                expr: Box::new(expr.shift_references(delta_row, delta_col)),
            },
            FormulaExpr::Binary { op, lhs, rhs } => FormulaExpr::Binary {
                op: *op,
                lhs: Box::new(lhs.shift_references(delta_row, delta_col)),
                rhs: Box::new(rhs.shift_references(delta_row, delta_col)),
            },
            FormulaExpr::FunctionCall { name, args } => FormulaExpr::FunctionCall {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| a.shift_references(delta_row, delta_col))
                    .collect(),
            },
            other => other.clone(),
        }
    }

    pub fn format_canonical(&self) -> String {
        let mut s = String::from("=");
        self.write_expr(&mut s);
        s
    }

    fn write_expr(&self, out: &mut String) {
        match self {
            FormulaExpr::EmptyArg => {}
            FormulaExpr::Number(n) => {
                if (*n - n.round()).abs() < 1e-11 && n.abs() < 1e15 {
                    out.push_str(&format!("{:.0}", n.round()));
                } else {
                    out.push_str(&format!("{}", n));
                }
            }
            FormulaExpr::Text(t) => {
                out.push('"');
                out.push_str(&t.replace('"', "\"\""));
                out.push('"');
            }
            FormulaExpr::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
            FormulaExpr::Error(e) => out.push_str(e.code_str()),
            FormulaExpr::Cell(c) => out.push_str(&c.format_a1()),
            FormulaExpr::Range(r) => out.push_str(&r.format_a1()),
            FormulaExpr::FullAxis(ax) => match ax {
                FullAxisRef::Columns {
                    table_name,
                    start_col,
                    end_col,
                } => {
                    if let Some(t) = table_name {
                        out.push_str(t);
                        out.push_str("::");
                    }
                    out.push_str(&crate::address::col_index_to_letters(*start_col));
                    out.push(':');
                    out.push_str(&crate::address::col_index_to_letters(*end_col));
                }
                FullAxisRef::Rows {
                    table_name,
                    start_row,
                    end_row,
                } => {
                    if let Some(t) = table_name {
                        out.push_str(t);
                        out.push_str("::");
                    }
                    out.push_str(&format!("{}:{}", start_row + 1, end_row + 1));
                }
            },
            FormulaExpr::ArrayLiteral {
                rows,
                cols,
                elements,
            } => {
                out.push('{');
                for r in 0..*rows {
                    if r > 0 {
                        out.push(';');
                    }
                    for c in 0..*cols {
                        if c > 0 {
                            out.push(',');
                        }
                        if let Some(el) = elements.get(r * (*cols) + c) {
                            el.write_expr(out);
                        }
                    }
                }
                out.push('}');
            }
            FormulaExpr::Unary { op, expr } => match op {
                UnaryOp::Plus => {
                    out.push('+');
                    expr.write_expr(out);
                }
                UnaryOp::Neg => {
                    out.push('-');
                    expr.write_expr(out);
                }
                UnaryOp::Percent => {
                    expr.write_expr(out);
                    out.push('%');
                }
            },
            FormulaExpr::Binary { op, lhs, rhs } => {
                out.push('(');
                lhs.write_expr(out);
                let sym = match op {
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Pow => "^",
                    BinaryOp::Concat => "&",
                    BinaryOp::Eq => "=",
                    BinaryOp::Ne => "<>",
                    BinaryOp::Lt => "<",
                    BinaryOp::Le => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Ge => ">=",
                };
                out.push_str(sym);
                rhs.write_expr(out);
                out.push(')');
            }
            FormulaExpr::FunctionCall { name, args } => {
                out.push_str(name);
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    a.write_expr(out);
                }
                out.push(')');
            }
        }
    }
}

pub fn tokenize_formula(raw: &str) -> Result<Vec<(usize, FormulaToken)>, FormulaParseError> {
    let trimmed = raw.trim();
    let src = trimmed.strip_prefix('=').unwrap_or(trimmed);
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(16);
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        match b {
            b'(' => {
                out.push((start, FormulaToken::LParen));
                i += 1;
            }
            b')' => {
                out.push((start, FormulaToken::RParen));
                i += 1;
            }
            b'{' => {
                out.push((start, FormulaToken::LBrace));
                i += 1;
            }
            b'}' => {
                out.push((start, FormulaToken::RBrace));
                i += 1;
            }
            b',' => {
                out.push((start, FormulaToken::Comma));
                i += 1;
            }
            b';' => {
                out.push((start, FormulaToken::Semicolon));
                i += 1;
            }
            b'+' => {
                out.push((start, FormulaToken::Plus));
                i += 1;
            }
            b'-' => {
                out.push((start, FormulaToken::Minus));
                i += 1;
            }
            b'*' => {
                out.push((start, FormulaToken::Star));
                i += 1;
            }
            b'/' => {
                out.push((start, FormulaToken::Slash));
                i += 1;
            }
            b'^' => {
                out.push((start, FormulaToken::Caret));
                i += 1;
            }
            b'%' => {
                out.push((start, FormulaToken::Percent));
                i += 1;
            }
            b'&' => {
                out.push((start, FormulaToken::Ampersand));
                i += 1;
            }
            b'=' => {
                out.push((start, FormulaToken::Eq));
                i += 1;
            }
            b':' => {
                if bytes.get(i + 1) == Some(&b':') {
                    out.push((start, FormulaToken::ScopeSep));
                    i += 2;
                } else {
                    out.push((start, FormulaToken::Colon));
                    i += 1;
                }
            }
            b'!' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    out.push((start, FormulaToken::Ne));
                    i += 2;
                } else {
                    out.push((start, FormulaToken::ScopeSep));
                    i += 1;
                }
            }
            b'<' => {
                if bytes.get(i + 1) == Some(&b'>') {
                    out.push((start, FormulaToken::Ne));
                    i += 2;
                } else if bytes.get(i + 1) == Some(&b'=') {
                    out.push((start, FormulaToken::Le));
                    i += 2;
                } else {
                    out.push((start, FormulaToken::Lt));
                    i += 1;
                }
            }
            b'>' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    out.push((start, FormulaToken::Ge));
                    i += 2;
                } else {
                    out.push((start, FormulaToken::Gt));
                    i += 1;
                }
            }
            b'"' => {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        if bytes.get(i + 1) == Some(&b'"') {
                            s.push('"');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        closed = true;
                        break;
                    }
                    let ch = src[i..].chars().next().unwrap_or(' ');
                    s.push(ch);
                    i += ch.len_utf8();
                }
                if !closed {
                    return Err(FormulaParseError::UnterminatedString { pos: start });
                }
                out.push((start, FormulaToken::StringLit(s)));
            }
            b'\'' => {
                i += 1;
                let mut q = String::new();
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if bytes.get(i + 1) == Some(&b'\'') {
                            q.push('\'');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        closed = true;
                        break;
                    }
                    let ch = src[i..].chars().next().unwrap_or(' ');
                    q.push(ch);
                    i += ch.len_utf8();
                }
                if !closed {
                    return Err(FormulaParseError::UnterminatedTableQuote { pos: start });
                }
                out.push((start, FormulaToken::QuotedQualifier(q)));
            }
            b'#' => {
                i += 1;
                while i < bytes.len() {
                    let cb = bytes[i];
                    if cb.is_ascii_alphanumeric() || cb == b'/' || cb == b'!' || cb == b'?' {
                        i += 1;
                        if cb == b'!' || cb == b'?' {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                let lit = &src[start..i];
                let err = CalcError::parse_literal(lit).unwrap_or(CalcError::Name);
                out.push((start, FormulaToken::ErrorLit(err)));
            }
            _ if b.is_ascii_digit()
                || (b == b'.' && bytes.get(i + 1).is_some_and(|d| d.is_ascii_digit())) =>
            {
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b':' {
                    let int_tok = src[start..i].to_string();
                    out.push((start, FormulaToken::Ident(int_tok)));
                    continue;
                }
                if i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                    let save = i;
                    i += 1;
                    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                        i += 1;
                    }
                    let exp_start = i;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i == exp_start {
                        i = save;
                    }
                }
                let num_str = &src[start..i];
                let val: f64 = num_str.parse().unwrap_or(f64::NAN);
                out.push((start, FormulaToken::Number(val)));
            }
            _ => {
                let first_ch = src[i..].chars().next().unwrap_or(' ');
                if is_ident_char(first_ch) {
                    while i < bytes.len() {
                        let ch = src[i..].chars().next().unwrap_or(' ');
                        if is_ident_char(ch) {
                            i += ch.len_utf8();
                        } else if ch == ' ' && looks_like_table_scope_ahead(&src[i..]) {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    let ident = src[start..i].trim().to_string();
                    let upper = ident.to_ascii_uppercase();
                    if upper == "TRUE" && bytes.get(i) != Some(&b'(') {
                        out.push((start, FormulaToken::BoolLit(true)));
                    } else if upper == "FALSE" && bytes.get(i) != Some(&b'(') {
                        out.push((start, FormulaToken::BoolLit(false)));
                    } else {
                        out.push((start, FormulaToken::Ident(ident)));
                    }
                } else {
                    return Err(FormulaParseError::UnexpectedChar {
                        pos: start,
                        ch: first_ch,
                    });
                }
            }
        }
    }

    Ok(out)
}

#[inline]
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '.'
}

fn looks_like_table_scope_ahead(rem: &str) -> bool {
    let trimmed = rem.trim_start_matches(' ');
    for (idx, ch) in trimmed.char_indices() {
        if is_ident_char(ch) || ch == ' ' {
            continue;
        }
        return trimmed[idx..].starts_with("::");
    }
    false
}

pub fn parse_formula_ast(
    raw: &str,
    budget: &SecurityBudget,
) -> Result<FormulaExpr, FormulaParseError> {
    budget.validate()?;
    let tokens = tokenize_formula(raw)?;
    if tokens.is_empty() {
        return Ok(FormulaExpr::Number(0.0));
    }
    let mut parser = PrattParser {
        tokens: &tokens,
        cursor: 0,
        budget,
    };
    let expr = parser.parse_expr_bp(0, 1)?;
    if parser.cursor < parser.tokens.len() {
        let pos = parser.tokens[parser.cursor].0;
        return Err(FormulaParseError::TrailingTokens { pos });
    }
    Ok(expr)
}

struct PrattParser<'a> {
    tokens: &'a [(usize, FormulaToken)],
    cursor: usize,
    budget: &'a SecurityBudget,
}

impl<'a> PrattParser<'a> {
    #[inline]
    fn peek(&self) -> Option<&'a FormulaToken> {
        self.tokens.get(self.cursor).map(|x| &x.1)
    }

    #[inline]
    fn peek_n(&self, offset: usize) -> Option<&'a FormulaToken> {
        self.tokens.get(self.cursor + offset).map(|x| &x.1)
    }

    #[inline]
    fn cur_pos(&self) -> usize {
        self.tokens
            .get(self.cursor)
            .map(|x| x.0)
            .or_else(|| self.tokens.last().map(|x| x.0 + 1))
            .unwrap_or(0)
    }

    fn parse_expr_bp(
        &mut self,
        min_bp: u8,
        depth: usize,
    ) -> Result<FormulaExpr, FormulaParseError> {
        self.budget.check_formula_ast_depth(depth)?;

        let mut lhs = self.parse_prefix(depth)?;

        loop {
            if matches!(self.peek(), Some(FormulaToken::Percent)) {
                self.cursor += 1;
                lhs = FormulaExpr::Unary {
                    op: UnaryOp::Percent,
                    expr: Box::new(lhs),
                };
                continue;
            }

            let op = match self.peek() {
                Some(FormulaToken::Plus) => BinaryOp::Add,
                Some(FormulaToken::Minus) => BinaryOp::Sub,
                Some(FormulaToken::Star) => BinaryOp::Mul,
                Some(FormulaToken::Slash) => BinaryOp::Div,
                Some(FormulaToken::Caret) => BinaryOp::Pow,
                Some(FormulaToken::Ampersand) => BinaryOp::Concat,
                Some(FormulaToken::Eq) => BinaryOp::Eq,
                Some(FormulaToken::Ne) => BinaryOp::Ne,
                Some(FormulaToken::Lt) => BinaryOp::Lt,
                Some(FormulaToken::Le) => BinaryOp::Le,
                Some(FormulaToken::Gt) => BinaryOp::Gt,
                Some(FormulaToken::Ge) => BinaryOp::Ge,
                _ => break,
            };

            let (l_bp, r_bp) = op.binding_power();
            if l_bp < min_bp {
                break;
            }
            self.cursor += 1;
            let rhs = self.parse_expr_bp(r_bp, depth + 1)?;
            lhs = FormulaExpr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            };
        }

        Ok(lhs)
    }

    fn parse_prefix(&mut self, depth: usize) -> Result<FormulaExpr, FormulaParseError> {
        self.budget.check_formula_ast_depth(depth)?;
        let pos = self.cur_pos();
        let tok = match self.peek() {
            Some(t) => t.clone(),
            None => return Err(FormulaParseError::ExpectedExpression { pos }),
        };

        match tok {
            FormulaToken::Number(n) => {
                self.cursor += 1;
                if matches!(self.peek(), Some(FormulaToken::Colon)) {
                    let row_str = format!("{}", n as u64);
                    return self.finish_axis_or_range(None, &row_str);
                }
                Ok(FormulaExpr::Number(n))
            }
            FormulaToken::StringLit(s) => {
                self.cursor += 1;
                Ok(FormulaExpr::Text(s))
            }
            FormulaToken::BoolLit(b) => {
                self.cursor += 1;
                Ok(FormulaExpr::Bool(b))
            }
            FormulaToken::ErrorLit(e) => {
                self.cursor += 1;
                Ok(FormulaExpr::Error(e))
            }
            FormulaToken::Plus => {
                self.cursor += 1;
                let inner = self.parse_expr_bp(45, depth + 1)?;
                Ok(FormulaExpr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(inner),
                })
            }
            FormulaToken::Minus => {
                self.cursor += 1;
                let inner = self.parse_expr_bp(45, depth + 1)?;
                Ok(FormulaExpr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(inner),
                })
            }
            FormulaToken::LParen => {
                let open_pos = pos;
                self.cursor += 1;
                let inner = self.parse_expr_bp(0, depth + 1)?;
                if !matches!(self.peek(), Some(FormulaToken::RParen)) {
                    return Err(FormulaParseError::UnclosedParen { pos: open_pos });
                }
                self.cursor += 1;
                Ok(inner)
            }
            FormulaToken::LBrace => self.parse_array_literal(depth + 1),
            FormulaToken::QuotedQualifier(q) => {
                self.cursor += 1;
                let mut table_name = q;
                while matches!(self.peek(), Some(FormulaToken::ScopeSep)) {
                    self.cursor += 1;
                    match self.peek() {
                        Some(FormulaToken::QuotedQualifier(q2)) => {
                            if matches!(self.peek_n(1), Some(FormulaToken::ScopeSep)) {
                                table_name = q2.clone();
                                self.cursor += 1;
                            } else {
                                break;
                            }
                        }
                        Some(FormulaToken::Ident(id2)) => {
                            if matches!(self.peek_n(1), Some(FormulaToken::ScopeSep)) {
                                table_name = id2.clone();
                                self.cursor += 1;
                            } else {
                                let target = id2.clone();
                                self.cursor += 1;
                                return self.finish_qualified_ref(Some(table_name), &target);
                            }
                        }
                        _ => break,
                    }
                }
                Err(FormulaParseError::InvalidRangeEndpoint { detail: table_name })
            }
            FormulaToken::Ident(ident) => {
                self.cursor += 1;
                if matches!(self.peek(), Some(FormulaToken::LParen)) {
                    return self.parse_function_call(ident.to_ascii_uppercase(), depth + 1);
                }
                if matches!(self.peek(), Some(FormulaToken::ScopeSep)) {
                    let mut table_name = ident.clone();
                    while matches!(self.peek(), Some(FormulaToken::ScopeSep)) {
                        self.cursor += 1;
                        match self.peek() {
                            Some(FormulaToken::QuotedQualifier(q2)) => {
                                let next_q = q2.clone();
                                self.cursor += 1;
                                if matches!(self.peek(), Some(FormulaToken::ScopeSep)) {
                                    table_name = next_q;
                                } else {
                                    return self.finish_qualified_ref(Some(table_name), &next_q);
                                }
                            }
                            Some(FormulaToken::Ident(id2)) => {
                                let next_id = id2.clone();
                                self.cursor += 1;
                                if matches!(self.peek(), Some(FormulaToken::ScopeSep)) {
                                    table_name = next_id;
                                } else {
                                    return self.finish_qualified_ref(Some(table_name), &next_id);
                                }
                            }
                            _ => {
                                return Err(FormulaParseError::ExpectedExpression {
                                    pos: self.cur_pos(),
                                });
                            }
                        }
                    }
                }
                self.finish_qualified_ref(None, &ident)
            }
            _ => Err(FormulaParseError::ExpectedExpression { pos }),
        }
    }

    fn finish_qualified_ref(
        &mut self,
        table_name: Option<String>,
        first_token: &str,
    ) -> Result<FormulaExpr, FormulaParseError> {
        if matches!(self.peek(), Some(FormulaToken::Colon)) {
            return self.finish_axis_or_range(table_name, first_token);
        }
        if let Some(cref) = parse_bare_cell_ref(first_token, table_name) {
            return Ok(FormulaExpr::Cell(cref));
        }
        Ok(FormulaExpr::Error(CalcError::Name))
    }

    fn finish_axis_or_range(
        &mut self,
        mut table_name: Option<String>,
        left_tok: &str,
    ) -> Result<FormulaExpr, FormulaParseError> {
        self.cursor += 1;
        let mut right_table: Option<String> = None;
        let right_str = loop {
            match self.peek() {
                Some(FormulaToken::QuotedQualifier(q))
                    if matches!(self.peek_n(1), Some(FormulaToken::ScopeSep)) =>
                {
                    right_table = Some(q.clone());
                    self.cursor += 2;
                }
                Some(FormulaToken::Ident(s))
                    if matches!(self.peek_n(1), Some(FormulaToken::ScopeSep)) =>
                {
                    right_table = Some(s.clone());
                    self.cursor += 2;
                }
                Some(FormulaToken::Ident(s)) => {
                    let c = s.clone();
                    self.cursor += 1;
                    break c;
                }
                Some(FormulaToken::Number(n)) => {
                    let c = format!("{}", (*n as u64));
                    self.cursor += 1;
                    break c;
                }
                _ => {
                    return Err(FormulaParseError::InvalidRangeEndpoint {
                        detail: left_tok.to_string(),
                    });
                }
            }
        };

        if let Some(rt) = right_table {
            match &table_name {
                Some(lt) if !lt.eq_ignore_ascii_case(&rt) => {
                    return Err(FormulaParseError::InvalidRangeEndpoint {
                        detail: format!("{}::{} vs {}::{}", lt, left_tok, rt, right_str),
                    });
                }
                None => table_name = Some(rt),
                _ => {}
            }
        }

        if let (Some(c0), Some(c1)) = (
            parse_bare_cell_ref(left_tok, None),
            parse_bare_cell_ref(&right_str, None),
        ) {
            return Ok(FormulaExpr::Range(RangeRef::normalized(
                table_name,
                c0.coord,
                c1.coord,
                (c0.abs_col, c0.abs_row, c1.abs_col, c1.abs_row),
            )));
        }

        if let (Some((is_col0, idx0)), Some((is_col1, idx1))) = (
            parse_bare_axis_token(left_tok),
            parse_bare_axis_token(&right_str),
        ) {
            if is_col0 && is_col1 {
                return Ok(FormulaExpr::FullAxis(FullAxisRef::Columns {
                    table_name,
                    start_col: idx0.min(idx1),
                    end_col: idx0.max(idx1),
                }));
            }
            if !is_col0 && !is_col1 {
                return Ok(FormulaExpr::FullAxis(FullAxisRef::Rows {
                    table_name,
                    start_row: idx0.min(idx1),
                    end_row: idx0.max(idx1),
                }));
            }
        }

        let _ = CellCoord::default();
        Err(FormulaParseError::InvalidRangeEndpoint {
            detail: format!("{}:{}", left_tok, right_str),
        })
    }

    fn parse_function_call(
        &mut self,
        func_name: String,
        depth: usize,
    ) -> Result<FormulaExpr, FormulaParseError> {
        self.budget.check_formula_ast_depth(depth)?;
        let open_pos = self.cur_pos();
        self.cursor += 1;
        let mut args = Vec::new();

        if matches!(self.peek(), Some(FormulaToken::RParen)) {
            self.cursor += 1;
            return Ok(FormulaExpr::FunctionCall {
                name: func_name,
                args,
            });
        }

        loop {
            if matches!(
                self.peek(),
                Some(FormulaToken::Comma) | Some(FormulaToken::RParen)
            ) {
                args.push(FormulaExpr::EmptyArg);
            } else {
                args.push(self.parse_expr_bp(0, depth + 1)?);
            }

            match self.peek() {
                Some(FormulaToken::Comma) => {
                    self.cursor += 1;
                }
                Some(FormulaToken::RParen) => {
                    self.cursor += 1;
                    break;
                }
                _ => return Err(FormulaParseError::UnclosedParen { pos: open_pos }),
            }
        }

        Ok(FormulaExpr::FunctionCall {
            name: func_name,
            args,
        })
    }

    fn parse_array_literal(&mut self, depth: usize) -> Result<FormulaExpr, FormulaParseError> {
        self.budget.check_formula_ast_depth(depth)?;
        let open_pos = self.cur_pos();
        self.cursor += 1;

        let mut elements = Vec::new();
        let mut rows = 0usize;
        let mut expected_cols: Option<usize> = None;
        let mut cur_row_cols = 0usize;

        if matches!(self.peek(), Some(FormulaToken::RBrace)) {
            self.cursor += 1;
            return Ok(FormulaExpr::ArrayLiteral {
                rows: 1,
                cols: 1,
                elements: vec![FormulaExpr::Number(0.0)],
            });
        }

        loop {
            let el = self.parse_expr_bp(0, depth + 1)?;
            elements.push(el);
            cur_row_cols += 1;

            match self.peek() {
                Some(FormulaToken::Comma) => {
                    self.cursor += 1;
                }
                Some(FormulaToken::Semicolon) => {
                    self.cursor += 1;
                    rows += 1;
                    if let Some(exp) = expected_cols {
                        if cur_row_cols != exp {
                            return Err(FormulaParseError::RaggedArrayLiteral {
                                expected_cols: exp,
                                got_cols: cur_row_cols,
                            });
                        }
                    } else {
                        expected_cols = Some(cur_row_cols);
                    }
                    cur_row_cols = 0;
                }
                Some(FormulaToken::RBrace) => {
                    self.cursor += 1;
                    rows += 1;
                    if let Some(exp) = expected_cols {
                        if cur_row_cols != exp {
                            return Err(FormulaParseError::RaggedArrayLiteral {
                                expected_cols: exp,
                                got_cols: cur_row_cols,
                            });
                        }
                    } else {
                        expected_cols = Some(cur_row_cols);
                    }
                    break;
                }
                _ => return Err(FormulaParseError::UnclosedArrayBrace { pos: open_pos }),
            }
        }

        Ok(FormulaExpr::ArrayLiteral {
            rows: rows.max(1),
            cols: expected_cols.unwrap_or(1).max(1),
            elements,
        })
    }
}
