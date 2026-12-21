//! v0.11 Frente A: SQL pushdown for `query_planner::execute_visual_query`.
//!
//! ## Why
//! `duckdb_load::load_table_from_duckdb` pulls *every row* of every DuckDB
//! table into the `DaxModel` (`Vec<Vec<DaxValue>>`), and `query_planner`
//! aggregates in Rust by scanning `get_visible_row_indices` per category.
//! That's O(rows) per visual and keeps the whole table resident in RAM —
//! fine at thousands of rows, not at 10M (`docs/V011.md` Frente A: SUM by
//! category over 10M rows in < 200ms, memory that doesn't grow with N).
//!
//! DuckDB already has the rows, columnar, with real aggregation and join
//! operators. For the *subset* of visual requests whose semantics map
//! directly onto `SELECT ... FROM fact LEFT JOIN dim ... WHERE ... GROUP BY
//! ...`, this module generates that SQL and lets DuckDB do the work instead
//! of ever materializing the fact table in the DAX model's row format.
//!
//! ## Design
//! `try_pushdown` is the single entry point, called from
//! `query_planner::execute_visual_query_with_conn` *before* the normal
//! DAX-engine path. It returns `Ok(result)` on success (with
//! `result.engine == "duckdb"`) or `Err(reason)` the moment the request (or
//! any measure/filter inside it) uses something outside the supported
//! subset — the caller then falls through to the unchanged DAX engine and
//! logs `reason` to stderr. **Nothing here ever approximates**: a shape we
//! don't fully understand is a hard reject, never a partial/best-effort SQL
//! query. That is what the differential test in `tests_differential.rs`
//! exists to police.
//!
//! Supported subset (round 1):
//! - Visual shapes: card/kpi/gauge (single value), multi-card and any
//!   x-axis-less visual with only y-fields (same gate `query_planner` itself
//!   uses for its "multi-card" branch), and single-category grouped charts
//!   (one `x_axis_field`, no `legend_field`). `category_levels`,
//!   `matrix_rows`, `drill_filters` and the `slicer` visual stay on the DAX
//!   path (drill/levels/matrix need per-node subtotals of *non-additive*
//!   measures, which isn't a single GROUP BY; slicer already short-circuits
//!   cheaply in Rust).
//! - Grouping: a single dimension column reached from the request's base
//!   table by **at most one hop** across an **active**, **non-bidirectional**
//!   relationship (`cross_filter_direction != "both"`), or a column on the
//!   base table itself. Blank/orphan members (`LEFT JOIN`, unmatched or NULL
//!   key) are kept and labelled "Sem dados", matching
//!   `query_planner::collect_sorted_entries(..., keep_blank_as_sem_dados: true)`.
//!   Sort order is `(col IS NULL) DESC, col ASC` — i.e. blank first, then
//!   ascending — which matches `ValueKey`'s derived `Ord` (`Blank` sorts
//!   before every other variant) for a single-typed column. Columns with a
//!   `sortByColumn` override, or of `Date`/`Currency` type, reject (round 1
//!   doesn't special-case fiscal date ordering or the ×10 000 currency
//!   scale in SQL).
//! - Values: a plain fact column with `aggregation` in
//!   {SUM, COUNT, COUNTA, COUNTROWS, DISTINCTCOUNT, MIN, MAX, AVERAGE/AVG},
//!   or a *simple* measure whose formula is exactly one of those aggregation
//!   calls, optionally wrapped in `CALCULATE(<agg>, <simple filter>, ...)`
//!   where each filter is `Table[Col] = literal`, a comparison
//!   (`<`,`<=`,`>`,`>=`,`<>`) against a literal, or `Table[Col] IN {...}`.
//!   CALCULATE's filters are translated as a `CASE WHEN <cond> THEN col END`
//!   wrapped around *that one* aggregate (not a shared `WHERE`), so several
//!   y-fields with different CALCULATE filters in the same visual still get
//!   each its own, correctly isolated, filter — exactly like DAX semantics
//!   (CALCULATE only restricts its own expression, not sibling measures).
//! - Filters: `NativeVisualQueryRequest::filters` (value-list / IN) on any
//!   column reachable the same way as the grouping column.
//! - Row literal types: `Text`, `Integer`, `Decimal`, `Boolean` only (no
//!   `Date`/`Currency` — the DAX/Excel serial<->SQL DATE conversion and the
//!   ×10 000 currency scale are both real but not needed for the
//!   "SUM by category" scale target, so round 1 just rejects and falls back).
//!
//! Everything else (CALCULATE with a measure filter, FILTER(), legend axis,
//! matrix/levels, `USERELATIONSHIP`, inactive or bidirectional relationships,
//! Date/Currency grouping or filtering, measures referencing other measures,
//! ...) rejects with a specific reason and the DAX engine runs unchanged —
//! this is intentionally a thin, growable slice, not a general DAX-to-SQL
//! compiler.
//!
//! ## Flag
//! `VETROBI_PUSHDOWN=0` disables this module entirely (see
//! `pushdown_enabled`); every other value (including unset) enables it.

mod datetime;
mod join;
mod literal;
mod translate;

#[cfg(test)]
mod tests_differential;

#[cfg(test)]
#[path = "bench.rs"]
mod bench_tests;

use super::query_planner::{
    resolve_table_and_col, NativeVisualQueryRequest, NativeVisualQueryResult, NativeVisualSeries,
};
use super::{ColumnType, DaxModel, NativeFilterInput};
use duckdb::Connection;
use join::Joiner;
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use translate::{resolve_y_agg, YAgg};

