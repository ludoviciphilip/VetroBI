pub mod ast;
pub mod calculated;
pub mod duckdb_load;
pub mod evaluator;
pub mod functions;
pub mod lexer;
pub mod parser;
pub mod pushdown;
pub mod query_planner;
/// v0.11 Frente I: N níveis nas COLUNAS da matriz (gancho mínimo em
/// `query_planner.rs`; toda a lógica — árvore, subtotal por nível e a
/// interseção linha×coluna — mora aqui).
pub mod matrix_columns;
pub mod query_view;
pub mod uniqueness;
pub mod udf;
pub mod visual_calcs;
#[cfg(test)]
mod tests_duckdb_sync;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// Declared or inferred storage type for a model column. Drives how raw JSON
/// cell values are parsed into typed `DaxValue`s at sync time, and how
/// `NativeFilterInput` values (slicers/visual filters) are interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Text,
    Integer,
    Decimal,
    Currency,
    Date,
    Boolean,
}

impl ColumnType {
    pub fn from_str_opt(s: Option<&str>) -> Option<ColumnType> {
        match s?.trim().to_lowercase().as_str() {
            "text" => Some(ColumnType::Text),
            "number" => Some(ColumnType::Decimal), // refined to Integer/Decimal by content below
            "currency" => Some(ColumnType::Currency),
            "percentage" => Some(ColumnType::Decimal),
            "date" => Some(ColumnType::Date),
            "boolean" => Some(ColumnType::Boolean),
            _ => None,
        }
    }
}

/// A hashable, typed representation of a `DaxValue` used as a filter-set
/// member. Replaces the old `String`-keyed `canonical_key()` inside
/// `FilterContext` so that comparisons never allocate and so that values of
/// different underlying JSON shape (e.g. text "2024" vs number 2024) don't
/// collide unless DAX itself would consider them equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ValueKey {
    Blank,
    Bool(bool),
    /// Normalized numeric value (micros) so Integer/Decimal/Currency/Boolean
    /// values that are numerically equal share one key.
    Num(i64),
    /// DAX serial date*86400 (seconds since 1899-12-30), so a date column
    /// filtered by an ISO string matches a `DateTime` cell and vice versa.
    Date(i64),
    Text(String),
}

pub fn build_filter_context(filters: &[NativeFilterInput], model: &DaxModel) -> FilterContext {
    let mut ctx = FilterContext::default();
    for f in filters {
        let col_type = model
            .get_table(&f.table_id)
            .and_then(|t| t.get_col_idx(&f.column).map(|i| (t, i)))
            .and_then(|(t, i)| t.col_types.get(i).copied());
        // v0.11 Frente H (item h): `between` (range slicers, relative-date
        // windows) needs a [lo, hi] *range* test, not an IN-list of exactly
        // the two endpoints — see `FilterContext::range_filters`.
        if f.operator.as_deref() == Some("between") && f.values.len() >= 2 {
            let a = DaxValue::from_json_as(&f.values[0], col_type).value_key();
            let b = DaxValue::from_json_as(&f.values[1], col_type).value_key();
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            ctx.set_range_filter(&f.table_id, &f.column, lo, hi);
            continue;
        }
        let allowed: HashSet<ValueKey> = f
            .values
            .iter()
            .map(|v| DaxValue::from_json_as(v, col_type).value_key())
            .collect();
        if !allowed.is_empty() {
            ctx.set_column_filter(&f.table_id, &f.column, allowed);
        }
    }
    // v0.12 Frente A2 (RLS): union (OR) every active role's `tablePermission`
    // predicate per table, evaluated once per row here (not removable by
    // ALL/REMOVEFILTERS/ALLSELECTED later — those only touch `ctx.filters`,
    // never `rls_row_masks` — mirroring how real RLS can't be bypassed by DAX).
    if !model.active_roles.is_empty() && !model.roles.is_empty() {
        ctx.rls_row_masks = build_rls_row_masks(model);
    }
    // §2.3/§3: ALLSELECTED restores this query's starting ("visual") filter
    // state, not the model's unfiltered state (that's ALL/REMOVEFILTERS).
    // Captured once here, before any CALCULATE runs, and carried forward
    // unchanged through every nested CALCULATE/context transition.
    ctx.shadow = Some(Arc::new(ctx.clone()));
    ctx
}

/// Builds `FilterContext::rls_row_masks` from every active role's
/// `tablePermission` (union/OR per table), evaluating the boolean DAX
/// expression once per row (row context only, no outer filters — RLS
/// predicates are plain per-row expressions, not CALCULATE chains). A
/// predicate that fails to parse/evaluate fails CLOSED (the row is hidden,
/// never silently exposed) and is reported on stderr.
fn build_rls_row_masks(model: &DaxModel) -> HashMap<String, Arc<Vec<bool>>> {
    use crate::dax::evaluator::{evaluate_ast, RowContext};
    use crate::dax::parser::parse_dax;

    // table_lower -> Vec<filter_expression> contributed by active roles.
    let mut by_table: HashMap<String, Vec<String>> = HashMap::new();
    let active: HashSet<String> = model.active_roles.iter().map(|r| r.to_lowercase()).collect();
    for role in &model.roles {
        if !active.contains(&role.name.to_lowercase()) {
            continue;
        }
        for perm in &role.table_permissions {
            by_table
                .entry(perm.table.to_lowercase())
                .or_default()
                .push(perm.filter_expression.clone());
        }
    }

    let empty_ctx = FilterContext::default();
    let mut out = HashMap::new();
    for (tkey, exprs) in by_table {
        let Some(tbl) = model.tables.get(&tkey) else { continue };
        let mut mask = vec![false; tbl.rows.len()];
        for expr_src in &exprs {
            let parsed = match parse_dax(expr_src) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!(
                        "aviso RLS: expressão de tablePermission inválida em '{}': {} ({})",
                        tkey, e, expr_src
                    );
                    continue;
                }
            };
            for (row_idx, visible_flag) in mask.iter_mut().enumerate().take(tbl.rows.len()) {
                if *visible_flag {
                    continue; // already visible via another role (OR)
                }
                let row_stack = [RowContext { table: tbl, row_idx }];
                let visible = evaluate_ast(&parsed, model, &empty_ctx, &row_stack, &HashMap::new())
                    .map(|v| v.as_bool())
                    .unwrap_or(false);
                if visible {
                    *visible_flag = true;
                }
            }
        }
        out.insert(tkey, Arc::new(mask));
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NativeFilterInput {
    pub table_id: String,
    pub column: String,
    pub values: Vec<JsonValue>,
    /// v0.11 Frente H (item h): `"in"`/`None` = value-list membership (today's
    /// only behavior); `"between"` = an inclusive range over `values[0]`..`values[1]`
    /// (segmentador "Entre" and relative-date windows, which used to be
    /// flattened into a 2-value IN list in `VisualCard.tsx`, losing the
    /// operator — see `FilterContext::range_filters`).
    #[serde(default)]
    pub operator: Option<String>,
}

/// DAX engine 2.0 typed value. Storage stays row-based (`Vec<Vec<DaxValue>>`)
/// for now; only the value representation changes (see docs/RUST_ENGINE_2.md
/// §2.1). `DateTime` stores a DAX/Excel serial number: whole days since
/// 1899-12-30, fractional part = time of day.
#[derive(Debug, Clone, PartialEq)]
pub enum DaxValue {
    Blank,
    Boolean(bool),
    Integer(i64),
    Decimal(f64),
    /// Scaled by 10_000 (4 decimal places), DAX's native currency precision.
    Currency(i64),
    DateTime(f64),
    Text(String),
}

/// Relative "width" of a numeric kind used to decide the result type of an
/// arithmetic operation between two `DaxValue`s (DAX promotion rules).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum NumKind {
    Integer,
    Decimal,
    Currency,
}

