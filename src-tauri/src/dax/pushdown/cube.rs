// SPDX-License-Identifier: 0BSD
//! Runs the leaves of one query with **one `GROUP BY` per fact table**: the
//! statement groups the rows by what the leaf filters read (the key of a
//! column many filters test, or the boolean of a filter used a few times) and
//! the filtered aggregates are then added up in Rust over those groups. The
//! SQL grows with the number of distinct filters, not with cells x measures,
//! and the fact table is scanned once.
//!
//! `DISTINCTCOUNT` can't be added up from partial groups, so those leaves keep
//! one `FILTER (WHERE ...)` column each, in small batches.

use super::compile::{Agg, Compiler, Leaf};
use super::filters::Atom;
use super::keys;
use super::{group_key, group_key_sql, AxisSpec, Cells};
use crate::dax::ValueKey;
use duckdb::Connection;
use std::collections::{BTreeMap, HashMap};

/// Filtered columns per statement: DuckDB's memory grows much faster than
/// linearly with them.
const BATCH_COLUMNS: usize = 64;
/// Most `DISTINCTCOUNT` leaves one visual may carry.
const MAX_DISTINCT: usize = 512;
/// With more filters than this on one column, group by the column instead of
/// by one boolean per filter.
const MAX_BOOLEANS: usize = 4;

/// Partial aggregates of one leaf over the groups its filter keeps.
#[derive(Clone, Copy)]
struct Acc {
    rows: f64,
    count: f64,
    sum: f64,
    min: f64,
    max: f64,
}

const EMPTY: Acc = Acc { rows: 0.0, count: 0.0, sum: 0.0, min: f64::INFINITY, max: f64::NEG_INFINITY };

impl Acc {
    /// Same NULL rules as the SQL aggregate over the kept rows.
    fn value(&self, leaf: &Leaf) -> Option<f64> {
        let any = self.count > 0.0;
        let scaled = |v: f64, currency: bool| if currency { v / 10_000.0 } else { v };
        let v = match leaf.agg {
            Agg::Sum(cur) => any.then(|| scaled(self.sum, cur)),
            Agg::Avg(cur) => any.then(|| scaled(self.sum, cur) / self.count),
            Agg::Min(cur) => any.then(|| scaled(self.min, cur)),
            Agg::Max(cur) => any.then(|| scaled(self.max, cur)),
            Agg::CountValues => any.then_some(self.count),
            Agg::Count => (self.rows > 0.0).then_some(self.count),
            Agg::CountRows => (self.rows > 0.0).then_some(self.rows),
            Agg::Distinct => None,
        };
        v.filter(|v| !(leaf.zero_is_blank && *v == 0.0))
    }
}

pub(super) fn run_leaves(c: &Compiler<'_>, conn: &Connection, group: &[&AxisSpec]) -> Result<Cells, String> {
    let distinct = c.leaves.iter().filter(|l| l.agg == Agg::Distinct).count();
    if distinct > MAX_DISTINCT {
        return Err(format!("{distinct} contagens distintas filtradas (máximo {MAX_DISTINCT})"));
    }
    let mut by_table: BTreeMap<&str, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (i, leaf) in c.leaves.iter().enumerate() {
        let entry = by_table.entry(leaf.table.as_str()).or_default();
        if leaf.agg == Agg::Distinct {
            entry.1.push(i);
        } else {
            entry.0.push(i);
        }
    }
    let mut cells: Cells = HashMap::new();
    for (table, (additive, distinct)) in by_table {
        if !additive.is_empty() {
            cube(c, conn, group, table, &additive, &mut cells)?;
        }
        for batch in distinct.chunks(BATCH_COLUMNS) {
            filtered(c, conn, group, table, batch, &mut cells)?;
        }
    }
    Ok(cells)
}

fn position(list: &mut Vec<String>, s: &str) -> usize {
    list.iter().position(|x| x == s).unwrap_or_else(|| {
        list.push(s.to_string());
        list.len() - 1
    })
}

/// How one distinct filter is read back from a group row.
enum Read {
    /// Projected as its own boolean, at this group column.
    Bool(usize),
    /// Membership of the key at `col`; `unmatched` = (column, answer) for fact
    /// rows without a dimension row.
    Member { col: usize, atom: Atom, unmatched: Option<(usize, bool)> },
}

fn axis_select(
    c: &Compiler<'_>,
    source: &mut super::filters::FactSource,
    group: &[&AxisSpec],
) -> Result<Vec<String>, String> {
    group
        .iter()
        .enumerate()
        .map(|(i, axis)| {
            let (col, _) = source.column(c.model, &axis.table, &axis.column)?;
            Ok(format!("{} AS k{i}", group_key_sql(&col, axis)))
        })
        .collect()
}

fn read_axis_key(row: &duckdb::Row<'_>, group: &[&AxisSpec]) -> Result<Vec<ValueKey>, String> {
    group
        .iter()
        .enumerate()
        .map(|(i, axis)| group_key(row.get_ref(i).map_err(|e| e.to_string())?, axis))
        .collect()
}