/// Reads `VETROBI_PUSHDOWN` once per call (cheap env lookup; call sites are
/// per-visual-query, not per-row). `"0"` disables pushdown; anything else
/// (including unset) leaves it on.
pub fn pushdown_enabled() -> bool {
    std::env::var("VETROBI_PUSHDOWN").map(|v| v != "0").unwrap_or(true)
}

fn elapsed_ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

/// True for visual shapes `query_planner::execute_visual_query` treats as
/// "no grouping, just aggregate(s) over the filtered table" (its branches 1
/// and 2). Mirrored here so pushdown and the DAX path agree on which shape a
/// request is before either one looks at `x_axis_field`/`category_levels`.
fn is_single_value_shape(req: &NativeVisualQueryRequest) -> bool {
    matches!(req.visual_type.as_str(), "card" | "kpi" | "gauge")
        || req.visual_type == "multi-card"
        || (req.x_axis_field.is_none()
            && !req.y_axis_fields.is_empty()
            && !matches!(
                req.visual_type.as_str(),
                "slicer" | "table" | "action-button" | "textbox"
            ))
}

pub fn try_pushdown(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    if !req.drill_filters.is_empty() {
        return Err("drill_filters não suportado no pushdown (round 1)".to_string());
    }
    if !req.matrix_rows.is_empty() {
        return Err("matrix_rows não suportado no pushdown (subtotais não-aditivos por nó; a matriz fica no motor DAX)".to_string());
    }
    if matches!(req.visual_type.as_str(), "slicer" | "action-button" | "textbox") {
        return Err(format!("visual_type '{}' fica no caminho DAX", req.visual_type));
    }

    let fact_key = model
        .get_table(&req.table_id)
        .ok_or_else(|| format!("tabela base '{}' não encontrada no modelo", req.table_id))?
        .name
        .to_lowercase();
    let fact_duckdb = model
        .duckdb_table_name(&fact_key)
        .ok_or_else(|| format!("tabela base '{}' sem tabela DuckDB (dados de amostra?)", fact_key))?
        .to_string();
    let mut joiner = Joiner::new(model, fact_key, fact_duckdb);
    // v0.11 Frente H (item f): the (table, column) pairs the visual's own
    // filters apply, so a measure's CALCULATE filter on the same column can
    // be rejected instead of wrongly intersected with the shared WHERE —
    // see `translate::translate_calc_filter`.
    let outer_filter_cols: HashSet<(String, String)> = req
        .filters
        .iter()
        .filter(|f| !f.values.is_empty())
        .map(|f| (f.table_id.to_lowercase(), f.column.to_lowercase()))
        .collect();

    if is_single_value_shape(req) {
        let mut wheres: Vec<String> = Vec::new();
        for f in &req.filters {
            if let Some(cond) = translate_value_filter(model, &mut joiner, f)? {
                wheres.push(cond);
            }
        }
        return execute_single_value(model, conn, req, agg, &mut joiner, &wheres, &outer_filter_cols, t0);
    }

    // v0.14 Frente H (Pushdown 2, item "partes de data"): a single-level
    // `category_levels` with `date_part` set is the chart axis's automatic
    // date hierarchy (Ano/Trimestre/Mês/Dia) — `query_planner`'s
    // `execute_levels_query` handles both this AND multi-level "expand all
    // levels"/drill with the same function, so only the single-level,
    // date_part case is carved out here; anything else (multi-level, or a
    // level with no date_part) keeps the DAX engine's exact tuple/label
    // semantics instead of partially reimplementing them.
    if !req.category_levels.is_empty() {
        return try_pushdown_date_part_level(model, conn, req, agg, &mut joiner, &outer_filter_cols, t0);
    }

    let raw_cat = req.x_axis_field.as_deref().unwrap_or("");
    if raw_cat.trim().is_empty() {
        return Err("sem x_axis_field e não é card/kpi/multi-card".to_string());
    }
    let (cat_tbl_name, cat_col) = resolve_table_and_col(model, &req.table_id, raw_cat);
    let cat_tbl = model
        .get_table(&cat_tbl_name)
        .ok_or_else(|| format!("tabela de categoria '{}' não encontrada", cat_tbl_name))?;
    let cat_cidx = cat_tbl
        .get_col_idx(&cat_col)
        .ok_or_else(|| format!("coluna de categoria '{}.{}' não encontrada", cat_tbl_name, cat_col))?;
    let cat_ct = cat_tbl.col_types[cat_cidx];
    // v0.14 Frente H (Pushdown 2): Currency grouping is now supported (see
    // `currency_group_expr`'s quantization); plain (non-`date_part`) Date
    // grouping stays on the DAX path — that would need its own label/order
    // rule (not the EXTRACT-based one `try_pushdown_date_part_level` uses),
    // out of scope this round.
    if cat_ct == ColumnType::Date {
        return Err("agrupar por Date sem hierarquia de data (date_part) não suportado no pushdown".to_string());
    }
    // v0.14 Frente H (item 3): sortByColumn orders the category by a
    // DIFFERENT column's value (e.g. month name ordered by month number),
    // same table, functionally 1:1 per category value. `row_sort_key_opt`
    // falls back to the category's OWN key only when that row's sort value
    // is itself BLANK; SQL ORDER BY can't express a per-row fallback, so
    // this rejects the moment any NON-blank category value has a blank
    // sort value, rather than risk a silently wrong order.
    let sort_override = match cat_tbl.sort_by_columns.get(&cat_col.to_lowercase()) {
        Some(sort_col_name) => {
            let sort_cidx = cat_tbl.get_col_idx(sort_col_name).ok_or_else(|| {
                format!(
                    "coluna de categoria '{}.{}': sortByColumn '{}' nao encontrada",
                    cat_tbl.name, cat_col, sort_col_name
                )
            })?;
            if sort_col_blank_for_nonblank(cat_tbl, cat_cidx, sort_cidx) {
                return Err(format!(
                    "coluna de categoria '{}.{}' tem sortByColumn '{}' com valor em branco para um membro nao-branco \
                     -- ordem nao garantida no pushdown, cai para o motor DAX",
                    cat_tbl.name, cat_col, sort_col_name
                ));
            }
            let sort_ct = cat_tbl.col_types[sort_cidx];
            if matches!(sort_ct, ColumnType::Date | ColumnType::Currency) {
                return Err(format!(
                    "coluna de categoria '{}.{}': sortByColumn '{}' e Date/Currency, nao suportado no pushdown (round 2)",
                    cat_tbl.name, cat_col, sort_col_name
                ));
            }
            Some(sort_col_name.clone())
        }
        None => None,
    };
    // v0.12 Frente B: category resolved through the normal (fact-driven)
    // `col_ref` now — see `join::Joiner`'s module doc for why that's also
    // what gives orphan fact rows a "Sem dados" home for free.
    let cat_col_sql = joiner.col_ref(&cat_tbl.name.to_lowercase(), &cat_col)?;
    let sort_col_sql = match &sort_override {
        Some(name) => Some(joiner.col_ref(&cat_tbl.name.to_lowercase(), name)?),
        None => None,
    };
    // v0.12 Frente B (item 2): a case-insensitive GROUP BY would need a
    // `LOWER()` fold, but DAX's label is the first value LOADED, not the
    // alphabetically smallest — a guarantee plain SQL can't give without
    // extra bookkeeping. When there's no case collision in this column,
    // case-sensitive and case-insensitive grouping produce the identical
    // result, so no fold is needed; when there IS one, reject and fall back
    // to the always-correct DAX engine instead of guessing a label.
    if cat_ct == ColumnType::Text && joiner.text_case_collision(&cat_tbl.name.to_lowercase(), &cat_col) {
        return Err(format!(
            "coluna de categoria '{}.{}' tem valores de texto que diferem só em maiúsculas/minúsculas \
             (ex.: 'ABC'/'abc') — agrupamento sem diferenciar caixa não garantido no pushdown, cai para o motor DAX",
            cat_tbl.name, cat_col
        ));
    }

    let mut wheres: Vec<String> = Vec::new();
    for f in &req.filters {
        if let Some(cond) = translate_value_filter(model, &mut joiner, f)? {
            wheres.push(cond);
        }
    }

    // v0.14 Frente H (item 1): legend_field is a SECOND dimension — the
    // DAX path (`query_planner::execute_visual_query_dax`'s legend branch)
    // evaluates a (category, legend) grid with exactly one y-field. Mirror
    // that shape instead of reusing `execute_grouped`'s single-GROUP-BY SQL.
    if let Some(leg_raw) = req.legend_field.as_ref().filter(|s| !s.trim().is_empty()) {
        if sort_override.is_some() {
            return Err(
                "sortByColumn na categoria combinado com legend_field não suportado no pushdown (round 2)"
                    .to_string(),
            );
        }
        let (leg_tbl_name, leg_col) = resolve_table_and_col(model, &req.table_id, leg_raw);
        let leg_tbl = model
            .get_table(&leg_tbl_name)
            .ok_or_else(|| format!("tabela de legenda '{}' não encontrada", leg_tbl_name))?;
        let leg_cidx = leg_tbl
            .get_col_idx(&leg_col)
            .ok_or_else(|| format!("coluna de legenda '{}.{}' não encontrada", leg_tbl_name, leg_col))?;
        let leg_ct = leg_tbl.col_types[leg_cidx];
        if matches!(leg_ct, ColumnType::Date | ColumnType::Currency) {
            return Err("legenda por Date/Currency não suportada no pushdown (round 2)".to_string());
        }
        if leg_tbl.sort_by_columns.contains_key(&leg_col.to_lowercase()) {
            return Err("coluna de legenda com sortByColumn não suportado no pushdown (round 2)".to_string());
        }
        let leg_col_sql = joiner.col_ref(&leg_tbl.name.to_lowercase(), &leg_col)?;
        if leg_ct == ColumnType::Text && joiner.text_case_collision(&leg_tbl.name.to_lowercase(), &leg_col) {
            return Err(format!(
                "coluna de legenda '{}.{}' tem valores de texto que diferem só em maiúsculas/minúsculas \
                 — agrupamento sem diferenciar caixa não garantido no pushdown, cai para o motor DAX",
                leg_tbl.name, leg_col
            ));
        }
        return execute_legend_grouped(
            model, conn, req, agg, &mut joiner, &wheres, &cat_col_sql, cat_ct, &leg_col_sql, leg_ct,
            &outer_filter_cols, t0,
        );
    }

    execute_grouped(
        model, conn, req, agg, &mut joiner, &wheres, &cat_col_sql, cat_ct, sort_col_sql.as_deref(), &outer_filter_cols, t0,
    )
}

