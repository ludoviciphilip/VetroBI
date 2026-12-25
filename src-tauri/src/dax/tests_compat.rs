// SPDX-License-Identifier: 0BSD
//! Engine-wide compatibility guarantees: no function panics on a bad argument
//! count, the registry matches what is dispatched, and CALCULATE never drops a
//! filter argument silently. Expected values are derived by hand from the model
//! below.

use super::*;
use serde_json::json;

/// f(ProdID, Qtd, Valor) -> p(ProdID, Cat); d(Data) calendar related to f[Data].
pub(crate) fn model() -> DaxModel {
    let rows = |v: serde_json::Value| -> Vec<serde_json::Map<String, serde_json::Value>> {
        v.as_array().unwrap().iter().map(|r| r.as_object().unwrap().clone()).collect()
    };
    let table = |name: &str, columns: &[&str], types: &[&str], data: serde_json::Value| DaxTableInput {
        name: name.into(),
        columns: columns.iter().map(|c| c.to_string()).collect(),
        column_types: types.iter().map(|c| Some(c.to_string())).collect(),
        rows: rows(data),
        calculation_group: None,
        column_format_strings: Default::default(),
        duckdb_table: None,
        sort_by_columns: Default::default(),
        is_calculated: false,
        expression: None,
        calculated_columns: Default::default(),
    };
    let rel = |from: &str, fc: &str, to: &str, tc: &str| DaxRelationshipInput {
        from_table: from.into(),
        from_column: fc.into(),
        to_table: to.into(),
        to_column: tc.into(),
        cross_filter_direction: "single".into(),
        is_active: true,
        cardinality: "N:1".into(),
    };
    let mut model = DaxModel::new();
    model.sync_from_payload(DaxModelSyncPayload {
        functions: vec![],
        tables: vec![
            // Tipo is the FIRST column on purpose: it is not unique.
            table("f", &["Tipo", "ProdID", "Qtd", "Data"], &["text", "number", "number", "date"], json!([
                {"Tipo": "E", "ProdID": 1, "Qtd": 1, "Data": "2024-01-10"},
                {"Tipo": "S", "ProdID": 1, "Qtd": 2, "Data": "2024-02-10"},
                {"Tipo": "E", "ProdID": 2, "Qtd": 4, "Data": "2024-03-10"},
                {"Tipo": "S", "ProdID": 3, "Qtd": 8, "Data": "2024-04-10"}
            ])),
            table("p", &["ProdID", "Cat", "Cor"], &["number", "text", "text"], json!([
                {"ProdID": 1, "Cat": "A", "Cor": "x"},
                {"ProdID": 2, "Cat": "A", "Cor": "y"},
                {"ProdID": 3, "Cat": "B", "Cor": "x"}
            ])),
            table("d", &["Data"], &["date"], json!([
                {"Data": "2024-01-10"}, {"Data": "2024-02-10"}, {"Data": "2024-03-10"}, {"Data": "2024-04-10"}
            ])),
        ],
        relationships: vec![rel("f", "ProdID", "p", "ProdID"), rel("f", "Data", "d", "Data")],
        measures: vec![DaxMeasureInput {
            name: "T".into(),
            table_name: "f".into(),
            formula: "SUM(f[Qtd])".into(),
            format_string: None,
        }],
    });
    model
}

fn eval(expr: &str) -> Result<DaxValue, String> {
    model().evaluate_dax(expr, &FilterContext::default())
}

#[track_caller]
fn num(expr: &str, expected: f64) {
    match eval(expr) {
        Ok(v) => assert_eq!(v.as_f64(), Some(expected), "{expr} -> {v:?}"),
        Err(e) => panic!("{expr} -> error: {e}"),
    }
}

#[track_caller]
fn refused(expr: &str) {
    if let Ok(v) = eval(expr) {
        panic!("{expr} must be refused, got {v:?}");
    }
}

