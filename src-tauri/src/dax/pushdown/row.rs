// SPDX-License-Identifier: 0BSD
//! Row expressions of `SUMX`/`AVERAGEX`/`MINX`/`MAXX`/`COUNTX` translated to
//! SQL with `DaxValue`'s own arithmetic: BLANK rules, type promotion and the
//! four-decimal Currency grid (Currency travels as a scaled BIGINT).

use super::super::ast::{BinaryOp, Expr, UnaryOp};
use super::super::{ColumnType, DaxModel};
use super::filters::FactSource;
use super::keys::quote_text;

const MAX_SQL: usize = 20_000;
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Int,
    Dec,
    Cur,
    /// Rows may be Currency or not: only usable as the final value.
    Mixed,
    Text,
    Bool,
    Blank,
}

#[derive(Debug, Clone)]
pub(super) struct Row {
    pub sql: String,
    pub kind: Kind,
    /// Set for a text literal (its DAX value).
    text: Option<String>,
}

fn row(sql: String, kind: Kind) -> Row {
    Row { sql, kind, text: None }
}

impl Row {
    fn numeric(&self) -> Result<(), String> {
        match self.kind {
            Kind::Text => Err("aritmética com texto na expressão de linha".to_string()),
            Kind::Mixed => Err("mistura de Currency e outros tipos em operação na expressão de linha".to_string()),
            _ => Ok(()),
        }
    }

    /// The value as `as_f64()` sees a non-blank cell (NULL stays NULL).
    pub(super) fn double(&self) -> String {
        match self.kind {
            Kind::Cur => format!("(CAST({} AS DOUBLE) / 10000.0)", self.sql),
            Kind::Bool => format!("CAST(CAST({} AS INTEGER) AS DOUBLE)", self.sql),
            _ => format!("CAST({} AS DOUBLE)", self.sql),
        }
    }

    fn truth(&self) -> Result<String, String> {
        match self.kind {
            Kind::Bool => Ok(format!("COALESCE({}, FALSE)", self.sql)),
            Kind::Blank => Ok("FALSE".to_string()),
            Kind::Int | Kind::Dec | Kind::Cur | Kind::Mixed => Ok(format!("COALESCE({} <> 0, FALSE)", self.sql)),
            Kind::Text => Err("texto usado como condição na expressão de linha".to_string()),
        }
    }

    /// `currency_scaled()`.
    fn scaled(&self) -> String {
        match self.kind {
            Kind::Cur => self.sql.clone(),
            Kind::Int => format!("({} * 10000)", self.sql),
            _ => format!("CAST(ROUND({} * 10000.0) AS BIGINT)", self.double()),
        }
    }

    fn as_kind(&self, kind: Kind) -> String {
        match kind {
            Kind::Mixed | Kind::Dec => self.double(),
            _ => self.sql.clone(),
        }
    }
}

fn unify(a: Kind, b: Kind) -> Result<Kind, String> {
    use Kind::*;
    Ok(match (a, b) {
        (x, y) if x == y => x,
        (Blank, x) | (x, Blank) => x,
        (Int, Dec) | (Dec, Int) => Dec,
        (Cur | Mixed, Int | Dec | Cur | Mixed) | (Int | Dec, Cur | Mixed) => Mixed,
        _ => return Err("ramos de tipos incompatíveis na expressão de linha".to_string()),
    })
}

fn norm_text(sql: &str) -> String {
    format!("translate(trim({sql}, E' \\t\\r\\n'), '{UPPER}', '{LOWER}')")
}

