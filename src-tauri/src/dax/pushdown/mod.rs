// SPDX-License-Identifier: 0BSD
//! SQL pushdown for `query_planner::execute_visual_query`.
//!
//! DuckDB only computes **aggregations** (the "leaves" of a measure); the
//! rest of the DAX is evaluated by the engine over those values, and every
//! `FilterContext` (visual filters, `CALCULATE`, time intelligence) is the
//! engine's own, translated to a `FILTER (WHERE ...)` per leaf. Category
//! lists, labels, sorting and the blank member also come from the engine,
//! asked about the model without its fact tables. Anything outside the
//! supported subset is refused with a reason and the engine answers instead:
//! **nothing here ever approximates**. See `docs/PUSHDOWN.md`.
//!
//! Two execution modes:
//! - **grouped**: one `GROUP BY` per fact table, when every filter is the same
//!   for every category;
//! - **per context**: one filtered aggregate per (category, leaf), when a
//!   modifier overrides the axis or depends on the context (`DATEADD`, a
//!   disconnected `SELECTEDVALUE` axis...).
//!
//! `VETROBI_PUSHDOWN=0` disables the module.

mod compile;
mod filters;
mod keys;
mod row;
mod schema;
mod datetime;

#[cfg(test)]
mod tests_differential;

#[cfg(test)]
mod tests_measures;

#[cfg(test)]
mod tests_rhino;

#[cfg(test)]
mod bench_rhino;

#[cfg(test)]
#[path = "bench.rs"]
mod bench_tests;

use super::duckdb_load::value_ref_to_dax;
use super::query_planner::{
    collect_groups, collect_sorted_entries, execute_visual_query, relationship_orphans_exist,
    resolve_table_and_col, NativeGroupLevel, NativeVisualQueryRequest, NativeVisualQueryResult,
    NativeVisualSeries,
};
use super::{build_filter_context, ColumnType, DaxModel, DaxValue, FilterContext, ValueKey};
use compile::{Agg, Compiler, Program, MAX_COLUMNS};
use duckdb::Connection;
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

/// Per-context mode: most (category x legend) cells one query may carry.
const MAX_CELLS: usize = 500;
/// Aggregates per statement: DuckDB's memory grows much faster than linearly
/// with the number of filtered aggregate columns in one query.
const BATCH_COLUMNS: usize = 64;

pub fn pushdown_enabled() -> bool {
    std::env::var("VETROBI_PUSHDOWN").map(|v| v != "0").unwrap_or(true)
}

fn elapsed_ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

/// One grouping column of the visual.
struct AxisSpec {
    table: String,
    column: String,
    ct: ColumnType,
    part: Option<String>,
    /// Field name as requested (for `collect_groups`).
    field: String,
}

/// One member of an axis, as the engine lists it.
struct Member {
    label: String,
    key: ValueKey,
    json: JsonValue,
    /// Values of the column the member stands for.
    allowed: HashSet<ValueKey>,
}

/// Leaf values per group, one map per fact table.
type Cells = HashMap<Vec<ValueKey>, HashMap<usize, DaxValue>>;

fn single_value_shape(req: &NativeVisualQueryRequest) -> bool {
    matches!(req.visual_type.as_str(), "card" | "kpi" | "gauge")
        || req.visual_type == "multi-card"
        || (req.x_axis_field.is_none()
            && !req.y_axis_fields.is_empty()
            && !matches!(req.visual_type.as_str(), "slicer" | "table" | "action-button" | "textbox"))
}

fn axis_spec(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    field: &str,
    date_part: Option<&str>,
) -> Result<AxisSpec, String> {
    let (table, column) = resolve_table_and_col(model, &req.table_id, field);
    let tbl = model.get_table(&table).ok_or_else(|| format!("tabela de categoria '{table}' não encontrada"))?;
    let cidx = tbl
        .get_col_idx(&column)
        .ok_or_else(|| format!("coluna de categoria '{table}.{column}' não encontrada"))?;
    let ct = tbl.col_types[cidx];
    let part = date_part.map(str::to_ascii_lowercase);
    if let Some(p) = &part {
        if !matches!(p.as_str(), "year" | "quarter" | "month" | "day") {
            return Err(format!("date_part '{p}' não suportado no pushdown"));
        }
        if ct != ColumnType::Date {
            return Err(format!("date_part exige coluna Date, '{table}.{column}' não é Date"));
        }
    }
    Ok(AxisSpec {
        table: tbl.name.to_lowercase(),
        column: tbl.columns[cidx].clone(),
        ct,
        part,
        field: field.to_string(),
    })
}