/// Every registered function, called with 0, 1 and 2 arguments of several
/// shapes: an error is fine, a panic or "not implemented" is not.
#[test]
fn no_registered_function_panics_or_is_missing() {
    const ARGS: &[&str] = &["", "1", "\"a\"", "f[Qtd]", "f", "[T]", "f, f[Qtd]", "1, 2", "f[Qtd], 1", "d[Data], d[Data]", "BLANK(), BLANK()"];
    let model = model();
    let mut failures = Vec::new();
    for function in registry::FUNCTIONS {
        if function.kind & (registry::VISUAL | registry::CLAUSE | registry::QUERY) != 0 {
            continue;
        }
        for args in ARGS {
            let call = format!("{}({args})", function.name);
            for expr in [call.clone(), format!("COUNTROWS({call})"), format!("CALCULATE([T], {call})")] {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    model.evaluate_dax(&expr, &FilterContext::default())
                }));
                match outcome {
                    Err(_) => failures.push(format!("panic: {expr}")),
                    Ok(Err(e)) if e.contains("ainda não implementada") => failures.push(format!("missing: {expr}: {e}")),
                    _ => {}
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn registry_names_are_unique_and_unknown_calls_are_errors() {
    let mut seen = std::collections::HashSet::new();
    for function in registry::FUNCTIONS {
        assert!(seen.insert(function.name), "duplicate {}", function.name);
        assert_eq!(function.name, function.name.to_uppercase());
    }
    assert!(eval("ISERROR()").unwrap_err().contains("ISERROR"));
    assert!(eval("ABS()").is_err());
    assert!(eval("NOPE(1)").unwrap_err().contains("NOPE"));
}

#[test]
fn unsupported_calculate_arguments_are_errors_not_ignored() {
    refused("CALCULATE([T], NOPE(p[Cat]))");
    refused("CALCULATE([T], GENERATEALL)");
    refused("CALCULATE([T], 1)");
    refused("CALCULATE([T], TRUE())");
    refused("CALCULATE([T], nope[Cat] = \"A\")");
    refused("CALCULATE([T], p[Nope] = \"A\")");
    refused("CALCULATE([T], p[Cat] = \"A\" || f[Qtd] = 1)");
    refused("CALCULATE([T], [T] > 1)");
    refused("CALCULATE([T], REMOVEFILTERS(1))");
    refused("CALCULATE([T], ALLEXCEPT(p, d[Data]))");
}

#[test]
fn boolean_filters_wrapped_in_functions_apply() {
    // Qtd 15 total; Cat A = 7, B = 8.
    num("CALCULATE([T], NOT(p[Cat] = \"A\"))", 8.0);
    num("CALCULATE([T], ISBLANK(p[Cat]))", 0.0);
    num("CALCULATE([T], p[Cat] IN VALUES(p[Cat]))", 15.0);
}

#[test]
fn several_filters_on_one_column_intersect() {
    num("CALCULATE([T], f[Qtd] > 1, f[Qtd] < 8)", 6.0);
    num("CALCULATE([T], p[Cat] = \"A\", p[Cat] = \"B\")", 0.0);
    // Filter order does not matter against a modifier on the same column.
    num("CALCULATE(CALCULATE([T], p[Cat] = \"A\", ALL(p)), p[Cat] = \"B\")", 7.0);
    num("CALCULATE(CALCULATE([T], ALL(p), p[Cat] = \"A\"), p[Cat] = \"B\")", 7.0);
    num("CALCULATE(CALCULATE([T], KEEPFILTERS(p[Cat] = \"A\")), p[Cat] = \"B\")", 0.0);
}

#[test]
fn multi_column_predicate_filters_the_combination() {
    // (A,y) -> ProdID 2 (4) plus (B,x) -> ProdID 3 (8).
    num("CALCULATE([T], p[Cat] = \"B\" || p[Cor] = \"y\")", 12.0);
}

#[test]
fn table_filters_use_the_whole_row() {
    // Tipo "E" rows are 1 + 4; filtering only the first column would be fine,
    // but Qtd > 1 selects (S,2), (E,4), (S,8) = 14, not every E/S row.
    num("CALCULATE([T], FILTER(f, f[Qtd] > 1))", 14.0);
    num("CALCULATE([T], FILTER(ALL(f), f[Qtd] > 4))", 8.0);
    num("CALCULATE(CALCULATE([T], FILTER(ALL(f), f[Qtd] > 4)), p[Cat] = \"A\")", 8.0);
}

#[test]
fn all_of_the_fact_table_removes_dimension_filters() {
    // ALL(f) clears the expanded table: f plus p and d.
    num("CALCULATE(CALCULATE([T], ALL(f)), p[Cat] = \"A\")", 15.0);
    num("CALCULATE(CALCULATE([T], ALLEXCEPT(f, p[Cat])), p[Cat] = \"A\", f[Tipo] = \"E\")", 7.0);
    num("CALCULATE(CALCULATE([T], ALLCROSSFILTERED(f)), p[Cat] = \"A\")", 15.0);
    num("CALCULATE(CALCULATE([T], ALLNOBLANKROW(p)), p[Cat] = \"A\")", 15.0);
}

#[test]
fn total_to_date_accepts_year_end_literal() {
    // Fiscal year ending 29 February: 2024-01-10 and 02-10 belong to the same year.
    num("CALCULATE(TOTALYTD([T], d[Data], \"02-29\"), d[Data] = DATE(2024, 2, 10))", 3.0);
    refused("CALCULATE([T], ENDOFYEAR(d[Data], \"06-30\"))");
}

#[test]
fn set_functions_use_every_argument() {
    num("COUNTROWS(UNION(VALUES(p[Cat]), VALUES(p[Cat]), VALUES(p[Cat])))", 6.0);
    num("COUNTROWS(CROSSJOIN(VALUES(p[Cat]), VALUES(p[Cor]), VALUES(f[Tipo])))", 8.0);
    // Cat A has two products; the second key breaks the tie.
    num("COUNTROWS(TOPN(1, p, p[Cat], ASC, p[ProdID], ASC))", 1.0);
}

#[test]
fn single_value_tables_work_as_scalars() {
    num("CALCULATE(VALUES(p[ProdID]), p[Cat] = \"B\")", 3.0);
    refused("VALUES(p[ProdID])");
}

/// The UI catalog is generated from the registry; `UPDATE_DAX_CATALOG=1
/// cargo test --lib ui_catalog` rewrites it.
#[test]
fn ui_catalog_matches_registry() {
    let mut functions: Vec<_> = registry::FUNCTIONS.iter().collect();
    functions.sort_by_key(|f| f.name);
    let kinds = [
        (registry::SCALAR, "scalar"),
        (registry::TABLE, "table"),
        (registry::MODIFIER, "modifier"),
        (registry::CLAUSE, "clause"),
        (registry::VISUAL, "visual"),
        (registry::QUERY, "query"),
    ];
    let entries: Vec<String> = functions
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "kinds": kinds.iter().filter(|(bit, _)| f.kind & bit != 0).map(|(_, k)| *k).collect::<Vec<_>>(),
                "limitation": f.limitation,
            })
            .to_string()
        })
        .collect();
    let expected = format!("[\n{}\n]\n", entries.join(",\n"));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/data/daxEngineFunctions.json");
    if std::env::var("UPDATE_DAX_CATALOG").as_deref() == Ok("1") {
        std::fs::write(&path, &expected).unwrap();
    }
    let actual = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(actual == expected, "src/data/daxEngineFunctions.json diverge do motor; rode com UPDATE_DAX_CATALOG=1");
}