impl DaxValue {
    /// Smart numeric constructor: integral finite values become `Integer`,
    /// everything else (fractional, NaN, Infinity) becomes `Decimal`. Used by
    /// scalar functions that don't have a stronger type opinion (ROUND, ABS,
    /// literals, ...).
    pub fn number_smart(n: f64) -> DaxValue {
        if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
            DaxValue::Integer(n as i64)
        } else {
            DaxValue::Decimal(n)
        }
    }

    pub fn is_blank(&self) -> bool {
        matches!(self, DaxValue::Blank)
    }

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            DaxValue::Integer(_) | DaxValue::Decimal(_) | DaxValue::Currency(_) | DaxValue::Boolean(_) | DaxValue::Blank
        )
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            DaxValue::Blank => Some(0.0),
            DaxValue::Integer(n) => Some(*n as f64),
            DaxValue::Decimal(n) => Some(*n),
            DaxValue::Currency(c) => Some(*c as f64 / 10_000.0),
            DaxValue::DateTime(s) => Some(*s),
            DaxValue::Boolean(b) => Some(if *b { 1.0 } else { 0.0 }),
            DaxValue::Text(s) => s.trim().replace(',', ".").parse::<f64>().ok(),
        }
    }

    /// Date value (DAX serial, days since 1899-12-30) for either a native
    /// `DateTime` or a `Text` cell holding an ISO date/datetime string. Lets
    /// date arithmetic work uniformly whether a column was synced with an
    /// explicit `date` type or still holds legacy ISO text.
    pub fn as_date_serial(&self) -> Option<f64> {
        match self {
            DaxValue::DateTime(s) => Some(*s),
            DaxValue::Text(s) => functions::parse_iso_to_serial(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            DaxValue::Blank => false,
            DaxValue::Boolean(b) => *b,
            DaxValue::Integer(n) => *n != 0,
            DaxValue::Decimal(n) => *n != 0.0,
            DaxValue::Currency(c) => *c != 0,
            DaxValue::DateTime(s) => *s != 0.0,
            DaxValue::Text(s) => {
                let l = s.trim().to_lowercase();
                !l.is_empty() && l != "false" && l != "0" && l != "não" && l != "nao"
            }
        }
    }

    pub fn as_display_string(&self) -> String {
        match self {
            DaxValue::Blank => String::new(),
            DaxValue::Integer(n) => n.to_string(),
            DaxValue::Decimal(n) => {
                if (n.fract()).abs() < 1e-12 && n.is_finite() {
                    format!("{}", *n as i64)
                } else {
                    n.to_string()
                }
            }
            DaxValue::Currency(c) => {
                let v = *c as f64 / 10_000.0;
                if (v.fract()).abs() < 1e-12 {
                    format!("{}", v as i64)
                } else {
                    format!("{:.4}", v).trim_end_matches('0').trim_end_matches('.').to_string()
                }
            }
            DaxValue::DateTime(s) => functions::serial_to_iso(*s),
            DaxValue::Text(s) => s.clone(),
            DaxValue::Boolean(b) => b.to_string(),
        }
    }

    /// String-keyed dedup key (BTreeMap/HashSet grouping, LOOKUPVALUE,
    /// SUMMARIZE row identity, ...). Not used for `FilterContext` membership
    /// anymore (see `value_key`), kept for all the places that merely need a
    /// stable, order-friendly identity string for a cell.
    pub fn canonical_key(&self) -> String {
        match self {
            DaxValue::Blank => "__BLANK__".to_string(),
            DaxValue::Integer(n) => format!("n:{}", n),
            DaxValue::Decimal(n) => {
                if (n.fract()).abs() < 1e-9 {
                    format!("n:{}", n.round() as i64)
                } else {
                    format!("n:{:.6}", n)
                }
            }
            DaxValue::Currency(c) => {
                let v = *c as f64 / 10_000.0;
                if (v.fract()).abs() < 1e-9 {
                    format!("n:{}", v.round() as i64)
                } else {
                    format!("n:{:.6}", v)
                }
            }
            DaxValue::DateTime(s) => format!("t:{}", functions::serial_to_iso(*s).get(..10).unwrap_or("")),
            DaxValue::Boolean(b) => format!("b:{}", b),
            DaxValue::Text(s) => {
                let t = s.trim();
                if let Ok(n) = t.parse::<f64>() {
                    if n.is_finite() {
                        return DaxValue::number_smart(n).canonical_key();
                    }
                }
                if t.is_ascii()
                    && t.len() >= 19
                    && (t.as_bytes()[10] == b'T' || t.as_bytes()[10] == b' ')
                    && t[11..].starts_with("00:00:00")
                {
                    let date_part = &t[..10];
                    if date_part.bytes().enumerate().all(|(i, b)| {
                        if i == 4 || i == 7 {
                            b == b'-'
                        } else {
                            b.is_ascii_digit()
                        }
                    }) {
                        return format!("t:{}", date_part);
                    }
                }
                format!("t:{}", t.to_lowercase())
            }
        }
    }

    /// Typed, hashable filter-set key. Numeric kinds (Integer/Decimal/
    /// Currency/Boolean) normalize to the same `Num` bucket so `2024` and
    /// `2024.0` and a `$2024.00` currency all match one slicer selection.
    /// Dates normalize to `Date` regardless of whether the cell is a native
    /// `DateTime` or legacy ISO `Text`. A `Text` cell that doesn't parse as a
    /// number or a date becomes a lowercase `Text` key.
    pub fn value_key(&self) -> ValueKey {
        match self {
            DaxValue::Blank => ValueKey::Blank,
            DaxValue::Boolean(b) => ValueKey::Bool(*b),
            DaxValue::Integer(n) => ValueKey::Num(n.saturating_mul(1_000_000)),
            DaxValue::Decimal(n) => ValueKey::Num((n * 1_000_000.0).round() as i64),
            DaxValue::Currency(c) => ValueKey::Num(((*c as f64 / 10_000.0) * 1_000_000.0).round() as i64),
            DaxValue::DateTime(s) => ValueKey::Date((*s * 86_400.0).round() as i64),
            // Estrito: texto só casa com texto (comparação sem diferenciar
            // maiúsculas, como no DAX). A conversão de valores vindos do JSON
            // (slicers, filtros de visual) é feita pelo tipo da coluna em
            // `build_filter_context`, não adivinhando aqui.
            DaxValue::Text(s) => {
                let t = s.trim();
                if t.is_empty() {
                    ValueKey::Blank
                } else {
                    ValueKey::Text(t.to_lowercase())
                }
            }
        }
    }

    fn num_kind(&self) -> NumKind {
        match self {
            DaxValue::Currency(_) => NumKind::Currency,
            DaxValue::Decimal(_) | DaxValue::DateTime(_) => NumKind::Decimal,
            DaxValue::Integer(_) | DaxValue::Boolean(_) | DaxValue::Blank => NumKind::Integer,
            DaxValue::Text(s) => match s.trim().replace(',', ".").parse::<f64>() {
                Ok(n) if n.fract() == 0.0 && n.is_finite() => NumKind::Integer,
                _ => NumKind::Decimal,
            },
        }
    }

    fn currency_scaled(&self) -> i64 {
        match self {
            DaxValue::Currency(c) => *c,
            DaxValue::Integer(n) => n.saturating_mul(10_000),
            _ => (self.as_f64().unwrap_or(0.0) * 10_000.0).round() as i64,
        }
    }

    /// `+` with DAX type promotion: Integer+Integer stays Integer, anything
    /// touching Currency stays Currency (exact when both sides are already
    /// Currency/Integer), anything touching Decimal (or non-integral Text)
    /// promotes to Decimal. BLANK coerces to 0 when paired with a non-blank
    /// value, and BLANK + BLANK = BLANK.
    pub fn dax_add(&self, other: &DaxValue) -> DaxValue {
        if self.is_blank() && other.is_blank() {
            return DaxValue::Blank;
        }
        match self.num_kind().max(other.num_kind()) {
            NumKind::Currency => DaxValue::Currency(self.currency_scaled() + other.currency_scaled()),
            NumKind::Decimal => DaxValue::Decimal(self.as_f64().unwrap_or(0.0) + other.as_f64().unwrap_or(0.0)),
            NumKind::Integer => DaxValue::Integer(self.as_f64().unwrap_or(0.0).round() as i64 + other.as_f64().unwrap_or(0.0).round() as i64),
        }
    }

    pub fn dax_sub(&self, other: &DaxValue) -> DaxValue {
        if self.is_blank() && other.is_blank() {
            return DaxValue::Blank;
        }
        match self.num_kind().max(other.num_kind()) {
            NumKind::Currency => DaxValue::Currency(self.currency_scaled() - other.currency_scaled()),
            NumKind::Decimal => DaxValue::Decimal(self.as_f64().unwrap_or(0.0) - other.as_f64().unwrap_or(0.0)),
            NumKind::Integer => DaxValue::Integer(self.as_f64().unwrap_or(0.0).round() as i64 - other.as_f64().unwrap_or(0.0).round() as i64),
        }
    }

    /// `*` with promotion: Currency*Integer (either order) stays Currency.
    pub fn dax_mul(&self, other: &DaxValue) -> DaxValue {
        match self.num_kind().max(other.num_kind()) {
            NumKind::Currency => {
                let a = self.as_f64().unwrap_or(0.0);
                let b = other.as_f64().unwrap_or(0.0);
                DaxValue::Currency((a * b * 10_000.0).round() as i64)
            }
            NumKind::Decimal => DaxValue::Decimal(self.as_f64().unwrap_or(0.0) * other.as_f64().unwrap_or(0.0)),
            NumKind::Integer => DaxValue::Integer(self.as_f64().unwrap_or(0.0).round() as i64 * other.as_f64().unwrap_or(0.0).round() as i64),
        }
    }

    /// Raw `/` (IEEE754 semantics, can yield Infinity/NaN; `DIVIDE()` handles
    /// the safe BLANK/alternate-result case). Division always yields a
    /// `Decimal` per DAX type rules, even Currency/Currency.
    pub fn dax_div(&self, other: &DaxValue) -> DaxValue {
        DaxValue::Decimal(self.as_f64().unwrap_or(0.0) / other.as_f64().unwrap_or(0.0))
    }

    /// Unary minus, preserving the operand's numeric kind.
    pub fn dax_neg(&self) -> DaxValue {
        match self {
            DaxValue::Integer(n) => DaxValue::Integer(-n),
            DaxValue::Decimal(n) => DaxValue::Decimal(-n),
            DaxValue::Currency(c) => DaxValue::Currency(-c),
            DaxValue::Blank => DaxValue::Blank,
            other => DaxValue::number_smart(-(other.as_f64().unwrap_or(0.0))),
        }
    }

    /// DAX loose equality (`=`): BLANK coerces per operand type (BLANK=0 is
    /// TRUE, BLANK="" is TRUE), numeric kinds compare by value regardless of
    /// representation, Text compares case/trim-insensitively, and a numeric
    /// Text still matches its numeric counterpart ("1" = 1).
    pub fn dax_equals(&self, other: &DaxValue) -> bool {
        match (self, other) {
            (DaxValue::Blank, DaxValue::Blank) => true,
            (DaxValue::Blank, DaxValue::Text(s)) | (DaxValue::Text(s), DaxValue::Blank) => s.trim().is_empty(),
            (DaxValue::Blank, other) | (other, DaxValue::Blank) if other.is_numeric() => {
                other.as_f64().unwrap_or(0.0) == 0.0
            }
            (DaxValue::Boolean(a), DaxValue::Boolean(b)) => a == b,
            (DaxValue::Text(a), DaxValue::Text(b)) => a.trim().eq_ignore_ascii_case(b.trim()),
            _ if self.is_numeric() && other.is_numeric() => {
                (self.as_f64().unwrap_or(0.0) - other.as_f64().unwrap_or(0.0)).abs() < 1e-9
            }
            (DaxValue::DateTime(_), _) | (_, DaxValue::DateTime(_)) => {
                match (self.as_date_serial(), other.as_date_serial()) {
                    (Some(a), Some(b)) => (a - b).abs() < 1e-9,
                    _ => self.canonical_key() == other.canonical_key(),
                }
            }
            _ => self.canonical_key() == other.canonical_key(),
        }
    }

    pub fn strict_equals(&self, other: &DaxValue) -> bool {
        match (self, other) {
            (DaxValue::Blank, DaxValue::Blank) => true,
            (DaxValue::Blank, _) | (_, DaxValue::Blank) => false,
            _ => self.dax_equals(other),
        }
    }

    pub fn to_json(&self) -> JsonValue {
        match self {
            DaxValue::Blank => JsonValue::Null,
            DaxValue::Integer(n) => JsonValue::Number((*n).into()),
            DaxValue::Decimal(n) => serde_json::Number::from_f64(*n)
                .map(JsonValue::Number)
                .unwrap_or(JsonValue::Null),
            DaxValue::Currency(c) => serde_json::Number::from_f64(*c as f64 / 10_000.0)
                .map(JsonValue::Number)
                .unwrap_or(JsonValue::Null),
            DaxValue::DateTime(s) => {
                if s.is_finite() {
                    JsonValue::String(functions::serial_to_iso(*s))
                } else {
                    JsonValue::Null
                }
            }
            DaxValue::Text(s) => JsonValue::String(s.clone()),
            DaxValue::Boolean(b) => JsonValue::Bool(*b),
        }
    }

    /// Untyped JSON -> DaxValue, with best-effort inference when no column
    /// type is known: integral numbers become `Integer`, fractional numbers
    /// `Decimal`, and strings shaped like `YYYY-MM-DD` or
    /// `YYYY-MM-DDT00:00:00` become `DateTime`. Everything else stays `Text`.
    pub fn from_json(v: &JsonValue) -> Self {
        Self::from_json_as(v, None)
    }

    /// JSON -> DaxValue honoring an explicit (or inferred) column type. When
    /// `col_type` is `None`, falls back to the same inference `from_json`
    /// uses.
    pub fn from_json_as(v: &JsonValue, col_type: Option<ColumnType>) -> Self {
        match v {
            JsonValue::Null => DaxValue::Blank,
            JsonValue::Bool(b) => DaxValue::Boolean(*b),
            JsonValue::Number(n) => {
                let f = n.as_f64().unwrap_or(0.0);
                match col_type {
                    Some(ColumnType::Currency) => DaxValue::Currency((f * 10_000.0).round() as i64),
                    Some(ColumnType::Date) => DaxValue::DateTime(f),
                    Some(ColumnType::Decimal) => DaxValue::Decimal(f),
                    Some(ColumnType::Boolean) => DaxValue::Boolean(f != 0.0),
                    Some(ColumnType::Text) => DaxValue::Text(n.to_string()),
                    Some(ColumnType::Integer) | None => DaxValue::number_smart(f),
                }
            }
            JsonValue::String(s) => {
                if s.is_empty() {
                    return DaxValue::Blank;
                }
                match col_type {
                    Some(ColumnType::Date) => functions::parse_iso_to_serial(s)
                        .map(DaxValue::DateTime)
                        .unwrap_or_else(|| DaxValue::Text(s.clone())),
                    Some(ColumnType::Currency) => s
                        .trim()
                        .replace(',', ".")
                        .parse::<f64>()
                        .map(|f| DaxValue::Currency((f * 10_000.0).round() as i64))
                        .unwrap_or_else(|_| DaxValue::Text(s.clone())),
                    Some(ColumnType::Boolean) => {
                        let l = s.trim().to_lowercase();
                        DaxValue::Boolean(l == "true" || l == "1" || l == "sim")
                    }
                    Some(ColumnType::Integer) | Some(ColumnType::Decimal) => s
                        .trim()
                        .replace(',', ".")
                        .parse::<f64>()
                        .map(DaxValue::number_smart)
                        .unwrap_or_else(|_| DaxValue::Text(s.clone())),
                    Some(ColumnType::Text) => DaxValue::Text(s.clone()),
                    None => {
                        if is_iso_date_like(s) {
                            if let Some(serial) = functions::parse_iso_to_serial(s) {
                                return DaxValue::DateTime(serial);
                            }
                        }
                        DaxValue::Text(s.clone())
                    }
                }
            }
            other => DaxValue::Text(other.to_string()),
        }
    }
}

/// `YYYY-MM-DD` or `YYYY-MM-DDT00:00:00` (time-of-day all zero) — the shapes
/// the legacy ISO-text date representation always used, so untyped inference
/// treats them as dates without touching real free-text columns.
fn is_iso_date_like(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 10 || !t.is_char_boundary(10) {
        return false;
    }
    let date_part = &t[..10];
    let shape_ok = date_part.bytes().enumerate().all(|(i, b)| {
        if i == 4 || i == 7 {
            b == b'-'
        } else {
            b.is_ascii_digit()
        }
    });
    if !shape_ok {
        return false;
    }
    if t.len() == 10 {
        return functions::parse_iso_ymd(date_part).is_some();
    }
    if t.len() >= 19 && (t.as_bytes()[10] == b'T' || t.as_bytes()[10] == b' ') && t[11..].starts_with("00:00:00") {
        return functions::parse_iso_ymd(date_part).is_some();
    }
    false
}

#[derive(Debug, Clone)]
pub struct DaxTableData {
    pub name: String,
    pub columns: Vec<String>,
    pub col_index: HashMap<String, usize>,
    pub col_types: Vec<ColumnType>,
    pub rows: Vec<Vec<DaxValue>>,
    /// Map of lowercased column name -> sortByColumn name (e.g. "mês" -> "MêsNum").
    pub sort_by_columns: HashMap<String, String>,
    /// True for a materialized calculated table (CALENDAR, CALENDARAUTO,
    /// SUMMARIZE, ADDCOLUMNS, UNION, ..., or a TMDL `calculated` partition).
    /// CALENDARAUTO must skip these when scanning `model.tables` for date
    /// columns (dax.guide/calendarauto: "CALENDARAUTO ignores calculated
    /// tables and calculated columns"). Defaults to `false`; synthetic
    /// query-time tables (VALUES/FILTER/... intermediate results) are never
    /// calculated *model* tables, so they also default to `false`.
    pub is_calculated: bool,
}