fn axes_of(model: &DaxModel, req: &NativeVisualQueryRequest) -> Result<Vec<AxisSpec>, String> {
    let legend = req.legend_field.as_deref().filter(|s| !s.trim().is_empty());
    let category = if !req.category_levels.is_empty() {
        let [level] = req.category_levels.as_slice() else {
            return Err("category_levels com múltiplos níveis fica no motor DAX".to_string());
        };
        let Some(part) = level.date_part.as_deref() else {
            return Err("category_levels sem date_part não suportado no pushdown".to_string());
        };
        if legend.is_some() {
            return Err("legenda combinada com hierarquia de data não suportada no pushdown".to_string());
        }
        axis_spec(model, req, &level.field, Some(part))?
    } else {
        let raw = req.x_axis_field.as_deref().unwrap_or("");
        if raw.trim().is_empty() {
            return Err("sem x_axis_field e não é card/kpi/multi-card".to_string());
        }
        axis_spec(model, req, raw, None)?
    };
    let mut axes = vec![category];
    if let Some(leg) = legend {
        axes.push(axis_spec(model, req, leg, None)?);
    }
    Ok(axes)
}

pub fn try_pushdown(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    if !req.drill_filters.is_empty() {
        return Err("drill_filters não suportado no pushdown".to_string());
    }
    if !req.matrix_rows.is_empty() {
        return Err("matriz com níveis (subtotais por nó) fica no motor DAX".to_string());
    }
    if matches!(req.visual_type.as_str(), "slicer" | "action-button" | "textbox") {
        return Err(format!("visual_type '{}' fica no caminho DAX", req.visual_type));
    }
    if !model.active_roles.is_empty() && !model.roles.is_empty() {
        return Err("RLS ativa".to_string());
    }
    model.get_table(&req.table_id).ok_or_else(|| format!("tabela base '{}' não encontrada", req.table_id))?;
    let base = build_filter_context(&req.filters, model);
    if single_value_shape(req) {
        single_values(model, conn, req, agg, &base, t0)
    } else {
        grouped(model, conn, req, agg, &base, t0)
    }
}

fn clean_name(raw: &str) -> String {
    raw.trim().trim_start_matches('Σ').trim().to_string()
}

/// Splits compile results: refuses the whole visual only if nothing compiled
/// (or nothing is left for SQL to compute).
fn refusals(c: &Compiler<'_>, programs: &[Result<Program, String>]) -> Result<Vec<String>, String> {
    if c.leaves.is_empty() && programs.iter().all(Result::is_ok) {
        return Err("nada a agregar em SQL".to_string());
    }
    let errs: Vec<String> = programs.iter().filter_map(|p| p.as_ref().err().cloned()).collect();
    if errs.len() == programs.len() {
        return Err(errs.into_iter().next().unwrap_or_else(|| "visual sem y_axis_fields".to_string()));
    }
    Ok(errs)
}

fn partial_note(errs: &[String]) -> Option<String> {
    (!errs.is_empty()).then(|| format!("parte no motor DAX: {}", errs.join("; ")))
}

fn result(
    categories: Vec<String>,
    series: Vec<NativeVisualSeries>,
    summary_value: Option<f64>,
    category_keys: Vec<Vec<JsonValue>>,
    legend_keys: Vec<JsonValue>,
    diagnostic: Option<String>,
    t0: Instant,
) -> NativeVisualQueryResult {
    NativeVisualQueryResult {
        categories,
        series,
        summary_value,
        query_time_ms: elapsed_ms(t0),
        engine: "duckdb".to_string(),
        category_keys,
        legend_keys,
        matrix: None,
        diagnostic,
    }
}

/// The engine's answer for the y fields pushdown refused.
fn engine_subset(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    fields: Vec<String>,
) -> Result<NativeVisualQueryResult, String> {
    let mut sub = req.clone();
    sub.y_axis_fields = fields;
    sub.visual_calculations = Vec::new();
    execute_visual_query(model, &sub)
}