/// v0.14 Frente H (item 3): true when some row of `tbl` has a non-blank
/// value in `val_cidx` (the category column) but a blank value in
/// `sort_cidx` (its declared `sortByColumn`) — the one case SQL `ORDER BY`
/// can't reproduce, since `row_sort_key_opt` falls back to the category's
/// own key per-ROW, not per-distinct-value.
fn sort_col_blank_for_nonblank(tbl: &crate::dax::DaxTableData, val_cidx: usize, sort_cidx: usize) -> bool {
    tbl.rows.iter().any(|r| !r[val_cidx].is_blank() && r[sort_cidx].is_blank())
}

/// GROUP BY expression for a category/legend column, by type: Text folds
/// `''` into `NULL` (same "Sem dados" bucket as a genuine blank, matching
/// `DaxValue::as_display_string().is_empty()`); Currency rounds to the
/// SAME 4-decimal-place grid `DaxValue::Currency`'s ×10 000 fixed storage
/// uses (`(f * 10000.0).round() / 10000.0`) — without this, two raw SQL
/// doubles 0.00001 apart would land in different SQL groups while the DAX
/// engine's `ValueKey::Num` (built from the *quantized* Currency) would
/// have merged them into one, silently splitting a category pushdown
/// should never do. Every other type groups on the raw column.
fn group_expr_for_type(col_sql: &str, ct: ColumnType) -> String {
    match ct {
        ColumnType::Text => format!("NULLIF({}, '')", col_sql),
        ColumnType::Currency => format!("(ROUND(CAST({} AS DOUBLE) * 10000.0) / 10000.0)", col_sql),
        _ => col_sql.to_string(),
    }
}

