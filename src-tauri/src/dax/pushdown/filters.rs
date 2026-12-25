// SPDX-License-Identifier: 0BSD
//! Turns an engine `FilterContext` into the SQL condition that keeps exactly
//! the fact rows the engine would keep.

use super::super::duckdb_load::quote_ident;
use super::super::{ColumnType, DaxModel, FilterContext, ValueKey};
use super::keys;
use super::schema::{Class, Dim};
use std::collections::{BTreeSet, HashSet};

/// The `FROM` of one fact table: `b0` plus `b1..bn`, one per direct dimension,
/// joined only when something reads them.
#[derive(Debug, Clone)]
pub(super) struct FactSource {
    pub table: String,
    pub duckdb: String,
    pub dims: Vec<Dim>,
    pub used: BTreeSet<usize>,
}

impl FactSource {
    /// SQL for `table.column` seen from this fact (itself or a direct dimension).
    pub(super) fn column(&mut self, model: &DaxModel, table: &str, column: &str) -> Result<(String, ColumnType), String> {
        let tbl = model.get_table(table).ok_or_else(|| format!("tabela '{table}' não encontrada"))?;
        let cidx = tbl.get_col_idx(column).ok_or_else(|| format!("coluna '{table}[{column}]' não encontrada"))?;
        let ct = tbl.col_types[cidx];
        let name = quote_ident(&tbl.columns[cidx]);
        let key = tbl.name.to_lowercase();
        if key == self.table {
            return Ok((format!("b0.{name}"), ct));
        }
        let Some(i) = self.dims.iter().position(|d| d.table == key) else {
            return Err(format!("sem relacionamento ativo e unidirecional de '{}' para '{}'", self.table, key));
        };
        self.used.insert(i);
        Ok((format!("b{}.{name}", i + 1), ct))
    }

    pub(super) fn from_sql(&self, model: &DaxModel) -> Result<String, String> {
        let mut out = format!("{} AS b0", quote_ident(&self.duckdb));
        for &i in &self.used {
            let d = &self.dims[i];
            let duck = model
                .duckdb_table_name(&d.table)
                .ok_or_else(|| format!("tabela '{}' sem tabela DuckDB", d.table))?;
            let ct = model
                .get_table(&d.table)
                .and_then(|t| t.get_col_idx(&d.pk).map(|c| t.col_types[c]))
                .ok_or_else(|| format!("chave de '{}' não encontrada", d.table))?;
            let (mut l, mut r) = (format!("b0.{}", quote_ident(&d.fk)), format!("b{}.{}", i + 1, quote_ident(&d.pk)));
            // Text keys match like `value_key()`: trimmed and case-insensitive.
            if ct == ColumnType::Text {
                (l, r) = (keys::key_sql(&l, ct), keys::key_sql(&r, ct));
            }
            out.push_str(&format!(
                " LEFT JOIN (SELECT *, TRUE AS __vbm FROM {}) AS b{} ON {l} IS NOT DISTINCT FROM {r}",
                quote_ident(duck),
                i + 1
            ));
        }
        Ok(out)
    }
}

/// One conjunct of a fact condition.
#[derive(Debug, Clone)]
pub(super) struct Atom {
    /// The whole conjunct as SQL (also its identity).
    pub sql: String,
    /// Set when it only tests a column's key against a set, so rows can be
    /// grouped by the key and tested outside SQL.
    pub member: Option<Member>,
    /// `(flag column, answer)` for fact rows that match no dimension row.
    pub unmatched: Option<(String, bool)>,
}

#[derive(Debug, Clone)]
pub(super) struct Member {
    pub expr: String,
    pub ct: ColumnType,
    pub keys: std::rc::Rc<HashSet<ValueKey>>,
}

impl Atom {
    fn raw(sql: String) -> Self {
        Atom { sql, member: None, unmatched: None }
    }

    fn set(col: &str, ct: ColumnType, set: &HashSet<ValueKey>) -> Self {
        Atom {
            sql: keys::in_set_sql(col, ct, set.iter()),
            member: Some(Member { expr: keys::key_sql(col, ct), ct, keys: std::rc::Rc::new(set.clone()) }),
            unmatched: None,
        }
    }

    /// The same test on a dimension column: fact rows without a dimension row
    /// follow the dimension's blank member.
    fn guarded(self, flag: &str, keep: bool) -> Self {
        Atom {
            sql: format!("CASE WHEN {flag} IS NULL THEN {} ELSE {} END", if keep { "TRUE" } else { "FALSE" }, self.sql),
            unmatched: Some((flag.to_string(), keep)),
            ..self
        }
    }
}

/// The conjunction as one SQL condition (empty = every row).
pub(super) fn condition_sql(atoms: &[Atom]) -> String {
    atoms.iter().map(|a| a.sql.as_str()).collect::<Vec<_>>().join(" AND ")
}

