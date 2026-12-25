// SPDX-License-Identifier: 0BSD
//! Which path answers a visual, decided before any aggregation runs.
//!
//! Compiling a measure and reading it back costs DuckDB a few to tens of
//! milliseconds whatever the size of the data; the engine's cost grows with
//! the rows. So a small model is answered by the engine, except for the plain
//! aggregations pushdown has always taken and for grouped charts with enough
//! categories to make the engine rescan the fact many times. When in doubt
//! the engine answers: both return the same values.
//!
//! The limits are conservative and **still to be calibrated** by release
//! benches at 1.7k, 20k, 100k and 1M rows (see `docs/PUSHDOWN.md`).

use super::super::ast::Expr;
use super::super::query_planner::NativeVisualQueryRequest;
use super::super::{parser, DaxModel};

/// Rows from which DuckDB is used for any shape. To be calibrated.
pub(super) const MIN_ROWS: usize = 50_000;
/// Rows x categories from which one `GROUP BY` beats the engine even on a
/// small table. To be calibrated.
pub(super) const MIN_GROUPED_ROW_CELLS: usize = 1_000_000;
pub(super) const SMALL_MODEL: &str = "modelo pequeno: o motor é mais rápido";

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

pub(super) fn simple(model: &DaxModel, req: &NativeVisualQueryRequest) -> bool {
    req.y_axis_fields.iter().all(|f| simple_field(model, f))
}

/// Cheap refusal before compiling anything. `axis_rows` bounds the number of
/// categories (`None` for single-value visuals).
pub(super) fn worth_compiling(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    axis_rows: Option<usize>,
) -> Result<(), String> {
    let rows = model.tables.values().map(|t| t.rows.len()).max().unwrap_or(0);
    let grouped = axis_rows.is_some_and(|cells| rows.saturating_mul(cells) >= MIN_GROUPED_ROW_CELLS);
    if rows >= MIN_ROWS || grouped || simple(model, req) {
        return Ok(());
    }
    Err(SMALL_MODEL.to_string())
}

/// The decision once the plan is known. `rows` is the largest fact table the
/// plan reads; `per_context` compiles every category on its own, whose cost
/// only pays off with many rows.
pub(super) fn choose(rows: usize, cells: usize, per_context: bool, simple: bool) -> Result<(), String> {
    let wins = rows >= MIN_ROWS
        || (!per_context && (simple || rows.saturating_mul(cells) >= MIN_GROUPED_ROW_CELLS));
    if wins {
        Ok(())
    } else {
        Err(SMALL_MODEL.to_string())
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
}