impl DaxTableData {
    pub fn from_json_rows(name: &str, columns: Vec<String>, raw_rows: &[serde_json::Map<String, JsonValue>]) -> Self {
        Self::from_json_rows_typed(name, columns, raw_rows, &[])
    }

    /// Builds table data, honoring per-column declared types where given
    /// (`declared_types[i]` aligned with `columns[i]`, `None`/out-of-range
    /// means "infer"). When a column has no declared type, infers one from
    /// its values: all-integral numbers -> Integer, ISO date-shaped strings
    /// -> Date, otherwise falls back to per-cell inference (`DaxValue::from_json`).
    pub fn from_json_rows_typed(
        name: &str,
        columns: Vec<String>,
        raw_rows: &[serde_json::Map<String, JsonValue>],
        declared_types: &[Option<String>],
    ) -> Self {
        let mut col_index = HashMap::new();
        for (idx, c) in columns.iter().enumerate() {
            col_index.insert(c.to_lowercase(), idx);
        }
        let col_types: Vec<ColumnType> = columns
            .iter()
            .enumerate()
            .map(|(idx, c)| {
                let declared = declared_types.get(idx).and_then(|o| o.as_deref());
                ColumnType::from_str_opt(declared)
                    .map(|ct| refine_declared_number_type(ct, declared, c, raw_rows))
                    .unwrap_or_else(|| infer_column_type(c, raw_rows))
            })
            .collect();
        let rows = raw_rows
            .iter()
            .map(|rmap| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(idx, c)| {
                        rmap.get(c)
                            .map(|v| DaxValue::from_json_as(v, Some(col_types[idx])))
                            .unwrap_or(DaxValue::Blank)
                    })
                    .collect()
            })
            .collect();
        Self {
            name: name.to_string(),
            columns,
            col_index,
            col_types,
            rows,
            sort_by_columns: HashMap::new(),
            is_calculated: false,
        }
    }

    pub fn get_col_idx(&self, col_name: &str) -> Option<usize> {
        self.col_index.get(&col_name.to_lowercase()).copied()
    }

    pub fn sort_by_col_idx(&self, col_idx: usize) -> Option<usize> {
        let col_name = self.columns.get(col_idx)?;
        let sb_name = self.sort_by_columns.get(&col_name.to_lowercase())?;
        self.get_col_idx(sb_name)
    }
}

/// `'number'` is ambiguous between Integer/Decimal in the frontend's type
/// vocabulary; refine it from the column's own data the same way inference
/// would, so an explicitly-declared `number` column with only integral
/// values still ends up `Integer` (matters for `+`/`-` promotion and
/// `to_json` shape).
fn refine_declared_number_type(
    declared: ColumnType,
    raw: Option<&str>,
    col_name: &str,
    raw_rows: &[serde_json::Map<String, JsonValue>],
) -> ColumnType {
    if raw != Some("number") || declared != ColumnType::Decimal {
        return declared;
    }
    let mut all_integral = true;
    let mut any = false;
    for r in raw_rows {
        if let Some(JsonValue::Number(n)) = r.get(col_name) {
            any = true;
            if n.as_f64().map(|f| f.fract() != 0.0).unwrap_or(true) {
                all_integral = false;
                break;
            }
        }
    }
    if any && all_integral {
        ColumnType::Integer
    } else {
        ColumnType::Decimal
    }
}

fn infer_column_type(col_name: &str, raw_rows: &[serde_json::Map<String, JsonValue>]) -> ColumnType {
    let mut saw_number = false;
    let mut saw_string = false;
    let mut saw_other = false;
    let mut all_integral = true;
    let mut all_iso_date = true;
    for r in raw_rows {
        match r.get(col_name) {
            None | Some(JsonValue::Null) => {}
            Some(JsonValue::Number(n)) => {
                saw_number = true;
                if n.as_f64().map(|f| f.fract() != 0.0).unwrap_or(true) {
                    all_integral = false;
                }
            }
            Some(JsonValue::String(s)) => {
                saw_string = true;
                if !is_iso_date_like(s) {
                    all_iso_date = false;
                }
            }
            _ => saw_other = true,
        }
    }
    if saw_number && !saw_string && !saw_other {
        if all_integral {
            ColumnType::Integer
        } else {
            ColumnType::Decimal
        }
    } else if saw_string && !saw_number && !saw_other && all_iso_date {
        ColumnType::Date
    } else {
        ColumnType::Text // per-cell DaxValue::from_json still infers Integer/Decimal/Date individually
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxRelationshipInput {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub cross_filter_direction: String,
    pub is_active: bool,
    /// Bug #3c (v0.12-D): cardinalidade declarada ("1:N", "N:1", "1:1",
    /// "N:N"). Antes deste campo, a propagação de filtro assumia sempre
    /// `to_table`=lado 1 / `from_table`=lado N, então um relacionamento
    /// real "1:N" (`from_table` é o lado 1) propagava filtro ao contrário
    /// — ver `DaxModel::compute_relationship_cardinality_sides`, que
    /// combina este campo com a unicidade real dos dados (payloads
    /// antigos sem o campo, ou com um valor desatualizado, ainda caem no
    /// caminho certo). `#[serde(default)]` = `"N:1"` (mesmo comportamento
    /// de antes de este campo existir).
    #[serde(default = "default_cardinality")]
    pub cardinality: String,
}

fn default_cardinality() -> String {
    "N:1".to_string()
}

/// v0.12 Frente A2: one `calculationItem` of a TMDL `calculationGroup`
/// (`definition/tables/*.tmdl`). See `pbi::tmdl::parse_table_tmdl` for the
/// TMDL grammar and `docs/V012.md`/`docs/TS_ONLY_INVENTORY.md` §1/§2 for why
/// this exists (the TS-only engine had `functions/calculationGroups.ts`;
/// the Rust engine did not read `calculationGroup` at all before this).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxCalcItemInput {
    pub name: String,
    pub expression: String,
    #[serde(default)]
    pub ordinal: i32,
    /// TMDL `formatStringDefinition` body (a DAX expression returning text),
    /// read by `SELECTEDMEASUREFORMATSTRING()`. `None` = inherit the
    /// measure's own `formatString`.
    #[serde(default)]
    pub format_string_expression: Option<String>,
}

/// A TMDL `calculationGroup` block attached to one table (the "Calculation
/// Group" dimension). `DaxTableInput::calculation_group` carries this from
/// the frontend sync so the evaluator can substitute `SELECTEDMEASURE()`
/// when a calculation item from this group is the active filter on the
/// group's own column (see `DaxModel::calc_groups`/`evaluator::pick_calc_item`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxCalcGroupInput {
    #[serde(default)]
    pub precedence: i32,
    pub items: Vec<DaxCalcItemInput>,
}

/// Runtime form of `DaxCalcGroupInput`, with the table/column resolved
/// (`column` is the calc group table's own grouping column — by TMDL
/// convention, the single regular column of that table, e.g. "Name").
#[derive(Debug, Clone)]
pub struct CalcGroupRuntime {
    /// Lowercase table name.
    pub table: String,
    /// Lowercase column name (the one filtered to select a calculation item).
    pub column: String,
    pub precedence: i32,
    pub items: Vec<DaxCalcItemInput>,
}

/// v0.12 Frente A2: one `tablePermission` row inside a TMDL
/// `definition/roles/<Nome>.tmdl` role (`role.rs`/`pbi::tmdl::parse_role_tmdl`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxRoleTablePermission {
    pub table: String,
    pub filter_expression: String,
}