fn cube(
    c: &Compiler<'_>,
    conn: &Connection,
    group: &[&AxisSpec],
    table: &str,
    leaves: &[usize],
    cells: &mut Cells,
) -> Result<(), String> {
    let mut source = c.sources[table].clone();
    let mut select = axis_select(c, &mut source, group)?;

    // Distinct filters, and which ones each leaf needs.
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut atoms: Vec<&Atom> = Vec::new();
    let needs: Vec<Vec<usize>> = leaves
        .iter()
        .map(|&i| {
            c.leaves[i]
                .cond
                .atoms
                .iter()
                .map(|a| {
                    *ids.entry(a.sql.as_str()).or_insert_with(|| {
                        atoms.push(a);
                        atoms.len() - 1
                    })
                })
                .collect()
        })
        .collect();
    let mut per_column: HashMap<&str, usize> = HashMap::new();
    for a in &atoms {
        if let Some(m) = &a.member {
            *per_column.entry(m.expr.as_str()).or_default() += 1;
        }
    }
    // Group columns after the axis keys.
    let mut grouped: Vec<String> = Vec::new();
    let reads: Vec<Read> = atoms
        .iter()
        .map(|a| match &a.member {
            Some(m) if per_column[m.expr.as_str()] > MAX_BOOLEANS => Read::Member {
                col: position(&mut grouped, &m.expr),
                atom: (*a).clone(),
                unmatched: a
                    .unmatched
                    .as_ref()
                    .map(|(flag, keep)| (position(&mut grouped, &format!("{flag} IS NULL")), *keep)),
            },
            _ => Read::Bool(position(&mut grouped, &a.sql)),
        })
        .collect();
    select.extend(grouped.iter().enumerate().map(|(i, g)| format!("({g}) AS g{i}")));

    // Row values, projected once; only the partial aggregates someone reads.
    let mut values: Vec<String> = Vec::new();
    let value_of: Vec<Option<usize>> =
        leaves.iter().map(|&i| c.leaves[i].value.as_deref().map(|v| position(&mut values, v))).collect();
    let mut aggs = vec!["CAST(COUNT(*) AS DOUBLE)".to_string()];
    // Result column of (count, sum, min, max) per value.
    let mut columns: Vec<[Option<usize>; 4]> = vec![[None; 4]; values.len()];
    for (n, &i) in leaves.iter().enumerate() {
        let Some(v) = value_of[n] else { continue };
        let (slot, sql) = match c.leaves[i].agg {
            // Currency rows are scaled integers: the integer sum is exact.
            Agg::Sum(true) | Agg::Avg(true) => (1, format!("CAST(SUM(v{v}) AS DOUBLE)")),
            Agg::Sum(false) | Agg::Avg(false) => (1, format!("SUM(CAST(v{v} AS DOUBLE))")),
            Agg::Min(_) => (2, format!("CAST(MIN(v{v}) AS DOUBLE)")),
            Agg::Max(_) => (3, format!("CAST(MAX(v{v}) AS DOUBLE)")),
            _ => (0, String::new()),
        };
        if columns[v][0].is_none() {
            columns[v][0] = Some(aggs.len());
            aggs.push(format!("CAST(COUNT(v{v}) AS DOUBLE)"));
        }
        if slot > 0 && columns[v][slot].is_none() {
            columns[v][slot] = Some(aggs.len());
            aggs.push(sql);
        }
    }
    select.extend(values.iter().enumerate().map(|(i, v)| format!("{v} AS v{i}")));
    if select.is_empty() {
        select.push("1 AS one".to_string());
    }

    let keys: Vec<String> = (0..group.len())
        .map(|i| format!("k{i}"))
        .chain((0..grouped.len()).map(|i| format!("g{i}")))
        .collect();
    let first_agg = keys.len();
    let mut sql = format!(
        "WITH s AS (SELECT {} FROM {}) SELECT {} FROM s",
        select.join(", "),
        source.sql_from(c.model)?,
        keys.iter().cloned().chain(aggs).collect::<Vec<_>>().join(", ")
    );
    if !keys.is_empty() {
        sql.push_str(&format!(" GROUP BY {}", keys.join(", ")));
    }

    let mut stmt = conn.prepare(&sql).map_err(|e| format!("erro ao preparar pushdown: {e}"))?;
    let mut rows = stmt.query([]).map_err(|e| format!("erro ao executar pushdown: {e}"))?;
    let mut totals: HashMap<Vec<ValueKey>, Vec<Acc>> = HashMap::new();
    let mut truth = vec![false; atoms.len()];
    let mut decoded: Vec<Option<ValueKey>> = vec![None; grouped.len()];
    let read_err = |e: duckdb::Error| format!("erro lendo valor do pushdown: {e}");
    while let Some(row) = rows.next().map_err(|e| format!("erro ao iterar pushdown: {e}"))? {
        let key = read_axis_key(row, group)?;
        let flag = |col: usize| -> Result<bool, String> {
            Ok(row.get::<_, Option<bool>>(group.len() + col).map_err(read_err)? == Some(true))
        };
        decoded.iter_mut().for_each(|d| *d = None);
        for (t, read) in truth.iter_mut().zip(&reads) {
            *t = match read {
                Read::Bool(col) => flag(*col)?,
                Read::Member { col, atom, unmatched } => {
                    let member = atom.member.as_ref().ok_or_else(|| "filtro sem coluna".to_string())?;
                    match unmatched {
                        Some((u, keep)) if flag(*u)? => *keep,
                        _ => {
                            if decoded[*col].is_none() {
                                let raw = row.get_ref(group.len() + col).map_err(|e| e.to_string())?;
                                decoded[*col] = Some(keys::decode(raw, member.ct)?);
                            }
                            decoded[*col].as_ref().is_some_and(|k| member.keys.contains(k))
                        }
                    }
                }
            };
        }
        let number = |col: usize| row.get::<_, Option<f64>>(first_agg + col).map_err(read_err);
        let mut partial = Vec::with_capacity(values.len());
        for slots in &columns {
            let get = |slot: usize| slots[slot].map_or(Ok(None), number);
            partial.push((get(0)?, get(1)?, get(2)?, get(3)?));
        }
        let count_rows = number(0)?.unwrap_or(0.0);
        let accs = totals.entry(key).or_insert_with(|| vec![EMPTY; leaves.len()]);
        for ((acc, need), value) in accs.iter_mut().zip(&needs).zip(&value_of) {
            if !need.iter().all(|&a| truth[a]) {
                continue;
            }
            acc.rows += count_rows;
            let Some(v) = value else { continue };
            let (count, sum, min, max) = partial[*v];
            acc.count += count.unwrap_or(0.0);
            acc.sum += sum.unwrap_or(0.0);
            acc.min = min.map_or(acc.min, |m| acc.min.min(m));
            acc.max = max.map_or(acc.max, |m| acc.max.max(m));
        }
    }
    for (key, accs) in totals {
        let entry = cells.entry(key).or_default();
        for (acc, &i) in accs.iter().zip(leaves) {
            entry.insert(i, c.leaves[i].out.value(acc.value(&c.leaves[i])));
        }
    }
    Ok(())
}

