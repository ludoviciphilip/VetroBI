// SPDX-License-Identifier: 0BSD
//! Release bench shaped like a real finance report: a fact of 1M rows,
//! categories, a calendar, a disconnected statement table and the same measure
//! shapes (chains over `SUMX`, nested `CALCULATE`, `SUMX(VALUES(month))`,
//! `SWITCH` over a structure line). One case per process so the peak RSS is
//! its own:
//! `VETROBI_BENCH_CASE=1 cargo test --release --lib bench_finance -- --ignored --nocapture`
//! Only uses APIs that exist on the previous release branch, so the same file
//! measures "before".

use super::super::query_planner::{execute_visual_query_with_conn, NativeVisualQueryRequest};
use super::super::{duckdb_load, DaxMeasureInput, DaxModel, DaxModelSyncPayload, DaxRelationshipInput, DaxTableInput};
use duckdb::Connection;
use std::collections::HashMap;
use std::time::Instant;

const ROWS: usize = 1_000_000;

const MEASURES: &[(&str, &str)] = &[
    ("Valor Assinado", r#"SUMX(fLanc, fLanc[Valor] * IF(fLanc[Tipo] == "Entrada", 1, -1))"#),
    ("Resultado", r#"CALCULATE([Valor Assinado], dCategorias[DRE] == "Sim")"#),
    ("Faturamento", r#"CALCULATE([Resultado], dCategorias[Grupo] = "Receita")"#),
    ("Comissao", r#"CALCULATE([Resultado] * 0.1, dCategorias[Categoria] == "Receita")"#),
    ("Imposto", r#"CALCULATE([Resultado] * 0.1, dCategorias[Categoria] == "Receita")"#),
    ("Margem", r#"CALCULATE([Resultado] - [Comissao] - [Imposto], dCategorias[Grupo] IN {"Receita", "Custos"})"#),
    (
        "Gestao",
        r#"SUMX(VALUES(dCalendario[MesAno]),
            VAR _fat = [Faturamento]
            VAR _taxa = SWITCH(TRUE(), _fat <= 150000, 0.02, _fat <= 250000, 0.025, 0.03)
            RETURN [Margem] * _taxa)"#,
    ),
    (
        "DRE",
        r#"VAR _linha = SELECTEDVALUE(dEstrutura[Linha], "Resultado")
        VAR _rec = CALCULATE([Resultado], dCategorias[Grupo] = "Receita")
        VAR _imp = -[Imposto]
        VAR _com = -[Comissao]
        VAR _cv = CALCULATE([Resultado], dCategorias[Grupo] = "Custos")
        VAR _des = CALCULATE([Resultado], dCategorias[Grupo] = "Despesas")
        VAR _ges = -[Gestao]
        VAR _liq = _rec + _imp + _com
        RETURN SWITCH(_linha, "Receita", _rec, "Imposto", _imp, "Comissao", _com, "Liquida", _liq,
            "Custos", _cv, "Margem", _liq + _cv, "Despesas", _des, "Gestao", _ges,
            "Resultado", _liq + _cv + _des + _ges)"#,
    ),
];

fn vm_hwm_mb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb / 1024)
}

pub(super) fn model(conn: &Connection, rows: usize) -> DaxModel {
    conn.execute_batch(&format!(
        "CREATE TABLE dCategorias AS SELECT * FROM (VALUES
           ('Receita', 'Receita', 'Sim'), ('Fretes', 'Receita', 'Sim'), ('Diesel', 'Custos', 'Sim'),
           ('Pneus', 'Custos', 'Sim'), ('Salarios', 'Despesas', 'Sim'), ('Aluguel', 'Despesas', 'Sim'),
           ('Aporte', 'Outros', 'Nao')) t(Categoria, Grupo, DRE);
         CREATE TABLE dCalendario AS
           SELECT CAST(d AS DATE) AS Data, strftime(d, '%m/%Y') AS MesAno
           FROM range(DATE '2025-01-01', DATE '2027-01-01', INTERVAL 1 DAY) t(d);
         CREATE TABLE dEstrutura AS SELECT * FROM (VALUES ('Receita'), ('Imposto'), ('Comissao'),
           ('Liquida'), ('Custos'), ('Margem'), ('Despesas'), ('Gestao'), ('Resultado')) t(Linha);
         CREATE TABLE fLanc AS
           SELECT CAST(DATE '2025-01-01' + to_days(CAST(i % 730 AS INTEGER)) AS DATE) AS Data,
             ['Receita', 'Fretes', 'Diesel', 'Pneus', 'Salarios', 'Aluguel', 'Aporte'][1 + i % 7] AS Categoria,
             round(0.05 * (1 + i % 101), 2) AS Valor,
             CASE WHEN i % 7 IN (0, 1) THEN 'Entrada' ELSE 'Saida' END AS Tipo
           FROM range(0, {rows}) t(i);"
    ))
    .expect("seed");
    let tables: &[(&str, &[&str])] = &[
        ("dCategorias", &["text", "text", "text"]),
        ("dCalendario", &["date", "text"]),
        ("dEstrutura", &["text"]),
        ("fLanc", &["date", "text", "currency", "text"]),
    ];
    let mut inputs = Vec::new();
    let mut loaded = HashMap::new();
    for (name, types) in tables {
        let decl: Vec<Option<String>> = types.iter().map(|t| Some(t.to_string())).collect();
        let data = duckdb_load::load_table_from_duckdb(conn, name, &decl).expect("load");
        loaded.insert(name.to_lowercase(), (1u64, data));
        inputs.push(DaxTableInput {
            name: name.to_string(),
            column_types: decl,
            duckdb_table: Some(name.to_string()),
            ..Default::default()
        });
    }
    let rel = |fc: &str, to: &str, tc: &str| DaxRelationshipInput {
        from_table: "fLanc".into(),
        from_column: fc.into(),
        to_table: to.into(),
        to_column: tc.into(),
        cross_filter_direction: "single".into(),
        is_active: true,
        cardinality: "N:1".into(),
    };
    let relationships = vec![rel("Categoria", "dCategorias", "Categoria"), rel("Data", "dCalendario", "Data")];
    let measures = MEASURES
        .iter()
        .map(|(n, f)| DaxMeasureInput {
            name: n.to_string(),
            table_name: "fLanc".into(),
            formula: f.to_string(),
            format_string: None,
        })
        .collect();
    let mut model = DaxModel::new();
    model.sync_from_payload_with_duckdb(
        DaxModelSyncPayload { functions: vec![], tables: inputs, relationships, measures },
        loaded,
    );
    model
}

/// Engine against forced pushdown at several sizes, to set the limits in
/// `cost.rs`. Median of 5 runs after a warm-up; also checks the values.
/// `cargo test --release --lib calibrate_paths -- --ignored --nocapture`
#[test]
#[ignore]
fn calibrate_paths() {
    use super::super::query_planner::{execute_visual_query, execute_visual_query_forced};
    let cases: [(&str, Option<&str>, &[&str]); 11] = [
        ("card", None, &["Valor"]),
        ("column", Some("dCalendario.MesAno"), &["Valor"]),
        ("column", Some("dCategorias.Grupo"), &["Valor"]),
        ("column", Some("dCategorias.Grupo"), &["DRE"]),
        ("card", None, &["Valor Assinado"]),
        ("card", None, &["Resultado"]),
        ("card", None, &["Gestao"]),
        ("card", None, &["DRE"]),
        ("column", Some("dCalendario.MesAno"), &["Faturamento", "Margem", "Comissao", "Imposto"]),
        ("column", Some("dEstrutura.Linha"), &["DRE"]),
        ("column", Some("dCalendario.Data"), &["Margem"]),
    ];
    let median = |f: &dyn Fn()| {
        f();
        let mut ms: Vec<f64> = (0..5)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        ms[2]
    };
    for rows in [1_672, 5_000, 10_000, 20_000, 50_000, 100_000] {
        let conn = Connection::open_in_memory().expect("duckdb");
        let model = model(&conn, rows);
        for (kind, x, y) in cases {
            let req = NativeVisualQueryRequest {
                visual_id: "calib".into(),
                visual_type: kind.into(),
                table_id: "fLanc".into(),
                x_axis_field: x.map(str::to_string),
                y_axis_fields: y.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            };
            let engine = execute_visual_query(&model, &req).expect("engine");
            let forced = execute_visual_query_forced(&model, &req, Some(&conn)).expect("forced");
            assert_eq!(engine.categories, forced.categories);
            for (a, b) in engine.series.iter().zip(&forced.series) {
                for (p, q) in a.data.iter().zip(&b.data) {
                    let (p, q) = (p.unwrap_or(f64::NAN), q.unwrap_or(f64::NAN));
                    assert!(p == q || (p.is_nan() && q.is_nan()) || (p - q).abs() <= 1e-9 * p.abs().max(q.abs()));
                }
            }
            let auto = execute_visual_query_with_conn(&model, &req, Some(&conn)).expect("auto");
            let engine_ms = median(&|| drop(execute_visual_query(&model, &req).expect("engine")));
            let forced_ms = median(&|| drop(execute_visual_query_forced(&model, &req, Some(&conn)).expect("forced")));
            println!(
                "CALIB {rows} | {kind} {} {} | motor {engine_ms:.1} | {} {forced_ms:.1} | automático: {}",
                x.unwrap_or("-"),
                y.join("+"),
                forced.engine,
                auto.engine
            );
        }
    }
}

#[test]
#[ignore]
fn bench_finance_report_1_million_rows() {
    let case: usize = std::env::var("VETROBI_BENCH_CASE").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let cases: [(&str, &str, Option<&str>, &[&str]); 5] = [
        ("card Resultado", "card", None, &["Resultado"]),
        ("4 medidas por mês", "column", Some("dCalendario.MesAno"), &["Faturamento", "Margem", "Comissao", "Imposto"]),
        ("card Comissão Gestão", "card", None, &["Gestao"]),
        ("card DRE", "card", None, &["DRE"]),
        ("DRE por linha", "column", Some("dEstrutura.Linha"), &["DRE"]),
    ];
    let (label, kind, x, y) = cases[case - 1];
    let conn = Connection::open_in_memory().expect("duckdb");
    let t = Instant::now();
    let model = model(&conn, ROWS);
    println!("BENCH load {:.0} ms, VmHWM {} MB", t.elapsed().as_secs_f64() * 1000.0, vm_hwm_mb());
    let req = NativeVisualQueryRequest {
        visual_id: "bench".into(),
        visual_type: kind.into(),
        table_id: "fLanc".into(),
        x_axis_field: x.map(str::to_string),
        y_axis_fields: y.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    let t = Instant::now();
    let r = execute_visual_query_with_conn(&model, &req, Some(&conn)).expect("query");
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let values: Vec<Vec<f64>> = r
        .series
        .iter()
        .map(|s| s.data.iter().take(4).map(|v| (v.unwrap_or(f64::NAN) * 100.0).round() / 100.0).collect())
        .collect();
    println!(
        "BENCH case {case} '{label}': {} {ms:.0} ms, VmHWM {} MB, {} categories, {values:?}",
        r.engine,
        vm_hwm_mb(),
        r.categories.len()
    );
}