/// A TMDL RLS role: `modelPermission: read` + one `tablePermission` per
/// restricted table. Several active roles union (OR) their row sets per
/// table (`DaxModel::active_roles`, see `build_filter_context`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxRoleInput {
    pub name: String,
    #[serde(default)]
    pub model_permission: String,
    pub table_permissions: Vec<DaxRoleTablePermission>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxMeasureInput {
    pub name: String,
    pub table_name: String,
    pub formula: String,
    /// v0.11 Rodada 2 Frente F (bugfix): TMDL `formatString` for this
    /// measure (or a fallback derived from `Measure.format` on the
    /// frontend when the TMDL file had none), used by the DAX Query
    /// View so a `DEFINE MEASURE`'s new measure can inherit a format
    /// from the real measure it references (see
    /// `query_view::qexec::infer_measure_format`). `None` means no
    /// format info reached Rust for this measure.
    #[serde(default)]
    pub format_string: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxTableInput {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<serde_json::Map<String, JsonValue>>,
    /// Per-column data type, aligned by index with `columns`. Optional: a
    /// shorter vec, missing entries (`None`) or the whole field being
    /// absent (old frontend payloads) fall back to type inference. Values:
    /// `"text" | "number" | "date" | "boolean" | "currency" | "percentage"`.
    #[serde(default)]
    pub column_types: Vec<Option<String>>,
    /// When set, this table's data comes from the DuckDB table of this name
    /// (ALL rows, not the frontend's `PREVIEW_ROW_LIMIT`-capped preview).
    /// `rows` is then ignored (the frontend sends `[]`). Tables without a
    /// backing DuckDB table (sample data, manual entry, inline REST, etc.)
    /// keep using `rows`. See `docs/RUST_ENGINE_2.md` §3 step 2.
    #[serde(default)]
    pub duckdb_table: Option<String>,
    /// Optional column name -> sortByColumn name metadata for chronological/custom ordering.
    #[serde(default)]
    pub sort_by_columns: HashMap<String, String>,
    /// True for a calculated table (TMDL `calculated` partition / "Nova
    /// tabela" with a DAX table expression). `rows`/`columns` are ignored;
    /// the table is materialized from `expression` by
    /// `calculated::materialize_calculated_tables`. CALENDARAUTO must skip
    /// these tables when scanning for date columns (dax.guide/calendarauto).
    #[serde(default)]
    pub is_calculated: bool,
    /// DAX table expression for a calculated table (CALENDAR, CALENDARAUTO,
    /// SUMMARIZE, SUMMARIZECOLUMNS, ADDCOLUMNS, UNION, FILTER, DISTINCT,
    /// DATATABLE, ...). Only meaningful when `is_calculated` is true.
    #[serde(default)]
    pub expression: Option<String>,
    /// Calculated columns on this table: lowercased column name -> DAX row
    /// expression (RELATED/RELATEDTABLE/EARLIER in scope). Values for these
    /// columns in `rows` are ignored; they're computed per-row by
    /// `calculated::materialize_calculated_columns`.
    #[serde(default)]
    pub calculated_columns: HashMap<String, String>,
    /// v0.11 Rodada 2 Frente F (DAX Query View bugfix): lowercased column
    /// name -> the model's TMDL `formatString` for that column (e.g.
    /// `dCalendario[Ano]` -> `"0"`). Lets a `SUMMARIZECOLUMNS` group-by
    /// column keep the model's own number format instead of the UI
    /// guessing generic grouping for every numeric cell (see
    /// `query_view::qexec::DaxQueryColumn::format_string`). Absent/unknown
    /// columns simply have no entry — callers must treat a miss as "no
    /// explicit format, fall back to the type default".
    #[serde(default)]
    pub column_format_strings: HashMap<String, String>,
    /// v0.12 Frente A2: TMDL `calculationGroup` block, when this table is a
    /// calculation group dimension (`DaxCalcGroupInput`). `None` for every
    /// ordinary table. See `DaxModel::calc_groups`.
    #[serde(default)]
    pub calculation_group: Option<DaxCalcGroupInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxModelSyncPayload {
    pub tables: Vec<DaxTableInput>,
    pub relationships: Vec<DaxRelationshipInput>,
    pub measures: Vec<DaxMeasureInput>,
    /// v0.13 Frente B: UDF library (`udfManager.ts`), sent on every sync so
    /// the Rust engine can resolve calls like `MinhaUdf(...)` inside
    /// measures/calculated columns/the DAX Query View. `#[serde(default)]`
    /// so an older frontend payload (no UDFs yet) still deserializes.
    #[serde(default)]
    pub functions: Vec<DaxUdfInput>,
}

/// One entry of the UDF library sync payload: raw signature + body text,
/// parsed server-side by `dax::udf::parse_udf_definition` (so the Rust
/// parser is the single source of truth for "is this UDF accepted by the
/// engine", not a duplicated TS parser). A UDF whose text fails to parse
/// (bad signature, body syntax error, name collision with a native
/// function) is simply dropped from `DaxModel::udfs` — the dedicated
/// `validate_udf_definition` Tauri command is what the UI calls to surface
/// the error to the user *before* saving (see `UdfLibraryModal.tsx`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaxUdfInput {
    pub name: String,
    /// Raw parameter-list text, e.g. `"x: SCALAR VAL, t: TABLE"` (no outer
    /// parentheses required, but tolerated).
    pub params: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct RelOverride {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub activate: Option<bool>,
    pub direction: Option<String>,
}

/// §2.3: a filter over a *combination* of columns of one table (FILTER over
/// several columns, SUMMARIZE/VALUES used directly as a filter, multi-column
/// TREATAS). Unlike independent per-column filters — which AND each column's
/// allowed set separately and so let through combinations that were never
/// actually in the source table (e.g. (CategoriaA, SubB) when only
/// (CategoriaA, SubA) and (CategoriaB, SubB) exist) — a `TupleFilter` only
/// keeps rows whose exact tuple of values appears in `tuples`.
#[derive(Debug, Clone)]
pub struct TupleFilter {
    /// Lowercase table name.
    pub table: String,
    /// Lowercase column names, in a fixed order matching each tuple's order.
    pub columns: Vec<String>,
    pub tuples: HashSet<Vec<ValueKey>>,
}

#[derive(Debug, Clone, Default)]
pub struct FilterContext {
    /// table_lower -> col_lower -> allowed value keys
    pub filters: HashMap<String, HashMap<String, HashSet<ValueKey>>>,
    /// v0.11 Frente H (item h): table_lower -> col_lower -> inclusive [lo, hi]
    /// range (segmentador "Entre", relative-date windows). Kept separate from
    /// `filters` because a range can't be expressed as a finite allowed set.
    pub range_filters: HashMap<String, HashMap<String, (ValueKey, ValueKey)>>,
    /// Dynamic USERELATIONSHIP / CROSSFILTER overrides applied inside CALCULATE
    pub rel_overrides: Vec<RelOverride>,
    /// §2.3: multi-column tuple filters (see `TupleFilter`), on top of the
    /// per-column `filters` above.
    pub tuple_filters: Vec<TupleFilter>,
    /// §2.3/§3: the filter state this query started from (the visual's own
    /// filters/slicers, before any CALCULATE), for ALLSELECTED. `None` means
    /// "this context IS the shadow" (set once by `build_filter_context`);
    /// every CALCULATE clones the same `Arc` forward untouched.
    pub shadow: Option<Arc<FilterContext>>,
    /// v0.12 Frente A2 (RLS): table_lower -> row mask (true = visible),
    /// precomputed once in `build_filter_context` from the active roles'
    /// `tablePermission` DAX predicates (union/OR across roles for the same
    /// table). Consumed by `DaxModel::get_visible_row_indices` exactly like
    /// a permanent, non-removable column filter — it propagates through
    /// relationships the same way a slicer would. `Arc` keeps every
    /// `FilterContext::clone()` (CALCULATE, measure references...) cheap.
    pub rls_row_masks: HashMap<String, Arc<Vec<bool>>>,
}

impl FilterContext {
    pub fn set_column_filter(&mut self, table: &str, col: &str, allowed: HashSet<ValueKey>) {
        let t = table.to_lowercase();
        let c = col.to_lowercase();
        self.tuple_filters.retain(|tf| !(tf.table == t && tf.columns.contains(&c)));
        self.filters.entry(t).or_default().insert(c, allowed);
    }

    /// v0.11 Frente H (item h): inclusive range filter (`lo <= value <= hi`),
    /// for the segmentador "Entre" and relative-date windows.
    pub fn set_range_filter(&mut self, table: &str, col: &str, lo: ValueKey, hi: ValueKey) {
        let t = table.to_lowercase();
        let c = col.to_lowercase();
        self.tuple_filters.retain(|tf| !(tf.table == t && tf.columns.contains(&c)));
        self.range_filters.entry(t).or_default().insert(c, (lo, hi));
    }

    /// Replaces (or adds) the tuple filter with this exact `(table, columns)`
    /// signature; any single-column filter already on one of those columns
    /// stays (a tuple filter narrows further, it doesn't replace column filters
    /// on *other* columns).
    pub fn set_tuple_filter(&mut self, table: &str, columns: &[String], tuples: HashSet<Vec<ValueKey>>) {
        let t = table.to_lowercase();
        let cols: Vec<String> = columns.iter().map(|c| c.to_lowercase()).collect();
        self.tuple_filters.retain(|tf| !(tf.table == t && tf.columns == cols));
        self.tuple_filters.push(TupleFilter { table: t, columns: cols, tuples });
    }

    pub fn clear_table(&mut self, table: &str) {
        let t = table.to_lowercase();
        self.filters.remove(&t);
        self.tuple_filters.retain(|tf| tf.table != t);
    }

    pub fn clear_column(&mut self, table: &str, col: &str) {
        let t = table.to_lowercase();
        let c = col.to_lowercase();
        if let Some(cols) = self.filters.get_mut(&t) {
            cols.remove(&c);
        }
        // ALL(col) on a column that participates in a tuple filter drops the
        // whole tuple constraint (losing the other columns' restriction too):
        // a simplification of the DAX marginalization rule, documented in
        // docs/RUST_ENGINE_2.md §2.3.
        self.tuple_filters.retain(|tf| !(tf.table == t && tf.columns.contains(&c)));
    }

    pub fn clear_except(&mut self, table: &str, keep_cols: &[String]) {
        let t = table.to_lowercase();
        let keep: HashSet<String> = keep_cols.iter().map(|s| s.to_lowercase()).collect();
        if let Some(cols) = self.filters.get_mut(&t) {
            cols.retain(|k, _| keep.contains(k));
        }
        self.tuple_filters
            .retain(|tf| tf.table != t || tf.columns.iter().all(|c| keep.contains(c)));
    }

    /// Context ALLSELECTED should restore: this query's starting filter
    /// state (shadow), or `self` when `self` already IS the shadow (no
    /// CALCULATE has run yet since `build_filter_context`).
    pub fn shadow_ctx(&self) -> &FilterContext {
        self.shadow.as_deref().unwrap_or(self)
    }
}

#[derive(Debug, Clone)]
pub struct DaxModel {
    pub tables: HashMap<String, DaxTableData>,
    pub relationships: Vec<DaxRelationshipInput>,
    pub measures: HashMap<String, DaxMeasureInput>,
    /// Chaves de filtro pré-calculadas no sync: tabela -> coluna -> linha.
    /// A propagação de filtros compara milhões de células por consulta; sem
    /// isso cada comparação de texto alocava um `to_lowercase()`.
    key_cache: HashMap<String, Vec<Vec<ValueKey>>>,
    /// DuckDB version each DAX table key was last loaded at (só para
    /// `duckdb_table`-backed tables), so a repeated sync with the same
    /// version can reuse `tables`/`key_cache` instead of reloading.
    duckdb_table_versions: HashMap<String, u64>,
    /// table_key (lowercase) -> set of calculated column names (lowercase)
    /// on that table. CALENDARAUTO (and anything else honoring
    /// "ignores calculated tables and calculated columns") must skip these.
    pub calculated_columns: HashMap<String, HashSet<String>>,
    /// Errors from materializing calculated tables/columns during the last
    /// sync, keyed by `"table"` (table-level, e.g. a dependency cycle) or
    /// `"table.column"` (a calculated column's DAX failed to evaluate).
    /// Surfaced inline by the UI's formula editor (see `src/dax/calculated`).
    pub calculated_errors: HashMap<String, String>,
    /// v0.11 Frente A (pushdown): DAX table key (lowercase) -> the DuckDB
    /// table name that physically backs it (`DaxTableInput::duckdb_table`).
    /// Tables without a DuckDB source (sample data, manual entry...) have no
    /// entry here, which is exactly the signal `pushdown` needs to bail out
    /// to the DAX engine (no physical table to push SQL down to).
    duckdb_table_names: HashMap<String, String>,
    /// v0.11 Rodada 2 Frente F: table_key (lowercase) -> col_key (lowercase)
    /// -> TMDL `formatString`, carried over from `DaxTableInput::column_format_strings`.
    column_format_strings: HashMap<String, HashMap<String, String>>,
    /// v0.12 Frente A2: calculation groups found on `DaxTableInput::calculation_group`
    /// during the last sync (one entry per calc-group table).
    pub calc_groups: Vec<CalcGroupRuntime>,
    /// v0.12 Frente A2: RLS role definitions. Not part of the model sync
    /// payload — loaded by the `set_rls_roles` Tauri command (TMDL
    /// `definition/roles/*.tmdl`, or the UI's own role editor), independent
    /// from table/measure sync so switching roles never requires resyncing
    /// the whole model.
    pub roles: Vec<DaxRoleInput>,
    /// v0.12 Frente A2: names (case-insensitive) of the roles currently
    /// "viewed as" (`set_active_roles` Tauri command). Empty = unrestricted
    /// (admin). Several active roles union (OR) their visible rows per table.
    pub active_roles: Vec<String>,
    /// v0.12 Frente A2: simulated user returned by `USERPRINCIPALNAME()`/
    /// `USERNAME()` (`set_simulated_user` Tauri command). Empty by default.
    pub simulated_user: String,
    /// Bug #3c (v0.12-D): qual lado é o "1" (dimensão) de cada relacionamento
    /// em `relationships`, descoberto pelos DADOS (unicidade real da coluna),
    /// não pela posição `from`/`to` nem por um campo de cardinalidade digitado
    /// pelo usuário — exatamente como o Power BI decide ao criar o
    /// relacionamento. `true` = `from_table` é o lado 1 (precisa inverter a
    /// propagação de filtro, que por padrão assume `to`=1/`from`=N).
    /// Calculado uma vez em `sync_from_payload` (não a cada avaliação — uma
    /// contagem de distintos custa caro em tabelas grandes).
    relationship_from_is_one: Vec<bool>,
    /// v0.13 Frente B: UDF library, parsed from the sync payload's
    /// `functions` field (or from TMDL `functions.tmdl` on project open).
    /// Keyed by uppercase name for case-insensitive lookup, matching every
    /// other DAX identifier resolution in this engine.
    pub udfs: HashMap<String, udf::UdfDef>,
    /// Parse errors from the last sync, keyed by UDF name (not uppercased,
    /// as typed): a UDF whose signature/body failed to parse is dropped
    /// from `udfs` (never callable) but its error is kept here so
    /// diagnostics (and tests) can inspect *why*, without needing a second
    /// Tauri round-trip. The UI's own save-time check goes through the
    /// dedicated `validate_udf_definition` command instead.
    pub udf_errors: HashMap<String, String>,
}

impl Default for DaxModel {
    fn default() -> Self {
        Self::new()
    }
}

impl DaxModel {
    pub fn new() -> Self {
        Self {
            tables: HashMap::new(),
            relationships: Vec::new(),
            measures: HashMap::new(),
            key_cache: HashMap::new(),
            duckdb_table_versions: HashMap::new(),
            calculated_columns: HashMap::new(),
            calculated_errors: HashMap::new(),
            duckdb_table_names: HashMap::new(),
            column_format_strings: HashMap::new(),
            calc_groups: Vec::new(),
            roles: Vec::new(),
            active_roles: Vec::new(),
            simulated_user: String::new(),
            relationship_from_is_one: Vec::new(),
            udfs: HashMap::new(),
            udf_errors: HashMap::new(),
        }
    }

    fn build_key_cache(tbl: &DaxTableData) -> Vec<Vec<ValueKey>> {
        (0..tbl.columns.len())
            .map(|c| tbl.rows.iter().map(|r| r.get(c).map(DaxValue::value_key).unwrap_or(ValueKey::Blank)).collect())
            .collect()
    }

    /// Chaves da coluna `col` da tabela `tkey` (minúscula), do cache quando
    /// ele está consistente com a tabela, senão calculadas na hora.
    fn column_keys<'a>(&'a self, tkey: &str, tbl: &DaxTableData, col: usize) -> std::borrow::Cow<'a, [ValueKey]> {
        match self.key_cache.get(tkey).and_then(|cols| cols.get(col)) {
            Some(keys) if keys.len() == tbl.rows.len() => std::borrow::Cow::Borrowed(keys.as_slice()),
            _ => std::borrow::Cow::Owned(tbl.rows.iter().map(|r| r[col].value_key()).collect()),
        }
    }

    pub fn sync_from_payload(&mut self, payload: DaxModelSyncPayload) {
        self.sync_from_payload_with_duckdb(payload, HashMap::new());
    }

    /// Like `sync_from_payload`, but tables whose `duckdb_table` was
    /// (re)loaded by the caller are passed in `freshly_loaded`
    /// (duckdb-table-name.lowercase() -> (version, data)). Tables with a
    /// `duckdb_table` NOT present in `freshly_loaded` are assumed unchanged
    /// since the last sync and reuse the previously cached `DaxTableData`
    /// when one exists; if none exists yet (first sync, or the DuckDB table
    /// was missing), they fall back to the JSON `rows` sent in the payload,
    /// with a warning on stderr — this is the project-reopen path, since
    /// DuckDB is in-memory and does not yet have the table right after a
    /// project loads (see `open_pbip_project`/`sync_model_to_rust` callers).
    pub fn sync_from_payload_with_duckdb(
        &mut self,
        payload: DaxModelSyncPayload,
        mut freshly_loaded: HashMap<String, (u64, DaxTableData)>,
    ) {
        let mut new_tables = HashMap::new();
        let mut new_key_cache = HashMap::new();
        let mut new_versions = HashMap::new();
        // Calculated tables (TMDL `calculated` partition / "Nova tabela")
        // aren't built from `rows`; they're materialized below, in
        // dependency order, once every non-calculated table is in place.
        let mut calc_table_inputs: Vec<crate::dax::calculated::CalcTableInput> = Vec::new();
        // table_key -> (col_key -> expression), for every table (base or
        // calculated) that has calculated columns.
        let mut calc_column_inputs: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut new_duckdb_names = HashMap::new();
        let mut new_format_strings: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut new_calc_groups: Vec<CalcGroupRuntime> = Vec::new();
        for t in payload.tables {
            let key = t.name.to_lowercase();
            if let Some(cg) = &t.calculation_group {
                let group_column = t.columns.first().cloned().unwrap_or_else(|| "Name".to_string());
                new_calc_groups.push(CalcGroupRuntime {
                    table: key.clone(),
                    column: group_column.to_lowercase(),
                    precedence: cg.precedence,
                    items: cg.items.clone(),
                });
            }
            if let Some(duckdb_name) = &t.duckdb_table {
                new_duckdb_names.insert(key.clone(), duckdb_name.clone());
            }
            if !t.column_format_strings.is_empty() {
                new_format_strings.insert(
                    key.clone(),
                    t.column_format_strings.iter().map(|(c, f)| (c.to_lowercase(), f.clone())).collect(),
                );
            }
            if !t.calculated_columns.is_empty() {
                calc_column_inputs.insert(
                    key.clone(),
                    t.calculated_columns.iter().map(|(c, e)| (c.to_lowercase(), e.clone())).collect(),
                );
            }
            if t.is_calculated {
                calc_table_inputs.push(crate::dax::calculated::CalcTableInput {
                    name: t.name.clone(),
                    expression: t.expression.clone().unwrap_or_default(),
                });
                continue;
            }
            let sort_by: HashMap<String, String> = t
                .sort_by_columns
                .iter()
                .map(|(c, sb)| (c.to_lowercase(), sb.clone()))
                .collect();
            if let Some(duckdb_name) = &t.duckdb_table {
                let dkey = duckdb_name.to_lowercase();
                if let Some((version, mut data)) = freshly_loaded.remove(&dkey) {
                    data.sort_by_columns = sort_by;
                    new_key_cache.insert(key.clone(), Self::build_key_cache(&data));
                    new_versions.insert(key.clone(), version);
                    new_tables.insert(key, data);
                    continue;
                }
                if let (Some(mut old_data), Some(&old_version)) =
                    (self.tables.remove(&key), self.duckdb_table_versions.get(&key))
                {
                    old_data.sort_by_columns = sort_by;
                    // old_data is byte-for-byte the same as last sync (version
                    // unchanged), so its previously computed key cache is
                    // still valid; only rebuild if it somehow wasn't cached.
                    let cache = self
                        .key_cache
                        .remove(&key)
                        .unwrap_or_else(|| Self::build_key_cache(&old_data));
                    new_key_cache.insert(key.clone(), cache);
                    new_versions.insert(key.clone(), old_version);
                    new_tables.insert(key, old_data);
                    continue;
                }
                eprintln!(
                    "aviso: tabela DuckDB '{}' (para a tabela do modelo '{}') não pôde ser carregada; \
                     usando as linhas de amostra enviadas pelo frontend como fallback temporário",
                    duckdb_name, t.name
                );
            }
            let mut data = DaxTableData::from_json_rows_typed(&t.name, t.columns.clone(), &t.rows, &t.column_types);
            data.sort_by_columns = sort_by;
            new_key_cache.insert(key.clone(), Self::build_key_cache(&data));
            new_tables.insert(key, data);
        }
        self.tables = new_tables;
        self.key_cache = new_key_cache;
        self.duckdb_table_versions = new_versions;
        self.duckdb_table_names = new_duckdb_names;
        self.column_format_strings = new_format_strings;
        self.calc_groups = new_calc_groups;
        self.relationships = payload.relationships;
        self.measures.clear();
        for m in payload.measures {
            self.measures.insert(m.name.to_lowercase(), m);
        }
        self.calculated_columns = calc_column_inputs
            .iter()
            .map(|(t, cols)| (t.clone(), cols.keys().cloned().collect()))
            .collect();
        self.calculated_errors.clear();
        let table_errors = crate::dax::calculated::materialize_calculated_tables(self, calc_table_inputs);
        self.calculated_errors.extend(table_errors);
        let column_errors = crate::dax::calculated::materialize_calculated_columns(self, &calc_column_inputs);
        self.calculated_errors.extend(column_errors);
        self.relationship_from_is_one = self.compute_relationship_cardinality_sides();
        self.sync_udfs(payload.functions);
    }

    /// v0.13 Frente B: parses each UDF library entry independently (one
    /// bad definition never blocks the others, same philosophy as
    /// `calculated_errors` for calculated tables/columns). Accepted
    /// definitions replace `self.udfs` wholesale; rejected ones are
    /// recorded in `self.udf_errors` instead of being left stale from a
    /// previous sync.
    fn sync_udfs(&mut self, functions: Vec<DaxUdfInput>) {
        let mut new_udfs = HashMap::new();
        let mut new_errors = HashMap::new();
        for f in functions {
            match udf::parse_udf_definition(&f.name, &f.params, &f.body) {
                Ok(def) => {
                    new_udfs.insert(def.name.to_uppercase(), def);
                }
                Err(e) => {
                    new_errors.insert(f.name.clone(), e);
                }
            }
        }
        self.udfs = new_udfs;
        self.udf_errors = new_errors;
    }

    /// Bug #3c (v0.12-D) / v0.12.1 (fix): para cada relacionamento, decide
    /// qual lado é o "1" (dimensão) honrando SEMPRE a cardinalidade
    /// DECLARADA (`DaxRelationshipInput::cardinality`, vinda da UI/TMDL) —
    /// nunca a unicidade real dos dados:
    /// - "1:N": `from_table` é o lado 1.
    /// - "N:1" (default, inclusive payloads antigos sem o campo), "1:1" e
    ///   "N:N": `to_table` é o lado 1 (ou, no caso de "1:1", os dois —
    ///   ver o uso de `cardinality == "1:1"` em `evaluate_filtered_rows`
    ///   para a propagação nos dois sentidos).
    ///
    /// v0.12.0 tinha aqui uma heurística que, para "N:1", invertia o lado
    /// silenciosamente quando `to_table` não tinha valores únicos mas
    /// `from_table` tinha — pensada para projetos salvos antes deste campo
    /// existir. Na prática ela inverteu relacionamentos que o usuário
    /// declarou explicitamente (ex.: `fAberturas[Mês/Ano] -> N:1 ->
    /// dCalendario[Mês/Ano]`, com `dCalendario` repetido): o filtro parava
    /// de propagar no sentido que o usuário esperava, sem nenhum aviso.
    /// Como o Power BI faz: a cardinalidade escolhida manda, ponto — se os
    /// dados contradizem o lado "1" declarado, isso é um relacionamento
    /// INVÁLIDO que a UI deve recusar/avisar (ver `relationshipRules.ts`
    /// `checkRelationshipCardinality`), nunca algo que o motor corrija
    /// trocando o sentido do filtro por baixo dos panos. Calculado uma vez
    /// por sync, nunca por avaliação.
    fn compute_relationship_cardinality_sides(&self) -> Vec<bool> {
        self.relationships
            .iter()
            .map(|rel| rel.cardinality.eq_ignore_ascii_case("1:N"))
            .collect()
    }

    pub fn get_table(&self, name: &str) -> Option<&DaxTableData> {
        self.tables.get(&name.trim().to_lowercase())
    }

    /// Inserts a freshly materialized calculated table (`dax::calculated`)
    /// into the model, rebuilding its filter-key cache so later evaluations
    /// (including dependent calculated tables/columns) see it immediately.
    pub fn insert_calculated_table(&mut self, key: &str, data: DaxTableData) {
        let cache = Self::build_key_cache(&data);
        self.key_cache.insert(key.to_string(), cache);
        self.tables.insert(key.to_string(), data);
    }

    pub fn get_measure(&self, name: &str) -> Option<&DaxMeasureInput> {
        self.measures.get(&name.trim().to_lowercase())
    }

    /// v0.11 Rodada 2 Frente F (bugfix): the model's (TMDL or
    /// frontend-derived) `formatString` for measure `name`, if any reached
    /// Rust. Used by the DAX Query View to give a `DEFINE MEASURE` that
    /// wraps a single real measure (e.g. `[Teste] = [Faturamento] * 2`) that
    /// measure's own format (see `query_view::qexec::infer_measure_format`).
    pub fn measure_format_string(&self, name: &str) -> Option<&str> {
        self.get_measure(name).and_then(|m| m.format_string.as_deref())
    }

    /// v0.11 Frente A (pushdown): the DuckDB table name backing `dax_table`
    /// (by its DAX model name, any case), if any. `None` means this table
    /// has no physical DuckDB table (sample/manual data) and pushdown must
    /// fall back to the DAX engine.
    pub fn duckdb_table_name(&self, dax_table: &str) -> Option<&str> {
        self.duckdb_table_names
            .get(&dax_table.trim().to_lowercase())
            .map(String::as_str)
    }

    /// v0.11 Rodada 2 Frente F: the model's TMDL `formatString` for
    /// `table[column]`, if the importer captured one. `None` means "no
    /// explicit format" (caller falls back to the column's `ColumnType`
    /// default), not "format with an empty string".
    pub fn column_format_string(&self, table: &str, column: &str) -> Option<&str> {
        self.column_format_strings
            .get(&table.trim().to_lowercase())?
            .get(&column.trim().to_lowercase())
            .map(String::as_str)
    }

    /// §3 item 3 / blank member: true when some active many-to-one relationship
    /// into `dim_table` has fact rows whose (non-blank) FK value doesn't match
    /// any row of the dimension's key column — i.e. VertiPaq would add a blank
    /// row to `dim_table`. VALUES()/ADDCOLUMNS over it must surface that blank
    /// member; ALL/DISTINCT and the physical table itself never do.
    pub fn has_orphan_member(&self, dim_table: &str) -> bool {
        self.relationships.iter().any(|rel| {
            rel.is_active
                && rel.to_table.eq_ignore_ascii_case(dim_table)
                && (|| -> Option<bool> {
                    let dim = self.get_table(dim_table)?;
                    let dim_cidx = dim.get_col_idx(&rel.to_column)?;
                    let fact = self.get_table(&rel.from_table)?;
                    let fact_cidx = fact.get_col_idx(&rel.from_column)?;
                    let dim_keys: HashSet<ValueKey> =
                        dim.rows.iter().map(|r| r[dim_cidx].value_key()).collect();
                    Some(fact.rows.iter().any(|r| {
                        let k = r[fact_cidx].value_key();
                        !matches!(k, ValueKey::Blank) && !dim_keys.contains(&k)
                    }))
                })()
                .unwrap_or(false)
        })
    }

    /// v0.12 Frente B: true when nothing in `ctx` currently active on
    /// `table_key` (direct column filters, ranges, tuple filters) would
    /// exclude a hypothetical, all-columns-BLANK row of that table — i.e.
    /// the VertiPaq "membro em branco" is still part of the table's
    /// visible set. A range or tuple filter always excludes it (a range
    /// never admits BLANK — see the comment on `range_filters` below in
    /// this same function; a tuple filter requires an exact observed
    /// combination, which the virtual row never had). A direct column
    /// filter excludes it only if that column's allowed set doesn't
    /// contain `ValueKey::Blank` (e.g. a slicer selecting specific named
    /// values, with "(Em branco)" unchecked).
    fn blank_member_visible(&self, table_key: &str, ctx: &FilterContext) -> bool {
        if ctx.range_filters.get(table_key).is_some_and(|m| !m.is_empty()) {
            return false;
        }
        if ctx.tuple_filters.iter().any(|tf| tf.table == table_key) {
            return false;
        }
        if ctx.rls_row_masks.contains_key(table_key) {
            return false;
        }
        if let Some(cols) = ctx.filters.get(table_key) {
            if cols.values().any(|allowed| !allowed.contains(&ValueKey::Blank)) {
                return false;
            }
        }
        true
    }

    /// Computes visible row indices for `target_table` under `ctx` by propagating active relationships.
    pub fn get_visible_row_indices(&self, target_table: &str, ctx: &FilterContext) -> Vec<usize> {
        let Some(tbl) = self.get_table(target_table) else {
            return Vec::new();
        };
        if ctx.filters.is_empty() && ctx.tuple_filters.is_empty() && ctx.range_filters.is_empty() && ctx.rls_row_masks.is_empty() {
            return (0..tbl.rows.len()).collect();
        }

        // Start with direct column filters on every table
        let mut table_masks: HashMap<String, Vec<bool>> = HashMap::new();
        for (tkey, tdata) in &self.tables {
            let mut mask = vec![true; tdata.rows.len()];
            // v0.12 Frente A2 (RLS): a permanent per-row restriction, applied
            // before any other filter — never removable by ALL/REMOVEFILTERS.
            if let Some(rls_mask) = ctx.rls_row_masks.get(tkey) {
                for (r_idx, visible) in rls_mask.iter().enumerate() {
                    if r_idx < mask.len() && !visible {
                        mask[r_idx] = false;
                    }
                }
            }
            if let Some(col_filters) = ctx.filters.get(tkey) {
                for (ckey, allowed) in col_filters {
                    if let Some(cidx) = tdata.get_col_idx(ckey) {
                        let keys = self.column_keys(tkey, tdata, cidx);
                        for (r_idx, k) in keys.iter().enumerate() {
                            if mask[r_idx] && !allowed.contains(k) {
                                mask[r_idx] = false;
                            }
                        }
                    }
                }
            }
            // v0.11 Frente H (item h): inclusive range ("Entre"/relative-date).
            // A BLANK value never satisfies a range (same as DAX: BLANK is
            // excluded from `x >= lo && x <= hi` unless lo/hi themselves
            // coerce it in, which we don't special-case here).
            if let Some(col_ranges) = ctx.range_filters.get(tkey) {
                for (ckey, (lo, hi)) in col_ranges {
                    if let Some(cidx) = tdata.get_col_idx(ckey) {
                        let keys = self.column_keys(tkey, tdata, cidx);
                        for (r_idx, k) in keys.iter().enumerate() {
                            if mask[r_idx] && (matches!(k, ValueKey::Blank) || k < lo || k > hi) {
                                mask[r_idx] = false;
                            }
                        }
                    }
                }
            }
            table_masks.insert(tkey.clone(), mask);
        }

        // §2.3: tuple filters (FILTER over several columns, SUMMARIZE/VALUES used
        // directly as a filter, multi-column TREATAS) keep only rows whose exact
        // tuple of values was in the source table — a per-column AND would let
        // through combinations that never actually occurred together.
        for tf in &ctx.tuple_filters {
            let Some(tdata) = self.tables.get(&tf.table) else { continue };
            let cidxs: Vec<usize> = tf.columns.iter().filter_map(|c| tdata.get_col_idx(c)).collect();
            if cidxs.len() != tf.columns.len() {
                continue;
            }
            if let Some(mask) = table_masks.get_mut(&tf.table) {
                for (r_idx, row) in tdata.rows.iter().enumerate() {
                    if mask[r_idx] {
                        let key: Vec<ValueKey> = cidxs.iter().map(|&ci| row[ci].value_key()).collect();
                        if !tf.tuples.contains(&key) {
                            mask[r_idx] = false;
                        }
                    }
                }
            }
        }

        // Effective relationships after USERELATIONSHIP / CROSSFILTER overrides
        let mut effective_rels: Vec<(usize, DaxRelationshipInput)> = Vec::with_capacity(self.relationships.len());
        let activated_pairs: Vec<(String, String)> = ctx
            .rel_overrides
            .iter()
            .filter(|o| o.activate == Some(true))
            .map(|o| (o.from_table.to_lowercase(), o.to_table.to_lowercase()))
            .collect();

        // Bug #3b (v0.12-D): o Power BI só permite UM relacionamento ATIVO
        // por par de tabelas. Um projeto salvo por uma versão antiga do
        // app pode ter chegado aqui com dois (ou mais) relacionamentos
        // marcados `is_active: true` no mesmo par — sem este dedupe, os
        // dois propagavam filtro ao mesmo tempo e a INTERSEÇÃO zerava
        // tudo (exatamente o "zera completamente" relatado). Mantém só o
        // primeiro (ordem de carga) ativo por par; os demais do mesmo par
        // viram efetivamente inativos nesta avaliação.
        let mut active_pairs_seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();

        for (rel_idx, rel) in self.relationships.iter().enumerate() {
            let mut eff = rel.clone();
            let from_l = rel.from_table.to_lowercase();
            let to_l = rel.to_table.to_lowercase();

            // If USERELATIONSHIP activated another relationship between this same table pair, temporarily deactivate this one
            let pair_activated_elsewhere = activated_pairs
                .iter()
                .any(|(a, b)| (a == &from_l && b == &to_l) || (a == &to_l && b == &from_l));
            if pair_activated_elsewhere && eff.is_active {
                eff.is_active = false;
            }

            for ov in &ctx.rel_overrides {
                let fwd = ov.from_table.eq_ignore_ascii_case(&rel.from_table)
                    && ov.from_column.eq_ignore_ascii_case(&rel.from_column)
                    && ov.to_table.eq_ignore_ascii_case(&rel.to_table)
                    && ov.to_column.eq_ignore_ascii_case(&rel.to_column);
                let rev = ov.from_table.eq_ignore_ascii_case(&rel.to_table)
                    && ov.from_column.eq_ignore_ascii_case(&rel.to_column)
                    && ov.to_table.eq_ignore_ascii_case(&rel.from_table)
                    && ov.to_column.eq_ignore_ascii_case(&rel.from_column);
                if fwd || rev {
                    if let Some(act) = ov.activate {
                        eff.is_active = act;
                    }
                    if let Some(ref dir) = ov.direction {
                        if dir.eq_ignore_ascii_case("none") {
                            eff.is_active = false;
                        } else {
                            eff.cross_filter_direction = dir.clone();
                        }
                    }
                }
            }
            if eff.is_active {
                let pair_key = if from_l <= to_l { (from_l.clone(), to_l.clone()) } else { (to_l.clone(), from_l.clone()) };
                if !active_pairs_seen.insert(pair_key) {
                    // Já existe outro relacionamento ativo nesse par: esta
                    // entrada não propaga filtro nesta avaliação.
                    continue;
                }
                effective_rels.push((rel_idx, eff));
            }
        }

        // Propagate filters along relationships (1/to -> N/from always, and from -> to if bidirectional)
        // Track traversed relationships so a bidirectional edge never bounces propagated filters
        // backward from a sparse table (e.g. monthly opening balances) onto the calendar table.
        let mut queue: VecDeque<String> = ctx
            .filters
            .keys()
            .cloned()
            .chain(ctx.tuple_filters.iter().map(|tf| tf.table.clone()))
            .chain(ctx.range_filters.keys().cloned())
            .chain(ctx.rls_row_masks.keys().cloned())
            .collect();
        let mut used_rels: HashSet<usize> = HashSet::new();
        let mut hops = 0usize;
        while let Some(src_key) = queue.pop_front() {
            if hops > 64 {
                break;
            }
            hops += 1;

            for &(rel_idx, ref rel) in &effective_rels {
                if used_rels.contains(&rel_idx) {
                    continue;
                }
                let from_k = rel.from_table.to_lowercase();
                let to_k = rel.to_table.to_lowercase();

                // Bug #3c (v0.12-D): o lado "1" (dimensão) nem sempre é
                // `to_table` — um relacionamento "1:N" tem `from_table`
                // como o lado 1 (ex.: a UI/auto-detecção pode ter montado
                // `fromTable=dCalendario` quando dCalendario é quem tem
                // valores únicos). Antes este código assumia sempre
                // to=1/from=N, então um relacionamento importado ou criado
                // com a cardinalidade real "1:N" propagava filtro ao
                // contrário (ou não propagava nada), dando o "zera
                // completamente" relatado. Resolve o lado 1/"N" pela
                // cardinalidade de verdade, não pela posição from/to.
                let swapped = self.relationship_from_is_one.get(rel_idx).copied().unwrap_or(false);
                let (one_k, many_k, one_col_name, many_col_name): (String, String, &str, &str) = if swapped {
                    (from_k.clone(), to_k.clone(), rel.from_column.as_str(), rel.to_column.as_str())
                } else {
                    (to_k.clone(), from_k.clone(), rel.to_column.as_str(), rel.from_column.as_str())
                };

                // Dimensão (lado 1) -> Fato (lado N)
                if src_key == one_k {
                    if let (Some(one_tbl), Some(many_tbl)) =
                        (self.tables.get(&one_k), self.tables.get(&many_k))
                    {
                        if let (Some(one_col), Some(many_col)) = (
                            one_tbl.get_col_idx(one_col_name),
                            many_tbl.get_col_idx(many_col_name),
                        ) {
                            // Dimensão -> fato pode ser reaplicada sempre que a
                            // dimensão encolher de novo (máscaras só encolhem, então
                            // termina). Só a volta fato -> dimensão é marcada como
                            // usada, para evitar o "bounce-back" bidirecional.
                            let one_mask = &table_masks[&one_k];
                            let one_keys = self.column_keys(&one_k, one_tbl, one_col);
                            let allowed_keys: HashSet<&ValueKey> = one_keys
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| one_mask[*i])
                                .map(|(_, k)| k)
                                .collect();
                            // v0.12 Frente B (paridade de agrupamento): um fato
                            // órfão (cuja chave não casa com NENHUMA linha da
                            // dimensão, visível ou não) pertence ao membro em
                            // branco virtual da dimensão — a mesma linha
                            // "(Em branco)" que o VertiPaq soma quando a
                            // relação 1:N tem chaves sem correspondência (ver
                            // SQLBI "Handling blank rows in Power BI"/"Invalid
                            // relationships": the blank row absorbs rows that
                            // don't have a corresponding dimension entry).
                            // Ele só fica VISÍVEL quando o membro em branco da
                            // dimensão também está — isto é, nenhum filtro
                            // direto/intervalo/tupla ativo na dimensão excluiria
                            // uma linha hipotética toda em branco.
                            let blank_member_visible = self.blank_member_visible(&one_k, ctx);
                            let full_dim_keys: HashSet<&ValueKey> = if blank_member_visible {
                                one_keys.iter().collect()
                            } else {
                                HashSet::new()
                            };

                            let many_keys = self.column_keys(&many_k, many_tbl, many_col);
                            let many_mask = table_masks.get_mut(&many_k).unwrap();
                            let mut changed = false;
                            for (r_idx, k) in many_keys.iter().enumerate() {
                                if many_mask[r_idx] {
                                    let is_orphan = blank_member_visible && !full_dim_keys.contains(k);
                                    if !allowed_keys.contains(k) && !is_orphan {
                                        many_mask[r_idx] = false;
                                        changed = true;
                                    }
                                }
                            }
                            if changed {
                                queue.push_back(many_k.clone());
                            }
                        }
                    }
                }

                // Fato (lado N) -> Dimensão (lado 1) quando crossFilterDirection == "both",
                // ou sempre que a cardinalidade for "1:1" — no Power BI um
                // relacionamento 1:1 propaga filtro nos dois sentidos
                // SEMPRE, a direção do filtro cruzado não se aplica a ele.
                // v0.12.1 (fix): antes "1:1" caía no caminho padrão (só
                // dimensão -> fato), então editar a cardinalidade para 1:1
                // não tinha efeito nenhum no motor.
                let is_one_to_one = rel.cardinality.eq_ignore_ascii_case("1:1");
                if src_key == many_k && (rel.cross_filter_direction.eq_ignore_ascii_case("both") || is_one_to_one) {
                    if let (Some(many_tbl), Some(one_tbl)) =
                        (self.tables.get(&many_k), self.tables.get(&one_k))
                    {
                        if let (Some(many_col), Some(one_col)) = (
                            many_tbl.get_col_idx(many_col_name),
                            one_tbl.get_col_idx(one_col_name),
                        ) {
                            used_rels.insert(rel_idx);
                            let many_mask = &table_masks[&many_k];
                            let many_keys = self.column_keys(&many_k, many_tbl, many_col);
                            let allowed_keys: HashSet<&ValueKey> = many_keys
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| many_mask[*i])
                                .map(|(_, k)| k)
                                .collect();

                            let one_keys = self.column_keys(&one_k, one_tbl, one_col);
                            let one_mask = table_masks.get_mut(&one_k).unwrap();
                            let mut changed = false;
                            for (r_idx, k) in one_keys.iter().enumerate() {
                                if one_mask[r_idx] && !allowed_keys.contains(k) {
                                    one_mask[r_idx] = false;
                                    changed = true;
                                }
                            }
                            if changed {
                                queue.push_back(one_k);
                            }
                        }
                    }
                }
            }
        }

        let target_mask = &table_masks[&target_table.to_lowercase()];
        target_mask
            .iter()
            .enumerate()
            .filter_map(|(idx, &vis)| if vis { Some(idx) } else { None })
            .collect()
    }

    pub fn evaluate_dax(&self, expression: &str, ctx: &FilterContext) -> Result<DaxValue, String> {
        // v0.11 Frente G: a fresh top-level evaluation starts a fresh window
        // partition cache (`evaluator::window`'s `WINDOW_PARTITION_CACHE`) —
        // see its doc comment. This keeps the cache's lifetime scoped to
        // exactly one query/measure evaluation, never leaking a cached
        // partition into an unrelated later evaluation.
        evaluator::window::clear_window_partition_cache();
        let ast = parser::parse_dax(expression)?;
        evaluator::evaluate_ast(&ast, self, ctx, &[], &HashMap::new())
    }
}