/// `DISTINCTCOUNT` leaves: one filtered aggregate column each.
fn filtered(
    c: &Compiler<'_>,
    conn: &Connection,
    group: &[&AxisSpec],
    table: &str,
    leaves: &[usize],
    cells: &mut Cells,
) -> Result<(), String> {
    let mut source = c.sources[table].clone();
    let mut select = axis_select(c, &mut source, group)?;
    let mut values: Vec<String> = Vec::new();
    let mut conds: Vec<String> = Vec::new();
    let mut aggs = Vec::with_capacity(leaves.len());
    for &i in leaves {
        let leaf = &c.leaves[i];
        let v = position(&mut values, leaf.value.as_deref().unwrap_or("NULL"));
        let f = if leaf.cond.sql.is_empty() {
            String::new()
        } else {
            format!(" FILTER (WHERE c{})", position(&mut conds, &leaf.cond.sql))
        };
        let body = format!(
            "CASE WHEN COUNT(*){f} = 0 THEN NULL ELSE COUNT(DISTINCT v{v}){f} + \
             MAX(CASE WHEN v{v} IS NULL THEN 1 ELSE 0 END){f} END"
        );
        let body = if leaf.zero_is_blank { format!("NULLIF({body}, 0)") } else { body };
        aggs.push(format!("CAST({body} AS DOUBLE)"));
    }
    select.extend(values.iter().enumerate().map(|(i, v)| format!("{v} AS v{i}")));
    select.extend(conds.iter().enumerate().map(|(i, v)| format!("({v}) AS c{i}")));
    let keys: Vec<String> = (0..group.len()).map(|i| format!("k{i}")).collect();
    let mut sql = format!(
        "WITH s AS (SELECT {} FROM {}) SELECT {} FROM s",
        select.join(", "),
        source.sql_from(c.model)?,
        keys.iter().cloned().chain(aggs).collect::<Vec<_>>().join(", ")
    );
    if !keys.is_empty() {
        sql.push_str(&format!(" GROUP BY {}", keys.join(", ")));
    }
    let mut stmt = conn.prepare(&sql).map_err(|e| format!("erro ao preparar pushdown: {e}"))?;
    let mut rows = stmt.query([]).map_err(|e| format!("erro ao executar pushdown: {e}"))?;
    while let Some(row) = rows.next().map_err(|e| format!("erro ao iterar pushdown: {e}"))? {
        let entry = cells.entry(read_axis_key(row, group)?).or_default();
        for (n, &i) in leaves.iter().enumerate() {
            let v: Option<f64> =
                row.get(group.len() + n).map_err(|e| format!("erro lendo valor do pushdown: {e}"))?;
            entry.insert(i, c.leaves[i].out.value(v));
        }
    }
    Ok(())
}