/// Card/KPI/gauge and visuals with only values: one unfiltered-by-group query.
fn single_values(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    base: &FilterContext,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    let is_card = matches!(req.visual_type.as_str(), "card" | "kpi" | "gauge");
    if req.y_axis_fields.is_empty() {
        return Err("card sem y_axis_fields".to_string());
    }
    let fields: Vec<String> = if is_card {
        vec![req.y_axis_fields[0].clone()]
    } else {
        req.y_axis_fields.iter().map(|f| clean_name(f)).collect()
    };
    let mut c = Compiler::new(model, conn, Vec::new());
    let programs: Vec<_> = fields.iter().map(|f| c.field(&req.table_id, f, agg, base)).collect();
    let errs = refusals(&c, &programs)?;
    let cells = run_leaves(&c, conn, &[])?;
    let row = cells.get(&Vec::new());
    let refused: Vec<String> =
        fields.iter().zip(&programs).filter(|(_, p)| p.is_err()).map(|(f, _)| f.clone()).collect();
    let fallback = if refused.is_empty() { None } else { Some(engine_subset(model, req, refused)?) };
    let mut fallback_values = fallback.iter().flat_map(|r| r.series[0].data.iter().copied());
    let mut data = Vec::with_capacity(fields.len());
    for p in &programs {
        data.push(match p {
            Ok(p) => Some(p.eval(model, &|i| leaf_value(&c, row, i))?.unwrap_or(0.0)),
            Err(_) => fallback_values.next().flatten(),
        });
    }
    let summary = data.first().copied().flatten();
    let name = if is_card { fields[0].clone() } else { "Valores".to_string() };
    Ok(result(
        fields,
        vec![NativeVisualSeries { name, data }],
        summary,
        Vec::new(),
        Vec::new(),
        partial_note(&errs),
        t0,
    ))
}

fn leaf_value(c: &Compiler<'_>, row: Option<&HashMap<usize, DaxValue>>, i: usize) -> DaxValue {
    row.and_then(|r| r.get(&i).cloned()).unwrap_or_else(|| c.leaves[i].out.value(None))
}

/// One query per fact table computing every leaf, grouped by `group` axes.
fn run_leaves(c: &Compiler<'_>, conn: &Connection, group: &[&AxisSpec]) -> Result<Cells, String> {
    let mut by_table: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, leaf) in c.leaves.iter().enumerate() {
        by_table.entry(leaf.table.as_str()).or_default().push(i);
    }
    let mut cells: Cells = HashMap::new();
    let batches = by_table.into_iter().flat_map(|(t, l)| {
        l.chunks(BATCH_COLUMNS).map(|chunk| (t, chunk.to_vec())).collect::<Vec<_>>()
    });
    for (table, leaves) in batches {
        let mut source = c.sources[table].clone();
        let mut select: Vec<String> = Vec::new();
        for (i, axis) in group.iter().enumerate() {
            let (col, _) = source.column(c.model, &axis.table, &axis.column)?;
            select.push(format!("{} AS k{i}", group_key_sql(&col, axis)));
        }
        // Row expressions and conditions are projected once and shared.
        let mut values: Vec<&str> = Vec::new();
        let mut conds: Vec<&str> = Vec::new();
        let mut aggs = Vec::with_capacity(leaves.len());
        for &i in &leaves {
            let leaf = &c.leaves[i];
            let v = leaf.value.as_deref().map(|v| position(&mut values, v));
            let cond = (!leaf.cond.is_empty()).then(|| position(&mut conds, leaf.cond.as_str()));
            aggs.push(aggregate_sql(leaf.agg, leaf.zero_is_blank, v, cond));
        }
        select.extend(values.iter().enumerate().map(|(i, v)| format!("{v} AS v{i}")));
        select.extend(conds.iter().enumerate().map(|(i, v)| format!("({v}) AS c{i}")));
        if select.is_empty() {
            select.push("1 AS one".to_string());
        }
        let keys: Vec<String> = (0..group.len()).map(|i| format!("k{i}")).collect();
        let mut sql = format!(
            "WITH s AS (SELECT {} FROM {}) SELECT {} FROM s",
            select.join(", "),
            source.from_sql(c.model)?,
            keys.iter().cloned().chain(aggs).collect::<Vec<_>>().join(", ")
        );
        if !keys.is_empty() {
            sql.push_str(&format!(" GROUP BY {}", keys.join(", ")));
        }
        let mut stmt = conn.prepare(&sql).map_err(|e| format!("erro ao preparar pushdown: {e}"))?;
        let mut rows = stmt.query([]).map_err(|e| format!("erro ao executar pushdown: {e}"))?;
        while let Some(row) = rows.next().map_err(|e| format!("erro ao iterar pushdown: {e}"))? {
            let mut key = Vec::with_capacity(group.len());
            for (i, axis) in group.iter().enumerate() {
                let v = row.get_ref(i).map_err(|e| e.to_string())?;
                key.push(group_key(v, axis)?);
            }
            let entry = cells.entry(key).or_default();
            for (n, &i) in leaves.iter().enumerate() {
                let v: Option<f64> =
                    row.get(group.len() + n).map_err(|e| format!("erro lendo valor do pushdown: {e}"))?;
                entry.insert(i, c.leaves[i].out.value(v));
            }
        }
    }
    Ok(cells)
}