#[cfg(test)]
mod type_rule_tests {
    use super::*;

    #[test]
    fn integer_plus_integer_stays_integer() {
        assert_eq!(DaxValue::Integer(2).dax_add(&DaxValue::Integer(3)), DaxValue::Integer(5));
    }

    #[test]
    fn division_always_decimal() {
        assert_eq!(DaxValue::Integer(10).dax_div(&DaxValue::Integer(4)), DaxValue::Decimal(2.5));
        match DaxValue::Currency(50_000).dax_div(&DaxValue::Currency(20_000)) {
            DaxValue::Decimal(v) => assert!((v - 2.5).abs() < 1e-9),
            other => panic!("expected Decimal, got {:?}", other),
        }
    }

    #[test]
    fn currency_times_integer_stays_currency_and_rounds_to_4_decimals() {
        // $10.3333 * 3 = $30.9999, stored scaled by 10_000 -> exact cents-ish precision
        let price = DaxValue::Currency(103_333); // 10.3333
        let qty = DaxValue::Integer(3);
        match price.dax_mul(&qty) {
            DaxValue::Currency(c) => assert_eq!(c, 309_999),
            other => panic!("expected Currency, got {:?}", other),
        }
    }

    #[test]
    fn decimal_poisons_the_result() {
        assert_eq!(DaxValue::Integer(1).dax_add(&DaxValue::Decimal(0.5)), DaxValue::Decimal(1.5));
    }