/// v0.14 Frente H (Pushdown 2, partes de data): a single-level
/// `category_levels` whose `date_part` is "year"/"quarter"/"month"/"day" —
/// the chart axis's automatic date hierarchy. Mirrors
/// `query_planner::date_part_of` (`functions::serial_to_civil`) via
/// `datetime::date_part_sql_expr`'s `EXTRACT`, not a reimplementation of
/// the civil calendar in SQL.
fn try_pushdown_date_part_level(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    joiner: &mut Joiner<'_>,
    outer_filter_cols: &HashSet<(String, String)>,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    if req.category_levels.len() != 1 {
        return Err(
            "category_levels com múltiplos níveis (expandir todos os níveis / matriz) não suportado no \
             pushdown — fica no motor DAX"
                .to_string(),
        );
    }
    let level = &req.category_levels[0];
    let Some(part_raw) = level.date_part.as_deref() else {
        return Err("category_levels sem date_part (nível simples) não suportado no pushdown nesta rodada".to_string());
    };
    let part = part_raw.to_ascii_lowercase();
    if !matches!(part.as_str(), "year" | "quarter" | "month" | "day") {
        return Err(format!("date_part '{}' não suportado no pushdown", part_raw));
    }
    let (cat_tbl_name, cat_col) = resolve_table_and_col(model, &req.table_id, &level.field);
    let cat_tbl = model
        .get_table(&cat_tbl_name)
        .ok_or_else(|| format!("tabela de categoria '{}' não encontrada", cat_tbl_name))?;
    let cat_cidx = cat_tbl
        .get_col_idx(&cat_col)
        .ok_or_else(|| format!("coluna de categoria '{}.{}' não encontrada", cat_tbl_name, cat_col))?;
    let cat_ct = cat_tbl.col_types[cat_cidx];
    if cat_ct != ColumnType::Date {
        return Err(format!(
            "date_part exige coluna Date, '{}.{}' não é Date",
            cat_tbl.name, cat_col
        ));
    }
    let cat_col_sql = joiner.col_ref(&cat_tbl.name.to_lowercase(), &cat_col)?;
    let part_expr = datetime::date_part_sql_expr(&cat_col_sql, &part)
        .ok_or_else(|| format!("date_part '{}' não suportado no pushdown", part_raw))?;

    let mut wheres: Vec<String> = Vec::new();
    for f in &req.filters {
        if let Some(cond) = translate_value_filter(model, joiner, f)? {
            wheres.push(cond);
        }
    }

    execute_date_part_grouped(model, conn, req, agg, joiner, &wheres, &part_expr, outer_filter_cols, t0)
}

