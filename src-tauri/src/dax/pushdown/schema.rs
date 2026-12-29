// SPDX-License-Identifier: 0BSD
//! Model shape analysis: which tables can be a SQL `FROM` base, their direct
//! dimensions, and the "dimensions only" sub-model the engine itself is asked
//! about (so filter propagation stays the engine's, never re-derived here).

use super::super::{ColumnType, DaxModel, DaxTableData, ValueKey};
use std::collections::{HashMap, HashSet};

/// Largest table the engine may still aggregate row by row inside a pushdown
/// query (bidirectional/1:1 side tables), and largest disconnected table
/// copied into the sub-model.
pub(super) const SMALL_TABLE_ROWS: usize = 20_000;

#[derive(Debug, Clone)]
pub(super) struct Dim {
    pub table: String,
    pub fk: String,
    pub pk: String,
}

#[derive(Debug, Clone)]
pub(super) enum Class {
    /// Only ever the "many" side of single-direction relationships.
    Fact(Vec<Dim>),
    /// Is the "one" side of some relationship.
    Dimension,
    /// Bidirectional / 1:1 / shapes SQL can't mirror.
    Complex(String),
}

pub(super) fn lname(model: &DaxModel, table: &str) -> Result<String, String> {
    model
        .get_table(table)
        .map(|t| t.name.to_lowercase())
        .ok_or_else(|| format!("tabela '{}' não encontrada", table))
}

/// Active relationships the engine actually propagates: the first one per
/// table pair (same dedupe as `get_visible_row_indices`).
fn active_rels(model: &DaxModel) -> Vec<(usize, String, String)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, r) in model.relationships.iter().enumerate() {
        if !r.is_active {
            continue;
        }
        let (f, t) = (r.from_table.to_lowercase(), r.to_table.to_lowercase());
        let pair = if f <= t { (f.clone(), t.clone()) } else { (t.clone(), f.clone()) };
        if seen.insert(pair) {
            out.push((i, f, t));
        }
    }
    out
}

fn two_way(model: &DaxModel, i: usize) -> bool {
    let r = &model.relationships[i];
    r.cross_filter_direction.eq_ignore_ascii_case("both") || r.cardinality.eq_ignore_ascii_case("1:1")
}

/// True when a filter on `table` can bounce back into `table` itself.
pub(super) fn touches_two_way(model: &DaxModel, table: &str) -> bool {
    active_rels(model).iter().any(|(i, f, t)| (f == table || t == table) && two_way(model, *i))
}

fn col_type(tbl: &DaxTableData, col: &str) -> Option<ColumnType> {
    tbl.get_col_idx(col).map(|i| tbl.col_types[i])
}

pub(super) fn classify(model: &DaxModel, table: &str) -> Class {
    let mut dims = Vec::new();
    let mut is_dim = false;
    for (i, f, t) in active_rels(model) {
        if f != table && t != table {
            continue;
        }
        if two_way(model, i) {
            return Class::Complex(format!("tabela '{}' tem relacionamento bidirecional ou 1:1", table));
        }
        let swapped = model.relationship_from_is_one.get(i).copied().unwrap_or(false);
        let r = &model.relationships[i];
        if swapped {
            return Class::Complex(format!("relacionamento 1:N invertido envolvendo '{}'", table));
        }
        if t == table {
            is_dim = true;
            continue;
        }
        let (Some(fact), Some(dim)) = (model.get_table(table), model.get_table(&t)) else {
            return Class::Complex(format!("relacionamento de '{}' com tabela inexistente", table));
        };
        let (Some(a), Some(b)) = (col_type(fact, &r.from_column), col_type(dim, &r.to_column)) else {
            return Class::Complex(format!("relacionamento de '{}' com coluna inexistente", table));
        };
        if a != b {
            return Class::Complex(format!("chaves de tipos diferentes entre '{}' e '{}'", table, t));
        }
        dims.push(Dim { table: t.clone(), fk: r.from_column.clone(), pk: r.to_column.clone() });
    }
    if is_dim {
        Class::Dimension
    } else {
        Class::Fact(dims)
    }
}

/// A join on a repeated dimension key would fan the fact out.
pub(super) fn key_is_unique(model: &DaxModel, dim: &Dim) -> bool {
    let Some(tbl) = model.get_table(&dim.table) else { return false };
    let Some(c) = tbl.get_col_idx(&dim.pk) else { return false };
    let mut seen: HashSet<ValueKey> = HashSet::with_capacity(tbl.rows.len());
    tbl.rows.iter().all(|r| seen.insert(r[c].value_key()))
}

/// The model without its (big or related) fact tables: asking it for visible
/// dimension rows gives the engine's own propagation (snowflake, bidirectional
/// side tables...) without scanning a fact.
pub(super) fn dimension_model(model: &DaxModel) -> DaxModel {
    let rels = active_rels(model);
    let mut keep: HashSet<String> = HashSet::new();
    for (key, tbl) in &model.tables {
        let related = rels.iter().any(|(_, f, t)| f == key || t == key);
        let include = match classify(model, key) {
            Class::Fact(_) => !related && tbl.rows.len() <= SMALL_TABLE_ROWS,
            Class::Dimension | Class::Complex(_) => true,
        };
        if include {
            keep.insert(key.clone());
        }
    }
    let mut sub = DaxModel::new();
    for key in &keep {
        sub.tables.insert(key.clone(), model.tables[key].clone());
        if let Some(cache) = model.key_cache.get(key) {
            sub.key_cache.insert(key.clone(), cache.clone());
        }
    }
    for (i, r) in model.relationships.iter().enumerate() {
        if keep.contains(&r.from_table.to_lowercase()) && keep.contains(&r.to_table.to_lowercase()) {
            sub.relationships.push(r.clone());
            sub.relationship_from_is_one.push(model.relationship_from_is_one.get(i).copied().unwrap_or(false));
        }
    }
    sub
}

/// Physical DuckDB column types, so a column the model reinterprets (text
/// dates, numbers stored as text...) is refused instead of compared wrongly.
pub(super) fn physical_types(conn: &duckdb::Connection, table: &str) -> Result<HashMap<String, String>, String> {
    let sql = format!("DESCRIBE {}", super::super::duckdb_load::quote_ident(table));
    let mut stmt = conn.prepare(&sql).map_err(|e| format!("DESCRIBE falhou: {e}"))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| format!("DESCRIBE falhou: {e}"))?;
    let mut out = HashMap::new();
    for row in rows {
        let (name, ty) = row.map_err(|e| format!("DESCRIBE falhou: {e}"))?;
        out.insert(name.to_lowercase(), ty.to_uppercase());
    }
    Ok(out)
}

pub(super) fn physical_matches(model_type: ColumnType, physical: &str) -> bool {
    let numeric = ["INT", "DECIMAL", "DOUBLE", "FLOAT", "NUMERIC", "REAL"].iter().any(|k| physical.contains(k));
    match model_type {
        ColumnType::Text => physical.contains("VARCHAR"),
        ColumnType::Integer | ColumnType::Decimal | ColumnType::Currency => numeric,
        ColumnType::Boolean => physical.contains("BOOL"),
        ColumnType::Date => physical.contains("DATE") || physical.contains("TIMESTAMP"),
    }
}