    #[test]
    fn blank_arithmetic_stays_blank_when_both_sides_or_unary_are_blank() {
        assert_eq!(DaxValue::Blank.dax_add(&DaxValue::Blank), DaxValue::Blank);
        assert_eq!(DaxValue::Blank.dax_sub(&DaxValue::Blank), DaxValue::Blank);
        assert_eq!(DaxValue::Blank.dax_neg(), DaxValue::Blank);
        assert_eq!(DaxValue::Blank.dax_add(&DaxValue::Integer(1)), DaxValue::Integer(1));
    }

    #[test]
    fn blank_coercion_matches_dax() {
        // BLANK + 1 = 1
        assert_eq!(DaxValue::Blank.dax_add(&DaxValue::Integer(1)), DaxValue::Integer(1));
        // BLANK & "a" = "a"
        assert_eq!(format!("{}{}", DaxValue::Blank.as_display_string(), "a"), "a");
        // BLANK = 0 is TRUE (loose equality)
        assert!(DaxValue::Blank.dax_equals(&DaxValue::Integer(0)));
        // BLANK == 0 is FALSE (strict equality never matches BLANK)
        assert!(!DaxValue::Blank.strict_equals(&DaxValue::Integer(0)));
    }

    #[test]
    fn datetime_arithmetic_and_serial_roundtrip() {
        let d = functions::parse_iso_to_serial("2024-03-01").unwrap();
        let dt = DaxValue::DateTime(d);
        // DateTime + 1 -> next day
        let next = dt.as_date_serial().unwrap() + 1.0;
        assert_eq!(functions::serial_to_iso(next), "2024-03-02");
        // DateTime - DateTime -> Decimal days
        let d2 = functions::parse_iso_to_serial("2024-03-10").unwrap();
        let days = d2 - d;
        assert!((days - 9.0).abs() < 1e-9);
        // Round trip through JSON stays an ISO date (time = 0)
        assert_eq!(dt.to_json(), JsonValue::String("2024-03-01".to_string()));
    }