/// `SELECT {part} AS cat, agg0, agg1, ... FROM <base> <joins> WHERE ...
/// GROUP BY cat ORDER BY (cat IS NULL) DESC, cat ASC` — same shape as
/// `execute_grouped`, but the label is the bare part NUMBER as text (e.g.
/// month "3", never "Março"), matching `query_planner::date_part_of` +
/// `execute_levels_query` bit for bit: the DAX engine's own date-hierarchy
/// grouping has no separate "month name" value — the frontend derives the
/// localized name display from the typed `category_keys` number
/// (`formatDatePartLabel` in `src/lib/drill.ts`), so the number IS both the
/// sort key and the wire value on both paths.
#[allow(clippy::too_many_arguments)]
fn execute_date_part_grouped(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    joiner: &mut Joiner<'_>,
    wheres: &[String],
    part_expr: &str,
    outer_filter_cols: &HashSet<(String, String)>,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    let y_names: Vec<String> = req
        .y_axis_fields
        .iter()
        .map(|y| y.trim().trim_start_matches('Σ').trim().to_string())
        .collect();
    if y_names.is_empty() {
        return Err("visual de hierarquia de data sem y_axis_fields".to_string());
    }
    let mut yaggs: Vec<YAgg> = Vec::with_capacity(y_names.len());
    for raw in &y_names {
        yaggs.push(resolve_y_agg(model, joiner, &req.table_id, raw, agg, outer_filter_cols)?);
    }
    let y_selects: Vec<String> = yaggs.iter().map(|y| format!("CAST({} AS DOUBLE)", y.sql)).collect();
    let sql = format!(
        "SELECT {cat} AS cat, {ys} FROM {base} AS b0{joins}{wh} GROUP BY {cat} ORDER BY ({cat} IS NULL) DESC, {cat} ASC",
        cat = part_expr,
        ys = y_selects.join(", "),
        base = super::duckdb_load::quote_ident(&joiner.base_duckdb),
        joins = joiner.join_sql(),
        wh = where_clause(wheres),
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("erro ao preparar pushdown de partes de data: {} | SQL: {}", e, sql))?;
    let mut rows_cursor = stmt
        .query([])
        .map_err(|e| format!("erro ao executar pushdown de partes de data: {} | SQL: {}", e, sql))?;

    let mut categories: Vec<String> = Vec::new();
    let mut category_keys: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut grid: Vec<Vec<Option<f64>>> = Vec::new();
    while let Some(row) = rows_cursor
        .next()
        .map_err(|e| format!("erro ao iterar pushdown de partes de data: {}", e))?
    {
        let n: Option<i64> = row
            .get(0)
            .map_err(|e| format!("erro lendo parte de data do pushdown: {}", e))?;
        // Blank date -> empty label, key `null` — matches
        // `query_planner::date_part_of`'s `None` arm (`execute_levels_query`
        // uses `String::new()`, never "Sem dados", for this specific case;
        // the frontend derives the "(Em branco)" display purely from the
        // `null` typed key, same universal rule every visual follows).
        let (label, key) = match n {
            Some(v) => (v.to_string(), serde_json::Value::from(v)),
            None => (String::new(), serde_json::Value::Null),
        };
        let mut vals: Vec<Option<f64>> = Vec::with_capacity(yaggs.len());
        for i in 0..yaggs.len() {
            vals.push(
                row.get::<_, Option<f64>>(i + 1)
                    .map_err(|e| format!("erro lendo valor do pushdown: {}", e))?,
            );
        }
        if vals.iter().any(Option::is_some) {
            categories.push(label);
            category_keys.push(vec![key]);
            grid.push(vals);
        }
    }

    let series: Vec<NativeVisualSeries> = yaggs
        .iter()
        .enumerate()
        .map(|(i, y)| NativeVisualSeries {
            name: y.name.clone(),
            data: grid.iter().map(|r| r[i]).collect(),
        })
        .collect();

    Ok(NativeVisualQueryResult {
        categories,
        series,
        summary_value: None,
        query_time_ms: elapsed_ms(t0),
        engine: "duckdb".to_string(),
        category_keys,
        legend_keys: Vec::new(),
        matrix: None,
    })
}

/// Translates one `NativeFilterInput` (value-list / IN, or `between`) into a
/// SQL condition, joining its table onto the fact table if needed. `None`
/// means "no values" — `build_filter_context` treats an empty value list as
/// "no filter at all" (see `dax::build_filter_context`), not "match
/// nothing", so pushdown must do the same instead of emitting `IN ()`.
fn translate_value_filter(
    model: &DaxModel,
    joiner: &mut Joiner<'_>,
    f: &NativeFilterInput,
) -> Result<Option<String>, String> {
    if f.values.is_empty() {
        return Ok(None);
    }
    let tbl = model
        .get_table(&f.table_id)
        .ok_or_else(|| format!("filtro em tabela desconhecida '{}'", f.table_id))?;
    let cidx = tbl
        .get_col_idx(&f.column)
        .ok_or_else(|| format!("filtro em coluna desconhecida '{}.{}'", f.table_id, f.column))?;
    let ct = tbl.col_types[cidx];
    let col_ref = joiner.col_ref(&tbl.name.to_lowercase(), &f.column)?;
    // v0.11 Frente H (item h): `between` (segmentador "Entre", relative-date
    // windows) is an inclusive *range*, not a 2-value IN list — see
    // `FilterContext::range_filters` for the DAX-path twin of this.
    if f.operator.as_deref() == Some("between") {
        if f.values.len() < 2 {
            return Err("filtro 'between' exige 2 valores".to_string());
        }
        // v0.14 Frente H (Pushdown 2): `between` on Text matches
        // `FilterContext::range_filters`' actual comparison — rows and
        // bounds are compared through `ValueKey::Text`, which lowercases
        // and trims first (`DaxValue::value_key`), NOT through the
        // case-sensitive raw `String::cmp` the scalar `<`/`>` DAX operators
        // use (`evaluator::compare_dax_values`). `text_norm_sql`/
        // `text_norm_literal` are the exact same fold `in_cond`/`eq_cond`
        // already use for equality, reused here for the range bounds.
        if ct == ColumnType::Text {
            let lo = literal::text_norm_literal(&f.values[0])?;
            let hi = literal::text_norm_literal(&f.values[1])?;
            return Ok(Some(format!("{} BETWEEN {} AND {}", literal::text_norm_sql(&col_ref), lo, hi)));
        }
        if ct == ColumnType::Currency {
            return Err("filtro 'between' em coluna Currency não suportado no pushdown (round 2)".to_string());
        }
        let lo = literal::literal_sql(ct, &f.values[0])?;
        let hi = literal::literal_sql(ct, &f.values[1])?;
        return Ok(Some(format!("{} BETWEEN {} AND {}", col_ref, lo, hi)));
    }
    // v0.11 Frente H (item a): case/blank-aware IN, same fold the DAX
    // evaluator's `value_key()` uses — see `literal::in_cond`.
    literal::in_cond(ct, &col_ref, &f.values).map(Some)
}

