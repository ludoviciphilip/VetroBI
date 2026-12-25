// SPDX-License-Identifier: 0BSD
//! The path choice, both ways, and parity of the shared `GROUP BY`.

use super::cost::SMALL_MODEL;
use crate::dax::query_planner::{
    execute_visual_query, execute_visual_query_forced, execute_visual_query_with_conn, NativeVisualQueryRequest,
};
use crate::dax::{DaxMeasureInput, DaxModel, DaxModelSyncPayload, DaxRelationshipInput, DaxTableInput};
use duckdb::Connection;

fn request(kind: &str, x: Option<&str>, y: &str) -> NativeVisualQueryRequest {
    NativeVisualQueryRequest {
        visual_id: "v".into(),
        visual_type: kind.into(),
        table_id: "fLanc".into(),
        x_axis_field: x.map(str::to_string),
        y_axis_fields: vec![y.to_string()],
        ..Default::default()
    }
}

/// Path taken by the automatic choice, after checking it returns the engine's
/// values.
fn chosen(rows: usize, req: &NativeVisualQueryRequest) -> (String, Option<String>) {
    let conn = Connection::open_in_memory().expect("duckdb");
    let model = super::bench_rhino::model(&conn, rows);
    let engine = execute_visual_query(&model, req).expect("engine");
    let via = execute_visual_query_with_conn(&model, req, Some(&conn)).expect("auto");
    assert_eq!(via.categories, engine.categories);
    for (a, b) in via.series.iter().zip(&engine.series) {
        for (x, y) in a.data.iter().zip(&b.data) {
            let (x, y) = (x.unwrap_or(f64::MIN), y.unwrap_or(f64::MIN));
            assert!((x - y).abs() <= 1e-9 * x.abs().max(y.abs()), "{x} != {y}");
        }
    }
    (via.engine, via.diagnostic)
}

/// More filters on one column than `GROUP BY` booleans: the cube groups by
/// the key and tests membership itself, with orphan and NULL keys, every
/// aggregate and a `DISTINCTCOUNT` (which keeps its own SQL column).
#[test]
fn grouping_by_the_filtered_key_matches_the_engine() {
    let conn = Connection::open_in_memory().expect("duckdb");
    conn.execute_batch(
        "CREATE TABLE d AS SELECT 'k' || i AS id, 'Nome ' || i AS nome FROM range(0, 8) t(i);
         CREATE TABLE f AS SELECT
           CASE WHEN i % 11 = 0 THEN NULL WHEN i % 13 = 0 THEN 'zz' ELSE 'K' || (i % 9) END AS id,
           CASE WHEN i % 7 = 0 THEN NULL ELSE (i % 5) - 2 END AS v
         FROM range(0, 400) t(i);",
    )
    .expect("seed");
    let mut inputs = Vec::new();
    let mut loaded = std::collections::HashMap::new();
    for (name, types) in [("d", ["text", "text"]), ("f", ["text", "integer"])] {
        let decl: Vec<Option<String>> = types.iter().map(|t| Some(t.to_string())).collect();
        let data = crate::dax::duckdb_load::load_table_from_duckdb(&conn, name, &decl).expect("load");
        loaded.insert(name.to_string(), (1u64, data));
        inputs.push(DaxTableInput {
            name: name.to_string(),
            column_types: decl,
            duckdb_table: Some(name.to_string()),
            ..Default::default()
        });
    }
    let bodies = ["SUM(f[v])", "AVERAGE(f[v])", "MIN(f[v])", "MAX(f[v])", "COUNT(f[v])", "COUNTROWS(f)", "DISTINCTCOUNT(f[v])"];
    let measures = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| DaxMeasureInput {
            name: format!("m{i}"),
            table_name: "f".into(),
            formula: format!("SUMX(VALUES(d[nome]), CALCULATE({body}) * 1)"),
            format_string: None,
        })
        .collect();
    let relationships = vec![DaxRelationshipInput {
        from_table: "f".into(),
        from_column: "id".into(),
        to_table: "d".into(),
        to_column: "id".into(),
        cross_filter_direction: "single".into(),
        is_active: true,
        cardinality: "N:1".into(),
    }];
    let mut model = DaxModel::new();
    model.sync_from_payload_with_duckdb(
        DaxModelSyncPayload { functions: vec![], tables: inputs, relationships, measures },
        loaded,
    );
    for (i, body) in bodies.iter().enumerate() {
        let mut req = request("card", None, &format!("m{i}"));
        req.table_id = "f".into();
        let engine = execute_visual_query(&model, &req).expect("engine");
        let via = execute_visual_query_forced(&model, &req, Some(&conn)).expect("forced");
        assert_eq!(via.engine, "duckdb", "{body}: {:?}", via.diagnostic);
        assert_eq!(via.series[0].data, engine.series[0].data, "{body}");
    }
}

#[test]
fn small_model_leaves_complex_measures_to_the_engine() {
    for req in [
        request("card", None, "Resultado"),
        request("column", Some("dEstrutura.Linha"), "DRE"),
        request("column", Some("dCalendario.MesAno"), "Margem"),
    ] {
        let (engine, why) = chosen(2_000, &req);
        assert_eq!(engine, "rust-native", "{:?}", req.y_axis_fields);
        assert!(why.unwrap_or_default().contains(SMALL_MODEL));
    }
}

#[test]
fn large_fact_sends_complex_measures_to_duckdb() {
    let (engine, why) = chosen(60_000, &request("card", None, "Resultado"));
    assert_eq!(engine, "duckdb", "{why:?}");
}

#[test]
fn small_model_keeps_plain_aggregations_on_duckdb() {
    let (engine, why) = chosen(2_000, &request("card", None, "Valor"));
    assert_eq!(engine, "duckdb", "{why:?}");
    let (engine, why) = chosen(2_000, &request("column", Some("dCategorias.Grupo"), "Valor"));
    assert_eq!(engine, "duckdb", "{why:?}");
}

#[test]
fn many_categories_send_a_small_model_to_duckdb() {
    let (engine, why) = chosen(2_000, &request("column", Some("dCalendario.Data"), "Margem"));
    assert_eq!(engine, "duckdb", "{why:?}");
}