    #[test]
    fn datetime_with_time_renders_iso_datetime_in_json() {
        let serial = functions::parse_iso_to_serial("2024-03-01T13:30:00").unwrap();
        let dt = DaxValue::DateTime(serial);
        assert_eq!(dt.to_json(), JsonValue::String("2024-03-01T13:30:00".to_string()));
    }

    #[test]
    fn value_key_unifies_numeric_representations_for_filters() {
        assert_eq!(DaxValue::Integer(2024).value_key(), DaxValue::Decimal(2024.0).value_key());
        // Texto "2024" não é o número 2024 (era o bug do canonical_key).
        assert_ne!(DaxValue::Text("2024".into()).value_key(), DaxValue::Integer(2024).value_key());
        assert_ne!(DaxValue::Text("2024".into()).value_key(), DaxValue::DateTime(2024.0).value_key());
        assert_eq!(DaxValue::Text(" Ana ".into()).value_key(), DaxValue::Text("ana".into()).value_key());
        // Valores de filtro chegam como JSON e são convertidos pelo tipo da coluna.
        let a = DaxValue::from_json_as(&JsonValue::from("2024-03-01"), Some(ColumnType::Date)).value_key();
        let b = DaxValue::DateTime(functions::parse_iso_to_serial("2024-03-01").unwrap()).value_key();
        assert_eq!(a, b);
        let n = DaxValue::from_json_as(&JsonValue::from("2024"), Some(ColumnType::Integer)).value_key();
        assert_eq!(n, DaxValue::Integer(2024).value_key());
    }

    #[test]
    fn currency_from_json_rounds_to_4_decimals() {
        let v = DaxValue::from_json_as(&JsonValue::from(10.123456), Some(ColumnType::Currency));
        match v {
            DaxValue::Currency(c) => assert_eq!(c, 101_235), // rounds 10.123456 -> 10.1235
            other => panic!("expected Currency, got {:?}", other),
        }
    }

    #[test]
    fn column_type_inference_from_sync_payload() {
        let raw_rows = vec![
            serde_json::json!({"Qtd": 1, "Valor": 10.5, "Data": "2024-01-01"}).as_object().unwrap().clone(),
            serde_json::json!({"Qtd": 2, "Valor": 20.0, "Data": "2024-01-02"}).as_object().unwrap().clone(),
        ];
        let tbl = DaxTableData::from_json_rows_typed(
            "t",
            vec!["Qtd".into(), "Valor".into(), "Data".into()],
            &raw_rows,
            &[],
        );
        assert!(matches!(tbl.rows[0][tbl.get_col_idx("Qtd").unwrap()], DaxValue::Integer(1)));
        assert!(matches!(tbl.rows[0][tbl.get_col_idx("Valor").unwrap()], DaxValue::Decimal(_)));
        assert!(matches!(tbl.rows[0][tbl.get_col_idx("Data").unwrap()], DaxValue::DateTime(_)));
    }
}

#[cfg(test)]
mod propagation_tests {
    use super::*;
    use serde_json::json;

    fn rows(cols: &[&str], data: &[&[serde_json::Value]]) -> Vec<serde_json::Map<String, JsonValue>> {
        data.iter()
            .map(|r| cols.iter().zip(r.iter()).map(|(c, v)| (c.to_string(), v.clone())).collect())
            .collect()
    }

    /// Floco de neve: f_Vendas -> d_Produto -> d_Categoria. Com filtro em
    /// d_Categoria E em d_Produto, a ordem de processamento vinha da iteração
    /// de HashMap (semente aleatória): se d_Produto saía primeiro, a aresta
    /// Produto->Vendas era marcada como usada e o filtro de Categoria, ao chegar
    /// depois em d_Produto, nunca descia até a fato.
    fn snowflake() -> DaxModel {
        let mut m = DaxModel::new();
        m.sync_from_payload(DaxModelSyncPayload { functions: vec![],
            tables: vec![
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None,
                    name: "d_Categoria".into(),
                    columns: vec!["CatID".into(), "Nome".into()],
                    rows: rows(&["CatID", "Nome"], &[&[json!(1), json!("A")], &[json!(2), json!("B")]]),
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None,
                    name: "d_Produto".into(),
                    columns: vec!["ProdID".into(), "CatID".into(), "Cor".into()],
                    rows: rows(
                        &["ProdID", "CatID", "Cor"],
                        &[
                            &[json!(10), json!(1), json!("azul")],
                            &[json!(11), json!(2), json!("azul")],
                            &[json!(12), json!(1), json!("verde")],
                        ],
                    ),
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None,
                    name: "f_Vendas".into(),
                    columns: vec!["ProdID".into(), "Valor".into()],
                    rows: rows(
                        &["ProdID", "Valor"],
                        &[&[json!(10), json!(1)], &[json!(11), json!(10)], &[json!(12), json!(100)]],
                    ),
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
            ],
            relationships: vec![
                DaxRelationshipInput {
                    from_table: "f_Vendas".into(),
                    from_column: "ProdID".into(),
                    to_table: "d_Produto".into(),
                    to_column: "ProdID".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
                DaxRelationshipInput {
                    from_table: "d_Produto".into(),
                    from_column: "CatID".into(),
                    to_table: "d_Categoria".into(),
                    to_column: "CatID".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
            ],
            measures: vec![],
        });
        m
    }

    #[test]
    fn snowflake_propagation_is_order_independent() {
        for _ in 0..64 {
            let model = snowflake();
            let ctx = build_filter_context(
                &[
                    NativeFilterInput { table_id: "d_Categoria".into(), column: "Nome".into(), values: vec![json!("A")], ..Default::default() },
                    NativeFilterInput { table_id: "d_Produto".into(), column: "Cor".into(), values: vec![json!("azul")], ..Default::default() },
                ],
                &model,
            );
            // Só o produto 10 é categoria A e azul.
            let v = model.evaluate_dax("SUM(f_Vendas[Valor])", &ctx).unwrap();
            assert_eq!(v, DaxValue::Integer(1));
        }
    }

    /// Bug #3b (v0.12-D): reproduz o cenário do Luis — dCalendario e
    /// fAberturas acabam com DOIS relacionamentos ATIVOS ao mesmo tempo
    /// (ex.: Data<->Data e Mês/Ano<->Mês/Ano), estado que uma versão
    /// antiga do app deixava salvar. Sem o dedupe por par de tabelas, os
    /// dois propagavam filtro simultaneamente e a interseção zerava o
    /// total sempre que o mês filtrado tinha uma data que não batia
    /// exatamente nos dois relacionamentos ao mesmo tempo (aqui: nenhum
    /// filtro aplicado já deveria somar tudo, e soma mesmo assim).
    #[test]
    fn duplicate_active_relationships_same_pair_do_not_zero_the_total() {
        let mut model = DaxModel::new();
        model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
            tables: vec![
                DaxTableInput {
                    calculation_group: None, column_format_strings: Default::default(), duckdb_table: None,
                    name: "dCalendario".into(),
                    columns: vec!["Data".into(), "MesAno".into()],
                    rows: rows(
                        &["Data", "MesAno"],
                        &[
                            &[json!("2026-01-01"), json!("Jan/2026")],
                            &[json!("2026-02-01"), json!("Fev/2026")],
                        ],
                    ),
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new(),
                },
                DaxTableInput {
                    calculation_group: None, column_format_strings: Default::default(), duckdb_table: None,
                    name: "fAberturas".into(),
                    columns: vec!["Data".into(), "MesAno".into(), "Valor".into()],
                    rows: rows(
                        &["Data", "MesAno", "Valor"],
                        &[
                            &[json!("2026-01-01"), json!("Jan/2026"), json!(100)],
                            &[json!("2026-02-01"), json!("Fev/2026"), json!(200)],
                        ],
                    ),
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new(),
                },
            ],
            // Dois relacionamentos ATIVOS no mesmo par (dCalendario<->fAberturas),
            // por colunas diferentes — exatamente o estado relatado pelo Luis.
            relationships: vec![
                DaxRelationshipInput {
                    from_table: "dCalendario".into(), from_column: "Data".into(),
                    to_table: "fAberturas".into(), to_column: "Data".into(),
                    cross_filter_direction: "single".into(), is_active: true, cardinality: "1:N".into(), },
                DaxRelationshipInput {
                    from_table: "dCalendario".into(), from_column: "MesAno".into(),
                    to_table: "fAberturas".into(), to_column: "MesAno".into(),
                    cross_filter_direction: "single".into(), is_active: true, cardinality: "1:N".into(), },
            ],
            measures: vec![],
        });

        let ctx = build_filter_context(&[], &model);
        let v = model.evaluate_dax("SUM(fAberturas[Valor])", &ctx).unwrap();
        // Sem filtro nenhum, a soma tem de ser o total real (300), nunca
        // BLANK/0 por conta da interseção dos dois relacionamentos ativos.
        assert_eq!(v, DaxValue::Integer(300));

        // Com filtro de mês em dCalendario, só o 1º relacionamento (Data)
        // propaga (o 2º foi deduplicado) — resultado determinístico e
        // igual ao que o 1º relacionamento sozinho produziria.
        let ctx_filtered = build_filter_context(
            &[NativeFilterInput { table_id: "dCalendario".into(), column: "Data".into(), values: vec![json!("2026-01-01")], ..Default::default() }],
            &model,
        );
        let v_filtered = model.evaluate_dax("SUM(fAberturas[Valor])", &ctx_filtered).unwrap();
        assert_eq!(v_filtered, DaxValue::Integer(100));
    }