fn position<'a>(list: &mut Vec<&'a str>, s: &'a str) -> usize {
    list.iter().position(|x| *x == s).unwrap_or_else(|| {
        list.push(s);
        list.len() - 1
    })
}

fn aggregate_sql(agg: Agg, zero_is_blank: bool, value: Option<usize>, cond: Option<usize>) -> String {
    let filter = cond.map(|c| format!(" FILTER (WHERE c{c})")).unwrap_or_default();
    let v = value.map(|v| format!("v{v}")).unwrap_or_default();
    // Currency is summed as scaled integers: exact, like the engine.
    let scale = |sql: String, cur: bool| if cur { format!("{sql} / 10000.0") } else { sql };
    let rows = format!("COUNT(*){filter}");
    let body = match agg {
        Agg::Sum(true) => scale(format!("CAST(SUM({v}){filter} AS DOUBLE)"), true),
        Agg::Sum(false) => format!("SUM(CAST({v} AS DOUBLE)){filter}"),
        Agg::Avg(cur) => {
            let sum = if cur {
                scale(format!("CAST(SUM({v}){filter} AS DOUBLE)"), true)
            } else {
                format!("SUM(CAST({v} AS DOUBLE)){filter}")
            };
            format!("({sum}) / NULLIF(COUNT({v}){filter}, 0)")
        }
        Agg::Min(cur) => scale(format!("CAST(MIN({v}){filter} AS DOUBLE)"), cur),
        Agg::Max(cur) => scale(format!("CAST(MAX({v}){filter} AS DOUBLE)"), cur),
        Agg::CountValues => format!("NULLIF(COUNT({v}){filter}, 0)"),
        Agg::CountRows => format!("NULLIF({rows}, 0)"),
        Agg::Count => format!("CASE WHEN {rows} = 0 THEN NULL ELSE COUNT({v}){filter} END"),
        Agg::Distinct => format!(
            "CASE WHEN {rows} = 0 THEN NULL ELSE COUNT(DISTINCT {v}){filter} + \
             MAX(CASE WHEN {v} IS NULL THEN 1 ELSE 0 END){filter} END"
        ),
    };
    let body = if zero_is_blank { format!("NULLIF({body}, 0)") } else { body };
    format!("CAST({body} AS DOUBLE)")
}

fn group_key_sql(col: &str, axis: &AxisSpec) -> String {
    match &axis.part {
        Some(p) => datetime::date_part_sql_expr(col, p).expect("date_part validado"),
        None => keys::key_sql(col, axis.ct),
    }
}

fn group_key(v: duckdb::types::ValueRef<'_>, axis: &AxisSpec) -> Result<ValueKey, String> {
    if axis.part.is_none() {
        return keys::decode(v, axis.ct);
    }
    Ok(match keys::decode(v, ColumnType::Integer)? {
        ValueKey::Num(n) => ValueKey::Num(n.saturating_mul(1_000_000)),
        other => other,
    })
}

/// True for an axis on a fact table: its members come from SQL. Every other
/// axis is listed by the engine over the dimension-only model.
fn fact_axis(c: &Compiler<'_>, axis: &AxisSpec) -> bool {
    c.dims.get_table(&axis.table).is_none()
}