/// `dax_equals` (loose) or `strict_equals`; never NULL.
fn equals(a: &Row, b: &Row, strict: bool) -> Result<String, String> {
    use Kind::*;
    let (a, b) = if a.kind == Blank || a.text.is_some() { (b, a) } else { (a, b) };
    Ok(match (a.kind, b.kind) {
        (Blank, Blank) => "TRUE".to_string(),
        (Text, Blank) if strict => format!("({} IS NULL)", a.sql),
        (Text, Blank) => format!("COALESCE(trim({}, E' \\t\\r\\n') = '', TRUE)", a.sql),
        (_, Blank) if strict => format!("({} IS NULL)", a.sql),
        (Bool, Blank) => format!("(NOT COALESCE({}, FALSE))", a.sql),
        (_, Blank) => format!("COALESCE(abs({}) < 1e-9, TRUE)", a.double()),
        (Text, Text) => {
            let Some(lit) = &b.text else {
                return Err("comparação entre duas colunas de texto na expressão de linha".to_string());
            };
            let lit = lit.trim().to_ascii_lowercase();
            let null_is_equal = !strict && lit.is_empty();
            format!("COALESCE({} = {}, {})", norm_text(&a.sql), quote_text(&lit), if null_is_equal { "TRUE" } else { "FALSE" })
        }
        (Bool, Bool) if !strict => format!("(COALESCE({}, FALSE) = COALESCE({}, FALSE))", a.sql, b.sql),
        (Bool, Bool) => format!("({} IS NOT DISTINCT FROM {})", a.sql, b.sql),
        (Text, _) | (_, Text) | (Bool, _) | (_, Bool) => {
            return Err("comparação entre tipos diferentes na expressão de linha".to_string())
        }
        _ if strict => format!(
            "COALESCE(abs({a} - {b}) < 1e-9, {a} IS NULL AND {b} IS NULL)",
            a = a.double(),
            b = b.double()
        ),
        _ => format!("(abs(COALESCE({}, 0) - COALESCE({}, 0)) < 1e-9)", a.double(), b.double()),
    })
}

fn literal_number(e: &Expr) -> Option<f64> {
    match e {
        Expr::Number(n) => Some(*n),
        Expr::Unary { op: UnaryOp::Neg, expr } => literal_number(expr).map(|v| -v),
        _ => None,
    }
}

pub(super) struct RowCompiler<'a> {
    pub model: &'a DaxModel,
    pub source: &'a mut FactSource,
}

