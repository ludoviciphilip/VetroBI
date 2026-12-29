// SPDX-License-Identifier: 0BSD
//! Which path answers a visual, decided before anything is compiled.
//!
//! Both paths return the same values, so this only predicts time. The engine
//! re-evaluates the measure for every category: its cost follows the number
//! of evaluations and the rows each one scans. DuckDB scans the fact once
//! whatever the number of categories, but pays a fixed cost to compile the
//! measure and more per row (keys are normalised in SQL). So cards and light
//! charts stay on the engine, while heavy measures over several categories go
//! to DuckDB even on a small model.
//!
//! The constants come from `calibrate_paths` (synthetic, 1.7k to 100k rows),
//! `bench_finance` (1M rows) and a real 40-measure report; see
//! `docs/PUSHDOWN.md`.

use super::super::ast::Expr;
use super::super::query_planner::NativeVisualQueryRequest;
use super::super::{parser, DaxModel};
use super::AxisSpec;
use std::collections::{HashMap, HashSet};

pub(super) const ENGINE_FASTER: &str = "o motor é mais rápido neste visual";

/// Engine, microseconds: per evaluation, per evaluation and fact row (finding
/// the visible rows), and per aggregation and fact row (adding them up).
const ENGINE_EVAL: f64 = 40.0;
const ENGINE_SCAN: f64 = 0.02;
const ENGINE_ROW: f64 = 0.28;
/// DuckDB, microseconds: per query, per category, per evaluation and per fact
/// row (halved once the table is large enough to be scanned in parallel).
const DUCK_QUERY: f64 = 12_000.0;
const DUCK_CELL: f64 = 70.0;
const DUCK_EVAL: f64 = 8.0;
const DUCK_ROW: f64 = 3.0;
const PARALLEL_ROWS: f64 = 250_000.0;
/// DuckDB must win by this much: an estimate this close is a tie.
const MARGIN: f64 = 1.15;

/// Rows read to estimate how many distinct values a column has.
const SAMPLE: usize = 10_000;
const MAX_DEPTH: usize = 64;

fn simple_predicate(e: &Expr) -> bool {
    let literal = |e: &Expr| matches!(e, Expr::Blank | Expr::Number(_) | Expr::Text(_) | Expr::Boolean(_));
    match e {
        Expr::Binary { left, right, .. } => matches!(**left, Expr::TableColRef { .. }) && literal(right),
        Expr::InList { expr, list } => matches!(**expr, Expr::TableColRef { .. }) && list.iter().all(literal),
        _ => false,
    }
}

fn simple_aggregation(e: &Expr) -> bool {
    let Expr::Call { name, args } = e else { return false };
    match name.to_uppercase().as_str() {
        "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "DISTINCTCOUNT" => {
            matches!(args.as_slice(), [Expr::TableColRef { .. }])
        }
        "COUNTROWS" => matches!(args.as_slice(), [Expr::Ident(_)]),
        _ => false,
    }
}

/// One aggregation, optionally inside a `CALCULATE` with literal filters, or
/// arithmetic / `DIVIDE` over those and numbers.
fn simple_expr(e: &Expr) -> bool {
    match e {
        Expr::Blank | Expr::Number(_) => true,
        Expr::Unary { expr, .. } => simple_expr(expr),
        Expr::Binary { left, right, .. } => simple_expr(left) && simple_expr(right),
        Expr::Call { name, args } if name.eq_ignore_ascii_case("DIVIDE") => args.iter().all(simple_expr),
        Expr::Call { name, args } if name.eq_ignore_ascii_case("CALCULATE") => {
            args.first().is_some_and(simple_aggregation) && args[1..].iter().all(simple_predicate)
        }
        other => simple_aggregation(other),
    }
}

/// A plain column, or a measure of the shapes v0.14 already sent to DuckDB.
fn simple_field(model: &DaxModel, field: &str) -> bool {
    let clean = field.trim().trim_start_matches('Σ').trim();
    let Some(measure) = model.get_measure(clean) else { return true };
    parser::parse_dax(&measure.formula).is_ok_and(|ast| simple_expr(&ast))
}

