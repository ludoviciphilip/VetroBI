//! `GROUP BY` expression of the automatic date hierarchy: `EXTRACT` uses the
//! same proleptic Gregorian calendar as `functions::serial_to_civil`, also
//! before 1900.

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
    fn date_part_sql_expr_known_parts() {
        assert_eq!(date_part_sql_expr("b0.\"Data\"", "year"), Some("CAST(EXTRACT(YEAR FROM b0.\"Data\") AS BIGINT)".to_string()));
        assert_eq!(date_part_sql_expr("b0.\"Data\"", "QUARTER"), Some("CAST(EXTRACT(QUARTER FROM b0.\"Data\") AS BIGINT)".to_string()));
        assert_eq!(date_part_sql_expr("b0.\"Data\"", "unknown"), None);
    }
}
