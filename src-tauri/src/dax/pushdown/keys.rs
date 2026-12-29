// SPDX-License-Identifier: 0BSD
//! SQL twin of `DaxValue::value_key()`: an expression whose result identifies
//! a cell exactly like the engine's filter and grouping keys do, plus the
//! matching literals.

use super::super::{ColumnType, ValueKey};

/// Days from 1899-12-30 to 1970-01-01, in seconds.
const EPOCH_SHIFT_SECONDS: i64 = 25_569 * 86_400;
const WHITESPACE: &str = "E' \\t\\r\\n'";

pub(super) fn key_sql(col: &str, ct: ColumnType) -> String {
    match ct {
        ColumnType::Text => format!("NULLIF(LOWER(TRIM(CAST({col} AS VARCHAR), {WHITESPACE})), '')"),
        ColumnType::Integer | ColumnType::Decimal => {
            format!("CAST(ROUND(CAST({col} AS DOUBLE) * 1000000) AS BIGINT)")
        }
        ColumnType::Currency => format!("(CAST(ROUND(CAST({col} AS DOUBLE) * 10000) AS BIGINT) * 100)"),
        ColumnType::Boolean => format!("CAST({col} AS BOOLEAN)"),
        ColumnType::Date => {
            format!("(CAST(ROUND(EPOCH(CAST({col} AS TIMESTAMP))) AS BIGINT) + {EPOCH_SHIFT_SECONDS})")
        }
    }
}

pub(super) fn quote_text(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// `None` when a key of this kind can never equal a cell of that column type.
fn literal(k: &ValueKey, ct: ColumnType) -> Option<String> {
    match (k, ct) {
        (ValueKey::Text(s), ColumnType::Text) => Some(quote_text(s)),
        (ValueKey::Num(n), ColumnType::Integer | ColumnType::Decimal | ColumnType::Currency) => Some(n.to_string()),
        (ValueKey::Date(n), ColumnType::Date) => Some(n.to_string()),
        (ValueKey::Bool(b), ColumnType::Boolean) => Some(if *b { "TRUE" } else { "FALSE" }.to_string()),
        _ => None,
    }
}

/// Always TRUE/FALSE (never NULL): the cell's key is in `keys`.
pub(super) fn in_set_sql<'a>(col: &str, ct: ColumnType, keys: impl Iterator<Item = &'a ValueKey>) -> String {
    let expr = key_sql(col, ct);
    let mut blank = false;
    let mut lits: Vec<String> = Vec::new();
    for k in keys {
        if *k == ValueKey::Blank {
            blank = true;
        } else if let Some(l) = literal(k, ct) {
            lits.push(l);
        }
    }
    lits.sort_unstable();
    let list = (!lits.is_empty()).then(|| format!("COALESCE({expr} IN ({}), FALSE)", lits.join(",")));
    match (list, blank) {
        (Some(l), true) => format!("({l} OR {expr} IS NULL)"),
        (Some(l), false) => l,
        (None, true) => format!("({expr} IS NULL)"),
        (None, false) => "FALSE".to_string(),
    }
}

pub(super) fn range_sql(col: &str, ct: ColumnType, lo: &ValueKey, hi: &ValueKey) -> Result<String, String> {
    let (Some(a), Some(b)) = (literal(lo, ct), literal(hi, ct)) else {
        return Err("filtro 'entre' com limites de tipo diferente do da coluna".to_string());
    };
    Ok(format!("COALESCE({} BETWEEN {a} AND {b}, FALSE)", key_sql(col, ct)))
}

/// Reads back a `key_sql` value.
pub(super) fn decode(v: duckdb::types::ValueRef<'_>, ct: ColumnType) -> Result<ValueKey, String> {
    use duckdb::types::ValueRef as V;
    let int = |n: i64| match ct {
        ColumnType::Date => ValueKey::Date(n),
        _ => ValueKey::Num(n),
    };
    Ok(match v {
        V::Null => ValueKey::Blank,
        V::Boolean(b) => ValueKey::Bool(b),
        V::Text(t) => ValueKey::Text(String::from_utf8_lossy(t).into_owned()),
        V::BigInt(n) => int(n),
        V::Int(n) => int(n as i64),
        V::HugeInt(n) => int(i64::try_from(n).map_err(|_| "chave numérica fora do intervalo".to_string())?),
        other => return Err(format!("tipo de chave inesperado no pushdown: {:?}", other.data_type())),
    })
}