fn where_clause(wheres: &[String]) -> String {
    if wheres.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", wheres.join(" AND "))
    }
}

/// Card/KPI/gauge (one y-field, no grouping) and multi-card / bare-measures
/// visuals (N y-fields, no grouping, one row each): a single `SELECT
/// agg0, agg1, ... FROM fact <joins> WHERE ...` with no `GROUP BY`, which
/// DuckDB always answers with exactly one row (NULL aggregates on no
/// matching rows), matching `eval_field_value`'s `unwrap_or(0.0)`.
#[allow(clippy::too_many_arguments)]
fn execute_single_value(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    joiner: &mut Joiner<'_>,
    wheres: &[String],
    outer_filter_cols: &HashSet<(String, String)>,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    let is_card = matches!(req.visual_type.as_str(), "card" | "kpi" | "gauge");
    if is_card {
        let y_field = req.y_axis_fields.first().map(String::as_str).unwrap_or("");
        if y_field.trim().is_empty() {
            return Ok(NativeVisualQueryResult {
                categories: vec![y_field.to_string()],
                series: vec![NativeVisualSeries { name: y_field.to_string(), data: vec![Some(0.0)] }],
                summary_value: Some(0.0),
                query_time_ms: elapsed_ms(t0),
                engine: "duckdb".to_string(),
                category_keys: Vec::new(),
                legend_keys: Vec::new(),
                matrix: None,
            });
        }
    }

    if req.y_axis_fields.is_empty() {
        return Err("multi-card/card sem y_axis_fields".to_string());
    }
    let mut yaggs: Vec<YAgg> = Vec::with_capacity(req.y_axis_fields.len());
    for raw in &req.y_axis_fields {
        yaggs.push(resolve_y_agg(model, joiner, &req.table_id, raw, agg, outer_filter_cols)?);
    }
    let select: Vec<String> = yaggs.iter().map(|y| format!("CAST({} AS DOUBLE)", y.sql)).collect();
    let sql = format!(
        "SELECT {} FROM {} AS b0{}{}",
        select.join(", "),
        super::duckdb_load::quote_ident(&joiner.base_duckdb),
        joiner.join_sql(),
        where_clause(wheres)
    );

    let vals: Vec<Option<f64>> = conn
        .query_row(&sql, [], |row| {
            let mut out = Vec::with_capacity(yaggs.len());
            for i in 0..yaggs.len() {
                out.push(row.get::<_, Option<f64>>(i)?);
            }
            Ok(out)
        })
        .map_err(|e| format!("erro ao executar pushdown single-value: {} | SQL: {}", e, sql))?;

    let data: Vec<Option<f64>> = vals.into_iter().map(|v| Some(v.unwrap_or(0.0))).collect();
    let summary = data.first().copied().flatten();
    Ok(NativeVisualQueryResult {
        categories: yaggs.iter().map(|y| y.name.clone()).collect(),
        series: vec![NativeVisualSeries {
            name: if is_card { yaggs[0].name.clone() } else { "Valores".to_string() },
            data,
        }],
        summary_value: summary,
        query_time_ms: elapsed_ms(t0),
        engine: "duckdb".to_string(),
        category_keys: Vec::new(),
        legend_keys: Vec::new(),
        matrix: None,
    })
}