    /// v0.12.1: reproduz os dados reais do Luis (dCalendario com
    /// Mês/Ano repetido — 2 datas por mês —, fAberturas com Data e
    /// Mês/Ano únicos por mês) para os três cenários relatados ao
    /// editar cardinalidade/direção pelo modal de relacionamento.
    fn rhino_model(relationships: Vec<DaxRelationshipInput>) -> DaxModel {
        let months = [
            ("Abr", "04", 124_941.54_f64),
            ("Mai", "05", 118_459.22),
            ("Jun", "06", 190_707.83),
            ("Jul", "07", 180_049.76),
            ("Ago", "08", 62_699.87),
            ("Set", "09", 114_336.68),
            ("Out", "10", 149_610.66),
            ("Nov", "11", 184_830.0),
        ];

        let mut calendar_rows: Vec<serde_json::Map<String, JsonValue>> = Vec::new();
        for (name, mm, _) in months.iter() {
            for day in ["01", "15"] {
                let mut row = serde_json::Map::new();
                row.insert("Data".into(), json!(format!("2026-{mm}-{day}")));
                row.insert("MesAno".into(), json!(format!("{name}/2026")));
                calendar_rows.push(row);
            }
        }

        let mut aberturas_rows: Vec<serde_json::Map<String, JsonValue>> = Vec::new();
        for (name, mm, valor) in months.iter() {
            let mut row = serde_json::Map::new();
            row.insert("Data".into(), json!(format!("2026-{mm}-01")));
            row.insert("MesAno".into(), json!(format!("{name}/2026")));
            row.insert("Valor".into(), json!(valor));
            aberturas_rows.push(row);
        }

        let mut m = DaxModel::new();
        m.sync_from_payload(DaxModelSyncPayload { functions: vec![],
            tables: vec![
                DaxTableInput {
                    calculation_group: None, column_format_strings: Default::default(), duckdb_table: None,
                    name: "dCalendario".into(),
                    columns: vec!["Data".into(), "MesAno".into()],
                    rows: calendar_rows,
                    column_types: vec![], sort_by_columns: Default::default(), is_calculated: false,
                    expression: None, calculated_columns: ::std::collections::HashMap::new(),
                },
                DaxTableInput {
                    calculation_group: None, column_format_strings: Default::default(), duckdb_table: None,
                    name: "fAberturas".into(),
                    columns: vec!["Data".into(), "MesAno".into(), "Valor".into()],
                    rows: aberturas_rows,
                    column_types: vec![], sort_by_columns: Default::default(), is_calculated: false,
                    expression: None, calculated_columns: ::std::collections::HashMap::new(),
                },
            ],
            relationships,
            measures: vec![],
        });
        m
    }

    fn assert_close(v: DaxValue, expected: f64) {
        match v {
            DaxValue::Decimal(x) => assert!((x - expected).abs() < 0.01, "esperado {expected}, obtido {x}"),
            DaxValue::Integer(x) => assert!(((x as f64) - expected).abs() < 0.01, "esperado {expected}, obtido {x}"),
            DaxValue::Currency(c) => assert!(((c as f64) / 10_000.0 - expected).abs() < 0.01, "esperado {expected}, obtido {c}"),
            other => panic!("esperado número ~{expected}, obtido {other:?}"),
        }
    }

    /// (1) dCalendario[Mês/Ano] -> fAberturas[Mês/Ano], N:1, direção Ambas:
    /// filtrar dCalendario[Mês/Ano]='Nov/2026' dá SUM(fAberturas[Valor]) = 184830
    /// (o "para" é o lado 1 de verdade — fAberturas[Mês/Ano] é único — e a
    /// direção "both" é o que deixa o filtro ir de dCalendario até fAberturas).
    #[test]
    fn rhino_calendario_mesano_n1_both_filters_aberturas() {
        let model = rhino_model(vec![DaxRelationshipInput {
            from_table: "dCalendario".into(), from_column: "MesAno".into(),
            to_table: "fAberturas".into(), to_column: "MesAno".into(),
            cross_filter_direction: "both".into(), is_active: true, cardinality: "N:1".into(),
        }]);
        let ctx = build_filter_context(
            &[NativeFilterInput { table_id: "dCalendario".into(), column: "MesAno".into(), values: vec![json!("Nov/2026")], ..Default::default() }],
            &model,
        );
        let v = model.evaluate_dax("SUM(fAberturas[Valor])", &ctx).unwrap();
        assert_close(v, 184_830.0);
    }

    /// (2) Bug novo do Luis: fAberturas[Mês/Ano] -> dCalendario[Mês/Ano],
    /// N:1, direção Única. dCalendario[Mês/Ano] NÃO é único (2 datas por
    /// mês), mas a cardinalidade N:1 declara `to_table` (dCalendario) como
    /// o lado "1" mesmo assim — o motor tem de HONRAR essa declaração (não
    /// inverter em silêncio), então o filtro em dCalendario[Mês/Ano] ainda
    /// propaga (dimensão -> fato é incondicional) e dá 184830, não o total
    /// cheio (1.125.635,56) que o bug produzia antes.
    #[test]
    fn rhino_aberturas_to_calendario_n1_single_still_filters_via_declared_side() {
        let model = rhino_model(vec![DaxRelationshipInput {
            from_table: "fAberturas".into(), from_column: "MesAno".into(),
            to_table: "dCalendario".into(), to_column: "MesAno".into(),
            cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into(),
        }]);
        let ctx = build_filter_context(
            &[NativeFilterInput { table_id: "dCalendario".into(), column: "MesAno".into(), values: vec![json!("Nov/2026")], ..Default::default() }],
            &model,
        );
        let v = model.evaluate_dax("SUM(fAberturas[Valor])", &ctx).unwrap();
        assert_close(v, 184_830.0);
    }

    /// (3) Relacionamento 1:1 fAberturas[Data] <-> dCalendario[Data]: o
    /// Power BI propaga filtro SEMPRE nos dois sentidos para 1:1, mesmo
    /// com direção "Única" declarada. Confere os dois sentidos.
    #[test]
    fn rhino_one_to_one_data_filters_both_directions() {
        let model = rhino_model(vec![DaxRelationshipInput {
            from_table: "fAberturas".into(), from_column: "Data".into(),
            to_table: "dCalendario".into(), to_column: "Data".into(),
            cross_filter_direction: "single".into(), is_active: true, cardinality: "1:1".into(),
        }]);

        // dCalendario -> fAberturas (via Mês/Ano no calendário, Data é a chave 1:1).
        let ctx = build_filter_context(
            &[NativeFilterInput { table_id: "dCalendario".into(), column: "MesAno".into(), values: vec![json!("Nov/2026")], ..Default::default() }],
            &model,
        );
        let v = model.evaluate_dax("SUM(fAberturas[Valor])", &ctx).unwrap();
        assert_close(v, 184_830.0);

        // fAberturas -> dCalendario (sentido contrário, só existe para 1:1
        // porque a direção declarada é "single"): filtrando fAberturas por
        // Nov/2026, só a linha 2026-11-01 do calendário deve sobrar.
        let ctx_rev = build_filter_context(
            &[NativeFilterInput { table_id: "fAberturas".into(), column: "MesAno".into(), values: vec![json!("Nov/2026")], ..Default::default() }],
            &model,
        );
        let rows = model.get_visible_row_indices("dCalendario", &ctx_rev);
        assert_eq!(rows.len(), 1, "esperava só a linha 2026-11-01 do calendário, obteve {} linhas", rows.len());
    }
}

#[cfg(test)]
mod bench_tests {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    /// 200k-row fact with 3 dimensions, SUM filtered by 2 dimension columns.
    /// Not a true before/after (the untyped `DaxValue::Number`/`String`-keyed
    /// filter representation this PR replaces no longer exists on this
    /// branch to compare against), but gives a concrete number for the typed
    /// `DaxValue` + `ValueKey` path. Run with:
    /// `cargo test --lib bench_200k -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_200k_fact_sum_with_two_dimension_filters() {
        const DIM_ROWS: i64 = 1000;
        const FACT_ROWS: i64 = 200_000;

        let dim_rows = |col: &str| -> Vec<serde_json::Map<String, JsonValue>> {
            (0..DIM_ROWS)
                .map(|i| {
                    let mut m = serde_json::Map::new();
                    m.insert("Id".into(), json!(i));
                    m.insert(col.into(), json!(format!("{}-{}", col, i % 50)));
                    m
                })
                .collect()
        };

        let fact_rows: Vec<serde_json::Map<String, JsonValue>> = (0..FACT_ROWS)
            .map(|i| {
                let mut m = serde_json::Map::new();
                m.insert("Dim1Id".into(), json!(i % DIM_ROWS));
                m.insert("Dim2Id".into(), json!((i * 7) % DIM_ROWS));
                m.insert("Dim3Id".into(), json!((i * 13) % DIM_ROWS));
                m.insert("Valor".into(), json!((i % 1000) as f64 * 1.5));
                m
            })
            .collect();

        let mut model = DaxModel::new();
        model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
            tables: vec![
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None, name: "Dim1".into(), columns: vec!["Id".into(), "Grupo1".into()], rows: dim_rows("Grupo1"), column_types: vec![], sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new()  },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None, name: "Dim2".into(), columns: vec!["Id".into(), "Grupo2".into()], rows: dim_rows("Grupo2"), column_types: vec![], sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new()  },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None, name: "Dim3".into(), columns: vec!["Id".into(), "Grupo3".into()], rows: dim_rows("Grupo3"), column_types: vec![], sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new()  },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None,
                    name: "Fato".into(),
                    columns: vec!["Dim1Id".into(), "Dim2Id".into(), "Dim3Id".into(), "Valor".into()],
                    rows: fact_rows,
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
            ],
            relationships: vec![
                DaxRelationshipInput { from_table: "Fato".into(), from_column: "Dim1Id".into(), to_table: "Dim1".into(), to_column: "Id".into(), cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into() },
                DaxRelationshipInput { from_table: "Fato".into(), from_column: "Dim2Id".into(), to_table: "Dim2".into(), to_column: "Id".into(), cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into() },
                DaxRelationshipInput { from_table: "Fato".into(), from_column: "Dim3Id".into(), to_table: "Dim3".into(), to_column: "Id".into(), cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into() },
            ],
            measures: vec![],
        });

        let ctx = build_filter_context(
            &[
                NativeFilterInput { table_id: "Dim1".into(), column: "Grupo1".into(), values: vec![json!("Grupo1-7")], ..Default::default() },
                NativeFilterInput { table_id: "Dim2".into(), column: "Grupo2".into(), values: vec![json!("Grupo2-49")], ..Default::default() }, // i%50==7 => (7i)%50==49: resultado não vazio
            ],
            &model,
        );

        const ITERS: u32 = 20;
        let t0 = Instant::now();
        let mut last = DaxValue::Blank;
        for _ in 0..ITERS {
            last = model.evaluate_dax("SUM(Fato[Valor])", &ctx).unwrap();
        }
        let elapsed = t0.elapsed();
        println!(
            "bench_200k: {} rows fato, 3 dims, SUM + 2 filters: {:.3} ms/query (avg of {}) -> {:?}",
            FACT_ROWS,
            elapsed.as_secs_f64() * 1000.0 / ITERS as f64,
            ITERS,
            last
        );
        assert!(!last.is_blank(), "o benchmark deve medir um filtro com linhas visíveis");
    }
}
