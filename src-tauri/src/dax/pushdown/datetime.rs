//! v0.14 Frente H (Pushdown 2, round 2 — partes de data): single, tested
//! conversion between the DAX/Excel serial date epoch (1899-12-30 = day 0,
//! fractional part = time of day — the same convention
//! `dax::functions::civil_to_serial`/`serial_to_civil` use, and that
//! `duckdb_load::value_ref_to_dax`/`SERIAL_EPOCH_OFFSET_DAYS` already apply
//! when reading a `Date32`/`Timestamp` DuckDB value into a `DaxValue`) and
//! DuckDB SQL. Pushdown never approximates a date: a literal for a
//! `between`/`CALCULATE` filter on a Date column, or the EXTRACT'd part
//! used to group by Year/Quarter/Month/Day, both go through this module
//! so the SQL and the generic DAX engine agree bit for bit, including on
//! dates before 1900 (negative DAX serials).

use super::super::functions;

/// Days between 1899-12-30 (DAX/Excel serial 0) and 1970-01-01 (the Unix
/// epoch `TO_TIMESTAMP`/`EXTRACT(EPOCH FROM ...)` use) — same constant as
/// `duckdb_load::SERIAL_EPOCH_OFFSET_DAYS` and
/// `functions::SERIAL_EPOCH_OFFSET_DAYS` (both private to their own
/// modules; kept in sync by the shared doc comment, not by a `pub` link,
/// since none of the three modules otherwise depend on each other).
const SERIAL_EPOCH_OFFSET_DAYS: f64 = 25_569.0;

/// A SQL expression evaluating to the same instant as `serial` (a
/// DAX/Excel serial number), comparable directly against any DATE/TIMESTAMP
/// column — DuckDB implicitly promotes DATE to midnight TIMESTAMP in a
/// comparison. `TO_TIMESTAMP` is pure epoch-seconds arithmetic (no calendar
/// lookup), so this works the same before 1900 (negative epoch seconds) and
/// after year 9999 as `functions::civil_to_serial` does.
pub(super) fn serial_to_sql_literal(serial: f64) -> Result<String, String> {
    if !serial.is_finite() {
        return Err("serial de data não finito".to_string());
    }
    let epoch_seconds = (serial - SERIAL_EPOCH_OFFSET_DAYS) * 86_400.0;
    Ok(format!("TO_TIMESTAMP({})", epoch_seconds))
}

/// Parses a filter/literal JSON value for a Date column into a DAX serial —
/// the same two shapes `DaxValue::from_json_as(_, Some(ColumnType::Date))`
/// accepts: a raw serial number, or an ISO date/datetime string.
pub(super) fn json_to_date_serial(v: &serde_json::Value) -> Result<f64, String> {
    match v {
        serde_json::Value::Number(n) => n.as_f64().ok_or_else(|| "literal de data inválido".to_string()),
        serde_json::Value::String(s) => {
            functions::parse_iso_to_serial(s).ok_or_else(|| format!("literal de data inválido: '{}'", s))
        }
        _ => Err("literal de data inválido (esperava número ou string ISO)".to_string()),
    }
}

/// SQL expression for one DAX date-hierarchy part ("year"/"quarter"/
/// "month"/"day") of a DATE/TIMESTAMP column — matches
/// `query_planner::date_part_of`'s definition (`functions::serial_to_civil`,
/// the proleptic-Gregorian civil calendar) because DuckDB's `EXTRACT` uses
/// that same calendar for every representable date, including before 1900
/// (verified directly against a real DuckDB connection in
/// `pushdown::tests_differential`, not assumed). `None` for an unrecognized
/// part — the caller rejects rather than guessing.
pub(super) fn date_part_sql_expr(col_sql: &str, part: &str) -> Option<String> {
    let field = match part.to_ascii_lowercase().as_str() {
        "year" => "YEAR",
        "quarter" => "QUARTER",
        "month" => "MONTH",
        "day" => "DAY",
        _ => return None,
    };
    Some(format!("CAST(EXTRACT({} FROM {}) AS BIGINT)", field, col_sql))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_to_sql_literal_matches_civil_to_serial_round_trip() {
        // 2024-03-15 -> DAX serial via the SAME civil-calendar function the
        // generic engine uses, then the SQL literal's epoch-seconds math.
        // The expected epoch-seconds value (1_710_460_800) was independently
        // confirmed against a real DuckDB connection
        // (`EXTRACT(EPOCH FROM DATE '2024-03-15') = 1710460800.0`).
        let serial = functions::civil_to_serial(2024, 3, 15);
        assert_eq!(serial_to_sql_literal(serial).unwrap(), "TO_TIMESTAMP(1710460800)");
    }

    #[test]
    fn serial_to_sql_literal_before_1900_is_negative_epoch_seconds() {
        // Confirmed against a real DuckDB connection too:
        // `EXTRACT(EPOCH FROM DATE '1850-01-01') = -3786825600.0`.
        let serial = functions::civil_to_serial(1850, 1, 1);
        assert_eq!(serial_to_sql_literal(serial).unwrap(), "TO_TIMESTAMP(-3786825600)");
    }

    #[test]
    fn serial_to_sql_literal_rejects_non_finite() {
        assert!(serial_to_sql_literal(f64::NAN).is_err());
        assert!(serial_to_sql_literal(f64::INFINITY).is_err());
    }

    #[test]
    fn json_to_date_serial_accepts_number_and_iso_string() {
        assert_eq!(json_to_date_serial(&serde_json::json!(45000.0)).unwrap(), 45000.0);
        let from_iso = json_to_date_serial(&serde_json::json!("2024-03-15")).unwrap();
        assert_eq!(from_iso, functions::civil_to_serial(2024, 3, 15));
    }

    #[test]
    fn json_to_date_serial_rejects_garbage() {
        assert!(json_to_date_serial(&serde_json::json!(true)).is_err());
        assert!(json_to_date_serial(&serde_json::json!("not a date")).is_err());
    }

    #[test]
    fn date_part_sql_expr_known_parts() {
        assert_eq!(date_part_sql_expr("b0.\"Data\"", "year"), Some("CAST(EXTRACT(YEAR FROM b0.\"Data\") AS BIGINT)".to_string()));
        assert_eq!(date_part_sql_expr("b0.\"Data\"", "QUARTER"), Some("CAST(EXTRACT(QUARTER FROM b0.\"Data\") AS BIGINT)".to_string()));
        assert_eq!(date_part_sql_expr("b0.\"Data\"", "unknown"), None);
    }
}