/// Conditions for the column and range filters `ctx` holds on `table` itself,
/// written against `alias`. Sorted, so equal contexts give equal SQL.
fn own_conditions(model: &DaxModel, ctx: &FilterContext, table: &str, alias: &str) -> Result<Vec<Atom>, String> {
    let Some(tbl) = model.get_table(table) else { return Ok(Vec::new()) };
    let col = |name: &str| {
        tbl.get_col_idx(name).map(|i| (format!("{alias}.{}", quote_ident(&tbl.columns[i])), tbl.col_types[i]))
    };
    let mut out = Vec::new();
    for (c, allowed) in ctx.filters.get(table).into_iter().flatten() {
        // A filter on a column the table doesn't have is ignored by the engine.
        if let Some((sql, ct)) = col(c) {
            out.push(Atom::set(&sql, ct, allowed));
        }
    }
    for (c, (lo, hi)) in ctx.range_filters.get(table).into_iter().flatten() {
        if let Some((sql, ct)) = col(c) {
            out.push(Atom::raw(keys::range_sql(&sql, ct, lo, hi)?));
        }
    }
    out.sort_unstable_by(|a, b| a.sql.cmp(&b.sql));
    Ok(out)
}

/// Rows of `table` passing its own filters only (no propagation).
fn own_rows(model: &DaxModel, ctx: &FilterContext, table: &str) -> Vec<usize> {
    let Some(tbl) = model.get_table(table) else { return Vec::new() };
    let columns: Vec<(usize, &HashSet<ValueKey>)> = ctx
        .filters
        .get(table)
        .into_iter()
        .flatten()
        .filter_map(|(c, set)| tbl.get_col_idx(c).map(|i| (i, set)))
        .collect();
    let ranges: Vec<(usize, &(ValueKey, ValueKey))> = ctx
        .range_filters
        .get(table)
        .into_iter()
        .flatten()
        .filter_map(|(c, r)| tbl.get_col_idx(c).map(|i| (i, r)))
        .collect();
    (0..tbl.rows.len())
        .filter(|&r| {
            columns.iter().all(|(c, set)| set.contains(&tbl.rows[r][*c].value_key()))
                && ranges.iter().all(|(c, (lo, hi))| {
                    let k = tbl.rows[r][*c].value_key();
                    k != ValueKey::Blank && k >= *lo && k <= *hi
                })
        })
        .collect()
}

/// The conjuncts (none = every row) for the fact rows visible under `ctx`.
pub(super) fn condition(
    model: &DaxModel,
    dims: &DaxModel,
    source: &mut FactSource,
    ctx: &FilterContext,
) -> Result<Vec<Atom>, String> {
    if !ctx.tuple_filters.is_empty() || !ctx.rel_overrides.is_empty() || !ctx.rls_row_masks.is_empty() {
        return Err("filtro de tupla, USERELATIONSHIP/CROSSFILTER ou RLS no contexto".to_string());
    }
    let fact = source.table.clone();
    let mut parts = own_conditions(model, ctx, &fact, "b0")?;
    for i in 0..source.dims.len() {
        let dim = source.dims[i].clone();
        let tbl = dims
            .get_table(&dim.table)
            .ok_or_else(|| format!("dimensão '{}' não disponível", dim.table))?;
        let total = tbl.rows.len();
        let visible = dims.get_visible_row_indices(&dim.table, ctx);
        let filtered = ctx.filters.contains_key(&dim.table)
            || ctx.range_filters.contains_key(&dim.table)
            || visible.len() < total;
        if !filtered {
            continue;
        }
        let alias = format!("b{}", i + 1);
        let matched = if visible.len() == total {
            None
        } else if own_rows(dims, ctx, &dim.table) == visible {
            Some(own_conditions(dims, ctx, &dim.table, &alias)?)
        } else {
            // Restricted by propagation (snowflake, two-way side table):
            // list the surviving keys.
            let c = tbl.get_col_idx(&dim.pk).ok_or_else(|| "chave da dimensão não encontrada".to_string())?;
            let set: HashSet<ValueKey> = visible.iter().map(|&r| tbl.rows[r][c].value_key()).collect();
            Some(vec![Atom::set(&format!("{alias}.{}", quote_ident(&tbl.columns[c])), tbl.col_types[c], &set)])
        };
        // Orphan fact rows follow the dimension's blank member.
        let blank_visible = dims.blank_member_visible(&dim.table, ctx);
        let flag = format!("{alias}.__vbm");
        match (blank_visible, matched) {
            (true, None) => continue,
            (false, None) => parts.push(Atom::raw(format!("{flag} IS NOT NULL"))),
            (b, Some(m)) => parts.extend(m.into_iter().map(|a| a.guarded(&flag, b))),
        }
        source.used.insert(i);
    }
    Ok(parts)
}

pub(super) fn is_fact(class: &Class) -> bool {
    matches!(class, Class::Fact(_))
}