/// Single-category grouped chart: `SELECT cat, agg0, agg1, ... FROM <base>
/// LEFT JOIN <other> ... WHERE ... GROUP BY cat ORDER BY (cat IS NULL)
/// DESC, cat ASC`. `base`/`joins` already reflect the category's own table
/// as the driving side (`join::Joiner::set_base_table`, called by
/// `try_pushdown` before this). Rows where every y-value is NULL are
/// dropped after fetch, matching `query_planner`'s "any value non-blank"
/// keep rule; a text category's empty string is folded into the same
/// `NULL`/"Sem dados" bucket as a true blank, matching
/// `DaxValue::as_display_string`.
#[allow(clippy::too_many_arguments)]
fn execute_grouped(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    joiner: &mut Joiner<'_>,
    wheres: &[String],
    cat_col_sql: &str,
    cat_ct: ColumnType,
    sort_col_sql: Option<&str>,
    outer_filter_cols: &HashSet<(String, String)>,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    // Empty text ("") is blank for DAX display purposes too; normalize it to
    // NULL so it groups with genuine NULLs under "Sem dados" like
    // `DaxValue::as_display_string().is_empty()` does in `query_planner`.
    // Currency groups on the quantized value (see `group_expr_for_type`),
    // matching `DaxValue::Currency`'s ×10 000 fixed-decimal rounding.
    let cat_expr = group_expr_for_type(cat_col_sql, cat_ct);

    let y_names: Vec<String> = req
        .y_axis_fields
        .iter()
        .map(|y| y.trim().trim_start_matches('Σ').trim().to_string())
        .collect();
    if y_names.is_empty() {
        return Err("visual agrupado sem y_axis_fields".to_string());
    }
    let mut yaggs: Vec<YAgg> = Vec::with_capacity(y_names.len());
    for raw in &y_names {
        yaggs.push(resolve_y_agg(model, joiner, &req.table_id, raw, agg, outer_filter_cols)?);
    }
    let y_selects: Vec<String> = yaggs.iter().map(|y| format!("CAST({} AS DOUBLE)", y.sql)).collect();
    let sql = match sort_col_sql {
        Some(sort_sql) => format!(
            "SELECT {cat} AS cat, {ys} FROM {base} AS b0{joins}{wh} GROUP BY {cat}, {sort} \
             ORDER BY ({cat} IS NULL) DESC, {sort} ASC",
            cat = cat_expr,
            ys = y_selects.join(", "),
            base = super::duckdb_load::quote_ident(&joiner.base_duckdb),
            joins = joiner.join_sql(),
            wh = where_clause(wheres),
            sort = sort_sql,
        ),
        None => format!(
            "SELECT {cat} AS cat, {ys} FROM {base} AS b0{joins}{wh} GROUP BY {cat} ORDER BY ({cat} IS NULL) DESC, {cat} ASC",
            cat = cat_expr,
            ys = y_selects.join(", "),
            base = super::duckdb_load::quote_ident(&joiner.base_duckdb),
            joins = joiner.join_sql(),
            wh = where_clause(wheres),
        ),
    };

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("erro ao preparar pushdown agrupado: {} | SQL: {}", e, sql))?;
    let mut rows_cursor = stmt
        .query([])
        .map_err(|e| format!("erro ao executar pushdown agrupado: {} | SQL: {}", e, sql))?;

    let mut categories: Vec<String> = Vec::new();
    let mut category_keys: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut grid: Vec<Vec<Option<f64>>> = Vec::new();
    while let Some(row) = rows_cursor
        .next()
        .map_err(|e| format!("erro ao iterar pushdown agrupado: {}", e))?
    {
        let cat_vref = row
            .get_ref(0)
            .map_err(|e| format!("erro lendo categoria do pushdown: {}", e))?;
        // Typed key next to the label, same as the DAX path
        // (`collect_sorted_entries`: `DaxValue::to_json()`, `null` = BLANK),
        // so the frontend never has to guess the blank member from the text.
        let (label, key) = match cat_vref {
            duckdb::types::ValueRef::Null => ("Sem dados".to_string(), serde_json::Value::Null),
            other => {
                let v = super::duckdb_load::value_ref_to_dax(other, cat_ct);
                let disp = v.as_display_string();
                if disp.is_empty() {
                    ("Sem dados".to_string(), v.to_json())
                } else {
                    (disp, v.to_json())
                }
            }
        };
        let mut vals: Vec<Option<f64>> = Vec::with_capacity(yaggs.len());
        for i in 0..yaggs.len() {
            vals.push(
                row.get::<_, Option<f64>>(i + 1)
                    .map_err(|e| format!("erro lendo valor do pushdown: {}", e))?,
            );
        }
        if vals.iter().any(Option::is_some) {
            categories.push(label);
            category_keys.push(vec![key]);
            grid.push(vals);
        }
    }

    let series: Vec<NativeVisualSeries> = yaggs
        .iter()
        .enumerate()
        .map(|(i, y)| NativeVisualSeries {
            name: y.name.clone(),
            data: grid.iter().map(|r| r[i]).collect(),
        })
        .collect();

    Ok(NativeVisualQueryResult {
        categories,
        series,
        summary_value: None,
        query_time_ms: elapsed_ms(t0),
        engine: "duckdb".to_string(),
        category_keys,
        legend_keys: Vec::new(),
        matrix: None,
    })
}