impl RowCompiler<'_> {
    fn column(&mut self, table: &str, column: &str) -> Result<Row, String> {
        let (sql, ct) = self.source.column(self.model, table, column)?;
        Ok(match ct {
            ColumnType::Currency => row(format!("CAST(ROUND(CAST({sql} AS DOUBLE) * 10000.0) AS BIGINT)"), Kind::Cur),
            ColumnType::Integer => row(format!("CAST({sql} AS BIGINT)"), Kind::Int),
            ColumnType::Decimal => row(format!("CAST({sql} AS DOUBLE)"), Kind::Dec),
            ColumnType::Text => row(format!("CAST({sql} AS VARCHAR)"), Kind::Text),
            ColumnType::Boolean => row(format!("CAST({sql} AS BOOLEAN)"), Kind::Bool),
            ColumnType::Date => return Err("coluna de data na expressão de linha".to_string()),
        })
    }

    fn own_column(&self, table: &str) -> bool {
        self.model.get_table(table).is_some_and(|t| t.name.to_lowercase() == self.source.table)
    }

    pub(super) fn compile(&mut self, e: &Expr) -> Result<Row, String> {
        let out = self.compile_node(e)?;
        if out.sql.len() > MAX_SQL {
            return Err("expressão de linha grande demais para o pushdown".to_string());
        }
        Ok(out)
    }

    fn compile_node(&mut self, e: &Expr) -> Result<Row, String> {
        match e {
            Expr::Blank => Ok(row("NULL".to_string(), Kind::Blank)),
            Expr::Boolean(b) => Ok(row(if *b { "TRUE" } else { "FALSE" }.to_string(), Kind::Bool)),
            Expr::Number(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => {
                Ok(row(format!("CAST({} AS BIGINT)", *n as i64), Kind::Int))
            }
            Expr::Number(n) if n.is_finite() => Ok(row(format!("CAST('{n}' AS DOUBLE)"), Kind::Dec)),
            Expr::Text(s) => Ok(Row { sql: quote_text(s), kind: Kind::Text, text: Some(s.clone()) }),
            // A bare column of a dimension is not a RELATED lookup.
            Expr::TableColRef { table, column } if self.own_column(table) => self.column(table, column),
            Expr::BracketRef(name) => {
                let fact = self.source.table.clone();
                if self.model.get_table(&fact).is_some_and(|t| t.get_col_idx(name).is_some()) {
                    self.column(&fact, name)
                } else {
                    Err(format!("referência a medida '{name}' dentro de iterador (transição de contexto)"))
                }
            }
            Expr::Unary { op: UnaryOp::Neg, expr } => {
                let v = self.compile(expr)?;
                v.numeric()?;
                if v.kind == Kind::Bool {
                    return Err("negação de booleano na expressão de linha".to_string());
                }
                Ok(row(format!("(-{})", v.sql), v.kind))
            }
            Expr::Unary { op: UnaryOp::Not, expr } => {
                let v = self.compile(expr)?.truth()?;
                Ok(row(format!("(NOT {v})"), Kind::Bool))
            }
            Expr::Binary { op, left, right } => self.binary(op, left, right),
            Expr::InList { expr, list } => {
                let v = self.compile(expr)?;
                let mut alts = Vec::with_capacity(list.len());
                for item in list {
                    let i = self.compile(item)?;
                    alts.push(equals(&v, &i, false)?);
                }
                let sql = if alts.is_empty() { "FALSE".to_string() } else { format!("({})", alts.join(" OR ")) };
                Ok(row(sql, Kind::Bool))
            }
            Expr::Call { name, args } => self.call(&name.to_uppercase(), args),
            _ => Err("forma não suportada na expressão de linha".to_string()),
        }
    }

    fn binary(&mut self, op: &BinaryOp, left: &Expr, right: &Expr) -> Result<Row, String> {
        let l = self.compile(left)?;
        let r = self.compile(right)?;
        let bool_row = |sql: String| Ok(row(sql, Kind::Bool));
        match op {
            BinaryOp::And => bool_row(format!("({} AND {})", l.truth()?, r.truth()?)),
            BinaryOp::Or => bool_row(format!("({} OR {})", l.truth()?, r.truth()?)),
            BinaryOp::Eq => bool_row(equals(&l, &r, false)?),
            BinaryOp::StrictEq => bool_row(equals(&l, &r, true)?),
            BinaryOp::Neq => bool_row(format!("(NOT {})", equals(&l, &r, false)?)),
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => {
                l.numeric()?;
                r.numeric()?;
                let d = format!("(COALESCE({}, 0) - COALESCE({}, 0))", l.double(), r.double());
                bool_row(match op {
                    BinaryOp::Lt => format!("({d} <= -1e-9)"),
                    BinaryOp::Lte => format!("({d} < 1e-9)"),
                    BinaryOp::Gt => format!("({d} >= 1e-9)"),
                    _ => format!("({d} > -1e-9)"),
                })
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul => {
                l.numeric()?;
                r.numeric()?;
                if l.kind == Kind::Bool || r.kind == Kind::Bool {
                    return Err("aritmética com booleano na expressão de linha".to_string());
                }
                let kind = match (l.kind, r.kind) {
                    (Kind::Cur, _) | (_, Kind::Cur) => Kind::Cur,
                    (Kind::Dec, _) | (_, Kind::Dec) => Kind::Dec,
                    _ => Kind::Int,
                };
                if matches!(op, BinaryOp::Mul) {
                    // Any BLANK operand makes the product BLANK (NULL).
                    return Ok(row(
                        match kind {
                            Kind::Cur => format!("CAST(ROUND({} * {} * 10000.0) AS BIGINT)", l.double(), r.double()),
                            Kind::Dec => format!("({} * {})", l.double(), r.double()),
                            _ => format!("({} * {})", l.sql, r.sql),
                        },
                        kind,
                    ));
                }
                let (a, b) = match kind {
                    Kind::Cur => (l.scaled(), r.scaled()),
                    Kind::Dec => (l.double(), r.double()),
                    _ => (l.sql.clone(), r.sql.clone()),
                };
                let sign = if matches!(op, BinaryOp::Add) { "+" } else { "-" };
                Ok(row(
                    format!("CASE WHEN {a} IS NULL AND {b} IS NULL THEN NULL ELSE COALESCE({a}, 0) {sign} COALESCE({b}, 0) END"),
                    kind,
                ))
            }
            BinaryOp::Div => {
                l.numeric()?;
                match literal_number(right) {
                    // BLANK/x is BLANK (NULL).
                    Some(d) if d != 0.0 && d.is_finite() => Ok(row(format!("({} / CAST('{d}' AS DOUBLE))", l.double()), Kind::Dec)),
                    _ => Err("'/' com denominador não constante na expressão de linha".to_string()),
                }
            }
            BinaryOp::Concat => Err("concatenação na expressão de linha".to_string()),
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Result<Row, String> {
        let arity = |ok: bool| if ok { Ok(()) } else { Err(format!("{name}: número de argumentos inválido")) };
        match name {
            "RELATED" => match args {
                [Expr::TableColRef { table, column }] => self.column(table, column),
                _ => Err("RELATED requer Tabela[Coluna]".to_string()),
            },
            "BLANK" => Ok(row("NULL".to_string(), Kind::Blank)),
            "TRUE" => Ok(row("TRUE".to_string(), Kind::Bool)),
            "FALSE" => Ok(row("FALSE".to_string(), Kind::Bool)),
            "ISBLANK" => {
                arity(args.len() == 1)?;
                let v = self.compile(&args[0])?;
                Ok(row(format!("({} IS NULL)", v.sql), Kind::Bool))
            }
            "NOT" => {
                arity(args.len() == 1)?;
                let v = self.compile(&args[0])?.truth()?;
                Ok(row(format!("(NOT {v})"), Kind::Bool))
            }
            "AND" | "OR" => {
                arity(args.len() == 2)?;
                let a = self.compile(&args[0])?.truth()?;
                let b = self.compile(&args[1])?.truth()?;
                Ok(row(format!("({a} {name} {b})"), Kind::Bool))
            }
            "IF" => {
                arity(args.len() == 2 || args.len() == 3)?;
                let c = self.compile(&args[0])?.truth()?;
                let a = self.compile(&args[1])?;
                let b = match args.get(2) {
                    Some(e) => self.compile(e)?,
                    None => row("NULL".to_string(), Kind::Blank),
                };
                let kind = unify(a.kind, b.kind)?;
                Ok(row(format!("CASE WHEN {c} THEN {} ELSE {} END", a.as_kind(kind), b.as_kind(kind)), kind))
            }
            "SWITCH" => {
                arity(args.len() >= 3)?;
                let target = self.compile(&args[0])?;
                let mut arms = Vec::new();
                let mut i = 1;
                while i + 1 < args.len() {
                    let v = self.compile(&args[i])?;
                    let cond = equals(&target, &v, false)?;
                    arms.push((cond, self.compile(&args[i + 1])?));
                    i += 2;
                }
                let other = if i < args.len() { self.compile(&args[i])? } else { row("NULL".to_string(), Kind::Blank) };
                let mut kind = other.kind;
                for (_, a) in &arms {
                    kind = unify(kind, a.kind)?;
                }
                let mut sql = "CASE".to_string();
                for (c, a) in &arms {
                    sql.push_str(&format!(" WHEN {c} THEN {}", a.as_kind(kind)));
                }
                sql.push_str(&format!(" ELSE {} END", other.as_kind(kind)));
                Ok(row(sql, kind))
            }
            "DIVIDE" => {
                arity(args.len() == 2 || args.len() == 3)?;
                let n = self.compile(&args[0])?;
                let d = self.compile(&args[1])?;
                let alt = match args.get(2) {
                    Some(e) => self.compile(e)?,
                    None => row("NULL".to_string(), Kind::Blank),
                };
                n.numeric()?;
                d.numeric()?;
                alt.numeric()?;
                let (n, d, alt) = (n.double(), d.double(), alt.double());
                Ok(row(
                    format!("CASE WHEN {n} IS NULL THEN NULL WHEN abs(COALESCE({d}, 0)) < 1e-12 THEN {alt} ELSE {n} / {d} END"),
                    Kind::Dec,
                ))
            }
            "COALESCE" => {
                arity(!args.is_empty())?;
                let mut vals = Vec::new();
                for a in args {
                    vals.push(self.compile(a)?);
                }
                let mut kind = Kind::Blank;
                for v in &vals {
                    kind = unify(kind, v.kind)?;
                }
                if vals.len() == 1 {
                    return Ok(vals.remove(0));
                }
                let list: Vec<String> = vals.iter().map(|v| v.as_kind(kind)).collect();
                Ok(row(format!("COALESCE({})", list.join(", ")), kind))
            }
            "CALCULATE" => Err("CALCULATE dentro de iterador (transição de contexto)".to_string()),
            other => Err(format!("função '{other}' não suportada na expressão de linha")),
        }
    }
}