/// Whether the blank member of `dim` has fact rows that match no row of it.
fn has_orphans(
    c: &mut Compiler<'_>,
    conn: &Connection,
    dim: &str,
    base: &FilterContext,
) -> Result<bool, String> {
    let facts: Vec<String> = c
        .model
        .relationships
        .iter()
        .filter(|r| r.is_active && r.to_table.eq_ignore_ascii_case(dim))
        .map(|r| r.from_table.to_lowercase())
        .collect();
    for fact in facts {
        if !filters::is_fact(&schema::classify(c.model, &fact)) {
            return Ok(relationship_orphans_exist(c.model, base, dim));
        }
        let cond = c.fact_condition(&fact, base)?;
        let mut source = c.sources[&fact].clone();
        let Some(i) = source.dims.iter().position(|d| d.table == dim) else { continue };
        source.used.insert(i);
        let mut wheres = vec![format!("b{}.__vbm IS NULL", i + 1)];
        if !cond.is_empty() {
            wheres.push(format!("({cond})"));
        }
        let sql = format!(
            "SELECT EXISTS(SELECT 1 FROM {} WHERE {})",
            source.from_sql(c.model)?,
            wheres.join(" AND ")
        );
        if conn.query_row(&sql, [], |r| r.get::<_, bool>(0)).map_err(|e| format!("erro no pushdown: {e}"))? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn fact_members(
    c: &mut Compiler<'_>,
    conn: &Connection,
    axis: &AxisSpec,
    base: &FilterContext,
) -> Result<Vec<Member>, String> {
    let tbl = c.model.get_table(&axis.table).ok_or_else(|| "tabela de categoria não encontrada".to_string())?;
    if tbl.sort_by_columns.contains_key(&axis.column.to_lowercase()) {
        return Err("sortByColumn em coluna da própria tabela fato".to_string());
    }
    if axis.ct == ColumnType::Text && text_case_collision(tbl, &axis.column) {
        return Err(format!(
            "coluna '{}.{}' tem textos que diferem só em maiúsculas/minúsculas",
            axis.table, axis.column
        ));
    }
    let cond = c.fact_condition(&axis.table, base)?;
    let mut source = c.sources[&axis.table].clone();
    let (col, _) = source.column(c.model, &axis.table, &axis.column)?;
    let cond = if cond.is_empty() { "TRUE".to_string() } else { cond };
    let sql = format!(
        "WITH s AS (SELECT {} AS k, {col} AS raw, b0.rowid AS rid, ({cond}) AS keep FROM {}) \
         SELECT k, arg_min(raw, rid) FROM s WHERE keep GROUP BY k",
        group_key_sql(&col, axis),
        source.from_sql(c.model)?
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| format!("erro ao preparar categorias: {e}"))?;
    let mut rows = stmt.query([]).map_err(|e| format!("erro ao listar categorias: {e}"))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(|e| format!("erro ao listar categorias: {e}"))? {
        let key = group_key(row.get_ref(0).map_err(|e| e.to_string())?, axis)?;
        let (label, json) = match (&key, &axis.part) {
            (ValueKey::Blank, Some(_)) => (String::new(), JsonValue::Null),
            (ValueKey::Blank, None) => ("Sem dados".to_string(), JsonValue::Null),
            (ValueKey::Num(n), Some(_)) => ((n / 1_000_000).to_string(), JsonValue::from(n / 1_000_000)),
            _ => {
                let v = value_ref_to_dax(row.get_ref(1).map_err(|e| e.to_string())?, axis.ct);
                (v.as_display_string(), v.to_json())
            }
        };
        out.push(Member { label, allowed: HashSet::from([key.clone()]), key, json });
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}

fn text_case_collision(tbl: &super::DaxTableData, column: &str) -> bool {
    let Some(c) = tbl.get_col_idx(column) else { return false };
    let mut exact = HashSet::new();
    let mut folded = HashSet::new();
    for row in &tbl.rows {
        if let DaxValue::Text(s) = &row[c] {
            exact.insert(s.trim());
            folded.insert(s.trim().to_lowercase());
        }
    }
    exact.len() != folded.len()
}

/// Members of one axis in the engine's order. `blank`: the category keeps the
/// blank member ("Sem dados"), the legend doesn't.
fn members(
    c: &mut Compiler<'_>,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    axis: &AxisSpec,
    base: &FilterContext,
    blank: bool,
) -> Result<Vec<Member>, String> {
    let mut out = if fact_axis(c, axis) {
        fact_members(c, conn, axis, base)?
    } else if let Some(part) = &axis.part {
        let level = NativeGroupLevel { field: axis.field.clone(), date_part: Some(part.clone()) };
        let (_, _, groups) = collect_groups(&c.dims, req, base, &level);
        groups
            .into_iter()
            .map(|g| {
                let key = match g.key.as_i64() {
                    Some(n) => ValueKey::Num(n.saturating_mul(1_000_000)),
                    None => ValueKey::Blank,
                };
                Member { label: g.label, key, json: g.key, allowed: g.allowed }
            })
            .collect()
    } else {
        let listed = collect_sorted_entries(&c.dims, &axis.table, &axis.column, base, blank);
        let mut out: Vec<Member> = listed
            .into_iter()
            .map(|(label, key, json)| Member { label, allowed: HashSet::from([key.clone()]), key, json })
            .collect();
        if blank
            && !out.iter().any(|m| m.key == ValueKey::Blank)
            && c.dims.blank_member_visible(&axis.table, base)
            && has_orphans(c, conn, &axis.table, base)?
        {
            out.insert(
                0,
                Member {
                    label: "Sem dados".to_string(),
                    key: ValueKey::Blank,
                    json: JsonValue::Null,
                    allowed: HashSet::from([ValueKey::Blank]),
                },
            );
        }
        out
    };
    if !blank {
        out.retain(|m| m.key != ValueKey::Blank);
    }
    Ok(out)
}

/// Whether one `GROUP BY` answers every category: each leaf's fact reaches
/// every axis directly and nothing differs from one category to the next.
fn can_group(c: &Compiler<'_>, axes: &[AxisSpec]) -> bool {
    !c.per_context
        && c.leaves.iter().all(|leaf| {
            let source = &c.sources[&leaf.table];
            axes.iter().all(|a| {
                a.table == source.table
                    || (source.dims.iter().any(|d| d.table == a.table) && !schema::touches_two_way(c.model, &a.table))
            })
        })
}

fn cell_context(base: &FilterContext, axes: &[AxisSpec], cell: &[&Member]) -> FilterContext {
    let mut ctx = base.clone();
    for (axis, member) in axes.iter().zip(cell) {
        ctx.set_column_filter(&axis.table, &axis.column, member.allowed.clone());
    }
    ctx
}

/// Single category (optionally x legend) charts.
fn grouped(
    model: &DaxModel,
    conn: &Connection,
    req: &NativeVisualQueryRequest,
    agg: &str,
    base: &FilterContext,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    let axes = axes_of(model, req)?;
    let legend = axes.len() == 2;
    let names: Vec<String> = req.y_axis_fields.iter().map(|y| clean_name(y)).collect();
    let fields: &[String] = if legend { &names[..names.len().min(1)] } else { &names };
    if fields.is_empty() {
        return Err("visual agrupado sem y_axis_fields".to_string());
    }
    let lower: Vec<(String, String)> = axes.iter().map(|a| (a.table.clone(), a.column.to_lowercase())).collect();
    let mut c = Compiler::new(model, conn, lower);
    let programs: Vec<_> = fields.iter().map(|f| c.field(&req.table_id, f, agg, base)).collect();
    let errs = refusals(&c, &programs)?;

    let cats = members(&mut c, conn, req, &axes[0], base, true)?;
    let legs = if legend { members(&mut c, conn, req, &axes[1], base, false)? } else { Vec::new() };
    let cells: Vec<Vec<&Member>> = if legend {
        cats.iter().flat_map(|a| legs.iter().map(move |b| vec![a, b])).collect()
    } else {
        cats.iter().map(|a| vec![a]).collect()
    };

    // grid[cell][field]; `None` for a refused field.
    let mut grid: Vec<Vec<Option<f64>>> = Vec::with_capacity(cells.len());
    if can_group(&c, &axes) {
        let group: Vec<&AxisSpec> = axes.iter().collect();
        let values = run_leaves(&c, conn, &group)?;
        for cell in &cells {
            let key: Vec<ValueKey> = cell.iter().map(|m| m.key.clone()).collect();
            let row = values.get(&key);
            let mut out = Vec::with_capacity(programs.len());
            for p in &programs {
                out.push(match p {
                    Ok(p) => p.eval(model, &|i| leaf_value(&c, row, i))?,
                    Err(_) => None,
                });
            }
            grid.push(out);
        }
    } else {
        if cells.len() > MAX_CELLS {
            return Err(format!(
                "{} categorias com filtro dependente de contexto (máximo {MAX_CELLS})",
                cells.len()
            ));
        }
        let mut per_cell = Vec::with_capacity(cells.len());
        for cell in &cells {
            let ctx = cell_context(base, &axes, cell);
            let cell_programs: Vec<Option<Program>> = fields
                .iter()
                .zip(&programs)
                .map(|(f, p)| match p {
                    Ok(_) => c.field(&req.table_id, f, agg, &ctx).map(Some),
                    Err(_) => Ok(None),
                })
                .collect::<Result<_, _>>()?;
            per_cell.push(cell_programs);
            if c.leaves.len() > MAX_COLUMNS {
                return Err("filtros por categoria demais para uma consulta".to_string());
            }
        }
        let values = run_leaves(&c, conn, &[])?;
        let row = values.get(&Vec::new());
        for cell_programs in &per_cell {
            let mut out = Vec::with_capacity(cell_programs.len());
            for p in cell_programs {
                out.push(match p {
                    Some(p) => p.eval(model, &|i| leaf_value(&c, row, i))?,
                    None => None,
                });
            }
            grid.push(out);
        }
    }

    let note = partial_note(&errs);
    if legend {
        return Ok(legend_result(&cats, &legs, &grid, note, t0));
    }

    let refused: Vec<String> =
        fields.iter().zip(&programs).filter(|(_, p)| p.is_err()).map(|(f, _)| f.clone()).collect();
    if !refused.is_empty() {
        let other = engine_subset(model, req, refused)?;
        let by_key: HashMap<String, usize> =
            other.category_keys.iter().enumerate().map(|(i, k)| (json_text(k.first()), i)).collect();
        let mut found = 0;
        for (cat, row) in cats.iter().zip(grid.iter_mut()) {
            let Some(&at) = by_key.get(&json_text(Some(&cat.json))) else { continue };
            found += 1;
            let mut series = other.series.iter();
            for (value, p) in row.iter_mut().zip(&programs) {
                if p.is_err() {
                    *value = series.next().and_then(|s| s.data[at]);
                }
            }
        }
        if found != other.category_keys.len() {
            return Err("categorias do motor DAX não casam com as do pushdown".to_string());
        }
    }

    let mut categories = Vec::new();
    let mut category_keys = Vec::new();
    let mut series: Vec<NativeVisualSeries> =
        fields.iter().map(|n| NativeVisualSeries { name: n.clone(), data: Vec::new() }).collect();
    for (cat, row) in cats.iter().zip(grid) {
        if row.iter().all(Option::is_none) {
            continue;
        }
        categories.push(cat.label.clone());
        category_keys.push(vec![cat.json.clone()]);
        for (s, v) in series.iter_mut().zip(row) {
            s.data.push(v);
        }
    }
    Ok(result(categories, series, None, category_keys, Vec::new(), note, t0))
}

fn json_text(v: Option<&JsonValue>) -> String {
    v.map(JsonValue::to_string).unwrap_or_default()
}

/// Same keep rules as the engine's legend branch: rows with any value, then
/// legend members with any value on the kept rows.
fn legend_result(
    cats: &[Member],
    legs: &[Member],
    grid: &[Vec<Option<f64>>],
    note: Option<String>,
    t0: Instant,
) -> NativeVisualQueryResult {
    let n = legs.len();
    let kept: Vec<(&Member, Vec<Option<f64>>)> = cats
        .iter()
        .enumerate()
        .map(|(i, cat)| (cat, (0..n).map(|l| grid[i * n + l][0]).collect::<Vec<_>>()))
        .filter(|(_, row)| row.iter().any(Option::is_some))
        .collect();
    let mut series = Vec::new();
    let mut legend_keys = Vec::new();
    for (l, leg) in legs.iter().enumerate() {
        let data: Vec<Option<f64>> = kept.iter().map(|(_, row)| row[l]).collect();
        if data.iter().any(Option::is_some) {
            series.push(NativeVisualSeries { name: leg.label.clone(), data });
            legend_keys.push(leg.json.clone());
        }
    }
    result(
        kept.iter().map(|(c, _)| c.label.clone()).collect(),
        series,
        None,
        kept.iter().map(|(c, _)| vec![c.json.clone()]).collect(),
        legend_keys,
        note,
        t0,
    )
}