/// v0.14 Frente H (item 1): category x legend grid — `SELECT cat, leg, agg
/// FROM <base> <joins> WHERE ... GROUP BY cat, leg`, with rows whose legend
/// value is BLANK excluded entirely (not folded into a "Sem dados" legend
/// series), matching `collect_sorted_entries(..., keep_blank_as_sem_dados:
/// false)` for the legend dimension in
/// `query_planner::execute_visual_query_dax`'s legend branch — a blank
/// legend FK never enters any (category, legend) cell there, so the row
/// contributes to NO series at all, category included. Categories/legend
/// members whose every cell is BLANK are dropped after the fetch, the same
/// "any value non-blank" keep rule `execute_grouped` uses.
#[allow(clippy::too_many_arguments)]
fn execute_legend_grouped(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    joiner: &mut Joiner<'_>,
    wheres: &[String],
    cat_col_sql: &str,
    cat_ct: ColumnType,
    leg_col_sql: &str,
    leg_ct: ColumnType,
    outer_filter_cols: &HashSet<(String, String)>,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    let cat_expr = group_expr_for_type(cat_col_sql, cat_ct);
    let leg_expr = group_expr_for_type(leg_col_sql, leg_ct);

    let primary_y = req.y_axis_fields.first().map(String::as_str).unwrap_or("");
    if primary_y.trim().is_empty() {
        return Err("visual de legenda sem y_axis_fields".to_string());
    }
    let yagg = resolve_y_agg(model, joiner, &req.table_id, primary_y, agg, outer_filter_cols)?;
    let y_select = format!("CAST({} AS DOUBLE)", yagg.sql);

    let mut all_wheres: Vec<String> = wheres.to_vec();
    all_wheres.push(format!("({}) IS NOT NULL", leg_expr));

    let sql = format!(
        "SELECT {cat} AS cat, {leg} AS leg, {y} AS val FROM {base} AS b0{joins}{wh} GROUP BY {cat}, {leg} \
         ORDER BY ({cat} IS NULL) DESC, {cat} ASC",
        cat = cat_expr,
        leg = leg_expr,
        y = y_select,
        base = super::duckdb_load::quote_ident(&joiner.base_duckdb),
        joins = joiner.join_sql(),
        wh = where_clause(&all_wheres),
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("erro ao preparar pushdown de legenda: {} | SQL: {}", e, sql))?;
    let mut rows_cursor = stmt
        .query([])
        .map_err(|e| format!("erro ao executar pushdown de legenda: {} | SQL: {}", e, sql))?;

    fn json_key(v: &serde_json::Value) -> String {
        serde_json::to_string(v).unwrap_or_default()
    }

    let mut cat_order: Vec<serde_json::Value> = Vec::new();
    let mut cat_labels: HashMap<String, String> = HashMap::new();
    let mut cat_cells: HashMap<String, HashMap<String, f64>> = HashMap::new();
    let mut leg_entries: Vec<(serde_json::Value, String)> = Vec::new();
    let mut leg_seen: HashSet<String> = HashSet::new();

    while let Some(row) = rows_cursor
        .next()
        .map_err(|e| format!("erro ao iterar pushdown de legenda: {}", e))?
    {
        let cat_vref = row
            .get_ref(0)
            .map_err(|e| format!("erro lendo categoria do pushdown: {}", e))?;
        let (cat_label, cat_key) = match cat_vref {
            duckdb::types::ValueRef::Null => ("Sem dados".to_string(), serde_json::Value::Null),
            other => {
                let v = super::duckdb_load::value_ref_to_dax(other, cat_ct);
                let disp = v.as_display_string();
                if disp.is_empty() { ("Sem dados".to_string(), v.to_json()) } else { (disp, v.to_json()) }
            }
        };
        let leg_vref = row
            .get_ref(1)
            .map_err(|e| format!("erro lendo legenda do pushdown: {}", e))?;
        // `all_wheres` already excludes NULL legend rows (see doc comment).
        let leg_v = super::duckdb_load::value_ref_to_dax(leg_vref, leg_ct);
        let leg_disp = leg_v.as_display_string();
        let leg_label = if leg_disp.is_empty() { "Sem dados".to_string() } else { leg_disp };
        let leg_key = leg_v.to_json();
        let val: Option<f64> = row
            .get(2)
            .map_err(|e| format!("erro lendo valor do pushdown: {}", e))?;
        let Some(val) = val else { continue };

        let ck = json_key(&cat_key);
        if !cat_labels.contains_key(&ck) {
            cat_order.push(cat_key.clone());
            cat_labels.insert(ck.clone(), cat_label.clone());
        }
        let lk = json_key(&leg_key);
        if leg_seen.insert(lk.clone()) {
            leg_entries.push((leg_key.clone(), leg_label.clone()));
        }
        cat_cells.entry(ck).or_default().insert(lk, val);
    }

    // Legend members in blank-first ascending order (Date/Currency already
    // rejected above, so a simple typed compare matches `ValueKey`'s `Ord`
    // for every column type this module accepts).
    leg_entries.sort_by(|a, b| cmp_json_blank_first(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)));

    let mut categories: Vec<String> = Vec::new();
    let mut category_keys: Vec<Vec<serde_json::Value>> = Vec::new();
    let mut grid: Vec<Vec<Option<f64>>> = Vec::new();
    for cat_key in &cat_order {
        let ck = json_key(cat_key);
        let cells = cat_cells.get(&ck);
        let row_vals: Vec<Option<f64>> = leg_entries
            .iter()
            .map(|(leg_key, _)| cells.and_then(|m| m.get(&json_key(leg_key)).copied()))
            .collect();
        if row_vals.iter().any(Option::is_some) {
            categories.push(cat_labels.get(&ck).cloned().unwrap_or_default());
            category_keys.push(vec![cat_key.clone()]);
            grid.push(row_vals);
        }
    }

    let mut series: Vec<NativeVisualSeries> = Vec::new();
    let mut legend_keys: Vec<serde_json::Value> = Vec::new();
    for (l_idx, (leg_key, leg_label)) in leg_entries.iter().enumerate() {
        let data: Vec<Option<f64>> = grid.iter().map(|r| r[l_idx]).collect();
        if data.iter().any(Option::is_some) {
            series.push(NativeVisualSeries { name: leg_label.clone(), data });
            legend_keys.push(leg_key.clone());
        }
    }

    Ok(NativeVisualQueryResult {
        categories,
        series,
        summary_value: None,
        query_time_ms: elapsed_ms(t0),
        engine: "duckdb".to_string(),
        category_keys,
        legend_keys,
        matrix: None,
    })
}

fn cmp_json_blank_first(a: &serde_json::Value, b: &serde_json::Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (serde_json::Value::Null, serde_json::Value::Null) => Ordering::Equal,
        (serde_json::Value::Null, _) => Ordering::Less,
        (_, serde_json::Value::Null) => Ordering::Greater,
        (serde_json::Value::Number(x), serde_json::Value::Number(y)) => x
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&y.as_f64().unwrap_or(0.0))
            .unwrap_or(Ordering::Equal),
        (serde_json::Value::Bool(x), serde_json::Value::Bool(y)) => x.cmp(y),
        (serde_json::Value::String(x), serde_json::Value::String(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}