/// Estimated number of distinct values of a column.
fn distinct(model: &DaxModel, table: &str, column: &str) -> f64 {
    let Some(tbl) = model.get_table(table) else { return 1.0 };
    let Some(c) = tbl.get_col_idx(column) else { return 1.0 };
    let sample = tbl.rows.len().min(SAMPLE);
    let found = tbl.rows[..sample].iter().map(|r| r[c].value_key()).collect::<HashSet<_>>().len();
    // Still finding new values at the end of the sample: assume it goes on.
    let n = if found * 10 >= sample * 9 { tbl.rows.len() } else { found };
    n.max(1) as f64
}

/// What evaluating an expression once costs the engine.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Work {
    /// Aggregations evaluated.
    evals: f64,
    /// Same, but an iterator over the values of a column splits the rows
    /// among its members instead of reading them all again each time.
    scans: f64,
}

struct Weigher<'a> {
    model: &'a DaxModel,
    axes: &'a [AxisSpec],
    measures: HashMap<String, Work>,
    stack: Vec<String>,
    /// Rows of the largest table aggregated.
    rows: usize,
}

impl Weigher<'_> {
    fn aggregation(&mut self, table: &str) -> Work {
        self.rows = self.rows.max(self.model.get_table(table).map_or(0, |t| t.rows.len()));
        Work { evals: 1.0, scans: 1.0 }
    }

    fn measure(&mut self, name: &str) -> Work {
        let Some(m) = self.model.get_measure(name) else { return Work::default() };
        let key = m.name.to_lowercase();
        if let Some(w) = self.measures.get(&key) {
            return *w;
        }
        if self.stack.contains(&key) || self.stack.len() >= MAX_DEPTH {
            return Work::default();
        }
        let Ok(ast) = parser::parse_dax(&m.formula) else { return Work::default() };
        self.stack.push(key.clone());
        let w = self.expr(&ast);
        self.stack.pop();
        self.measures.insert(key, w);
        w
    }

    fn all<'e>(&mut self, list: impl IntoIterator<Item = &'e Expr>) -> Work {
        list.into_iter().fold(Work::default(), |sum, e| {
            let w = self.expr(e);
            Work { evals: sum.evals + w.evals, scans: sum.scans + w.scans }
        })
    }

    fn expr(&mut self, e: &Expr) -> Work {
        match e {
            Expr::BracketRef(name) => self.measure(name),
            Expr::Unary { expr, .. } => self.expr(expr),
            Expr::Binary { left, right, .. } => self.all([&**left, &**right]),
            Expr::InList { expr, list } => self.all(std::iter::once(&**expr).chain(list)),
            Expr::VarBlock { bindings, body } => {
                self.all(bindings.iter().map(|(_, e)| e).chain(std::iter::once(&**body)))
            }
            Expr::Call { name, args } => self.call(&name.to_uppercase(), args),
            _ => Work::default(),
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> Work {
        match (name, args) {
            ("SUM" | "AVERAGE" | "AVG" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "DISTINCTCOUNT",
             [Expr::TableColRef { table, .. }]) => self.aggregation(table),
            ("COUNTROWS", [Expr::Ident(table)]) => self.aggregation(table),
            ("SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX", [Expr::Ident(table), _]) => self.aggregation(table),
            ("SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX", [Expr::Call { args: over, .. }, body]) => {
                let w = self.expr(body);
                let members = match over.as_slice() {
                    // An axis on the same table leaves few members per category.
                    [Expr::TableColRef { table, column }]
                        if !self.axes.iter().any(|a| a.table.eq_ignore_ascii_case(table)) =>
                    {
                        distinct(self.model, table, column)
                    }
                    _ => 1.0,
                };
                Work { evals: w.evals * members, scans: w.scans }
            }
            _ => self.all(args),
        }
    }
}

/// Members the engine evaluates the measures for, along one axis.
fn members(model: &DaxModel, axis: &AxisSpec) -> f64 {
    let n = distinct(model, &axis.table, &axis.column);
    match axis.part.as_deref() {
        Some("year") => (n / 365.0).ceil(),
        Some("quarter") => n.min(4.0),
        Some("month") => n.min(12.0),
        Some("day") => n.min(31.0),
        _ => n,
    }
}

/// Estimated microseconds on (the engine, DuckDB).
fn estimate(model: &DaxModel, req: &NativeVisualQueryRequest, axes: &[AxisSpec]) -> (f64, f64) {
    let mut w = Weigher { model, axes, measures: HashMap::new(), stack: Vec::new(), rows: 0 };
    let mut once = Work::default();
    for f in &req.y_axis_fields {
        let work = w.measure(f.trim().trim_start_matches('Σ').trim());
        once.evals += work.evals;
        once.scans += work.scans;
    }
    let rows = w.rows as f64;
    let cells: f64 = axes.iter().map(|a| members(model, a)).product();
    // Categories of a disconnected table don't split the fact rows.
    let repeats: f64 = axes
        .iter()
        .filter(|a| {
            let is = |t: &str| t.eq_ignore_ascii_case(&a.table);
            !model.relationships.iter().any(|r| r.is_active && (is(&r.from_table) || is(&r.to_table)))
        })
        .map(|a| members(model, a))
        .product();
    let evals = once.evals * cells;
    let engine = evals * (ENGINE_EVAL + ENGINE_SCAN * rows) + once.scans * repeats * rows * ENGINE_ROW;
    let threads = if rows >= PARALLEL_ROWS { 2.0 } else { 1.0 };
    let duck = DUCK_QUERY + cells * DUCK_CELL + evals * DUCK_EVAL + rows * DUCK_ROW / threads;
    (engine, duck)
}

/// Refuses a visual the engine is expected to answer sooner. Plain
/// aggregations always take DuckDB, as in v0.14: no text normalisation per
/// row, so their cost is nothing like the one estimated here.
pub(super) fn choose(model: &DaxModel, req: &NativeVisualQueryRequest, axes: &[AxisSpec]) -> Result<(), String> {
    if req.y_axis_fields.iter().all(|f| simple_field(model, f)) {
        return Ok(());
    }
    let (engine, duck) = estimate(model, req, axes);
    if engine > duck * MARGIN {
        Ok(())
    } else {
        Err(ENGINE_FASTER.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v014_shapes_are_simple_and_the_new_ones_are_not() {
        let simple = |f: &str| simple_expr(&parser::parse_dax(f).expect("parse"));
        assert!(simple("SUM(f[v])"));
        assert!(simple("CALCULATE(COUNTROWS(f), d[c] = \"a\", d[n] IN {1, 2})"));
        assert!(simple("DIVIDE(SUM(f[a]) - SUM(f[b]), SUM(f[a])) * 100"));
        assert!(!simple("SUMX(f, f[a] * f[b])"));
        assert!(!simple("CALCULATE([Outra], d[c] = \"a\")"));
        assert!(!simple("[Outra] + 1"));
    }

    #[test]
    fn work_counts_every_aggregation_a_measure_expands_to() {
        let conn = duckdb::Connection::open_in_memory().expect("duckdb");
        let model = super::super::bench_rhino::model(&conn, 1_000);
        let weigh = |name: &str, axes: &[AxisSpec]| {
            let mut w = Weigher { model: &model, axes, measures: HashMap::new(), stack: Vec::new(), rows: 0 };
            let work = w.measure(name);
            (work, w.rows)
        };
        // Resultado - Comissao - Imposto.
        assert_eq!(weigh("Margem", &[]), (Work { evals: 3.0, scans: 3.0 }, 1_000));
        // (Faturamento + Margem) for each of the 24 months.
        assert_eq!(weigh("Gestao", &[]).0, Work { evals: 96.0, scans: 4.0 });
        // On a calendar axis each category iterates its own month.
        let month = AxisSpec {
            table: "dcalendario".into(),
            column: "MesAno".into(),
            ct: crate::dax::ColumnType::Text,
            part: None,
            field: "dCalendario.MesAno".into(),
        };
        assert_eq!(weigh("Gestao", &[month]).0, Work { evals: 4.0, scans: 4.0 });
    }
}
