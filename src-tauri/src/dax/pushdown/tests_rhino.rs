// SPDX-License-Identifier: 0BSD
//! Real-project parity and timing, `#[ignore]`d (needs a local copy): every
//! measure of the project behind `VETROBI_RHINO_COPY` as a card, without an
//! axis and by each axis the report uses. Every case runs on the engine, on
//! pushdown **forced** (parity) and on the **automatic** choice (parity, and
//! in release builds its time). `VETROBI_RHINO_ONLY=DRE,AV %` restricts the
//! measures. No project data lives in the repository.
//! `cargo test --release --lib rhino_real_pushdown -- --ignored --nocapture`

use super::*;
use crate::dax::query_planner::{execute_visual_query_forced, execute_visual_query_with_conn};
use crate::dax::{DaxMeasureInput, DaxModelSyncPayload, DaxRelationshipInput, DaxTableInput, NativeFilterInput};
use crate::engine::DuckDbStore;
use crate::pbi::pbip::open_pbip_project;

fn load() -> (DaxModel, DuckDbStore, Vec<String>) {
    let path = std::env::var("VETROBI_RHINO_COPY").expect("set VETROBI_RHINO_COPY to a copy of the .pbip");
    let db = DuckDbStore::new_in_memory().expect("duckdb");
    let summary = open_pbip_project(std::path::Path::new(&path), Some(&db)).expect("open copy");
    let measures: Vec<DaxMeasureInput> = summary
        .tables
        .iter()
        .flat_map(|t| {
            t.measures.iter().map(|m| DaxMeasureInput {
                name: m.name.clone(),
                table_name: t.name.clone(),
                formula: m.expression.clone(),
                format_string: None,
            })
        })
        .collect();
    let names = measures.iter().map(|m| m.name.clone()).collect();
    let mut tables = Vec::new();
    let mut loaded = HashMap::new();
    for t in &summary.loaded_tables {
        let types: Vec<Option<String>> = t.columns.iter().map(|c| Some(c.data_type.clone())).collect();
        println!("tabela {} {:?}", t.table_name, t.columns.iter().map(|c| (&c.name, &c.data_type)).collect::<Vec<_>>());
        let conn = db.connection().lock().expect("lock");
        let data = crate::dax::duckdb_load::load_table_from_duckdb(&conn, &t.table_name, &types).expect("load");
        println!("  {} linhas", data.rows.len());
        loaded.insert(t.table_name.to_lowercase(), (1u64, data));
        let sort_by_columns = summary
            .tables
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(&t.table_name))
            .map(|m| m.columns.iter().filter_map(|c| c.sort_by_column.clone().map(|s| (c.name.clone(), s))).collect())
            .unwrap_or_default();
        tables.push(DaxTableInput {
            name: t.table_name.clone(),
            column_types: types,
            duckdb_table: Some(t.table_name.clone()),
            sort_by_columns,
            ..Default::default()
        });
    }
    let relationships: Vec<DaxRelationshipInput> = summary
        .relationships
        .iter()
        .map(|r| DaxRelationshipInput {
            from_table: r.from_table.clone(),
            from_column: r.from_column.clone(),
            to_table: r.to_table.clone(),
            to_column: r.to_column.clone(),
            cross_filter_direction: r.cross_filter_direction.clone(),
            is_active: r.is_active,
            cardinality: r.cardinality.clone(),
        })
        .collect();
    for r in &relationships {
        println!(
            "rel {}[{}] -> {}[{}] {} {}",
            r.from_table, r.from_column, r.to_table, r.to_column, r.cross_filter_direction, r.cardinality
        );
    }
    let mut model = DaxModel::new();
    model.sync_from_payload_with_duckdb(
        DaxModelSyncPayload { functions: vec![], tables, relationships, measures },
        loaded,
    );
    (model, db, names)
}

fn close(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => (x.is_nan() && y.is_nan()) || x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()),
        (None, None) => true,
        _ => false,
    }
}

fn same(a: &NativeVisualQueryResult, b: &NativeVisualQueryResult) -> bool {
    a.categories == b.categories
        && a.category_keys == b.category_keys
        && a.series.len() == b.series.len()
        && a.series.iter().zip(&b.series).all(|(x, y)| {
            x.data.len() == y.data.len() && x.data.iter().zip(&y.data).all(|(p, q)| close(*p, *q))
        })
}

/// Most a wrong path choice may cost one visual.
const MAX_LOSS_MS: f64 = 50.0;

/// Result and median time of 3 runs: a single run on a busy desktop is noise.
fn timed(f: &dyn Fn() -> NativeVisualQueryResult) -> (NativeVisualQueryResult, f64) {
    let mut ms = Vec::with_capacity(3);
    let mut last = None;
    for _ in 0..3 {
        let t = Instant::now();
        last = Some(f());
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    ms.sort_by(f64::total_cmp);
    (last.expect("result"), ms[1])
}

#[test]
#[ignore]
fn rhino_real_pushdown_matches_the_engine_for_every_measure() {
    let (model, db, names) = load();
    println!("{} medidas", names.len());
    let conn = db.connection().lock().expect("lock");
    let base = model.tables.keys().find(|t| t.starts_with("flan")).expect("fact").clone();
    let base = model.tables[&base].name.clone();
    let year = model
        .get_table("dCalendario")
        .and_then(|t| t.get_col_idx("Ano").map(|c| t.rows[t.rows.len() / 2][c].to_json()))
        .expect("Ano");
    let year_filter = NativeFilterInput {
        table_id: "dCalendario".into(),
        column: "Ano".into(),
        values: vec![year],
        operator: None,
    };
    let axes: [(&str, Option<&str>); 8] = [
        ("card", None),
        ("sem eixo", None),
        ("Ano", Some("dCalendario.Ano")),
        ("Mes", Some("dCalendario.Mês")),
        ("Linha", Some("dEstrutura.Linha")),
        ("Categoria", Some("dCategorias.Categoria")),
        ("Descricao", Some("fLançamentos.Descrição")),
        ("Data", Some("dCalendario.Data")),
    ];
    let mut differences = Vec::new();
    let mut table = Vec::new();
    // Automatic choice against the engine: totals, and relevant cases lost.
    let (mut engine_total, mut auto_total) = (0.0, 0.0);
    let mut slower = Vec::new();
    let mut worst = 0.0f64;
    let only = std::env::var("VETROBI_RHINO_ONLY").ok();
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| only.as_ref().is_none_or(|o| o.split(',').any(|w| w.trim() == n)))
        .collect();
    for name in &names {
        let mut cells = Vec::new();
        for (label, field) in axes {
            let mut outcome = String::new();
            for filters in [Vec::new(), vec![year_filter.clone()]] {
                let req = NativeVisualQueryRequest {
                    visual_id: label.into(),
                    visual_type: match label {
                        "card" => "card",
                        "sem eixo" => "multi-card",
                        _ => "column",
                    }
                    .into(),
                    table_id: base.clone(),
                    x_axis_field: field.map(str::to_string),
                    y_axis_fields: vec![name.clone()],
                    filters,
                    ..Default::default()
                };
                let (engine, engine_ms) = timed(&|| execute_visual_query(&model, &req).expect("engine"));
                let (via, ms) =
                    timed(&|| execute_visual_query_with_conn(&model, &req, Some(&conn)).expect("auto"));
                let (forced, forced_ms) =
                    timed(&|| execute_visual_query_forced(&model, &req, Some(&conn)).expect("forced"));
                // Under a CPU quota, DuckDB's threads leave a debt the next
                // measurement would pay.
                std::thread::sleep(std::time::Duration::from_millis(120));
                println!(
                    "TEMPO | {name} | {label} | {} filtro(s) | {} categorias | motor {engine_ms:.1} | forçado {} {forced_ms:.1} | automático {} {ms:.1}",
                    req.filters.len(),
                    engine.categories.len(),
                    forced.engine,
                    via.engine
                );
                engine_total += engine_ms;
                auto_total += ms;
                if via.engine == "duckdb" {
                    worst = worst.max(ms - engine_ms);
                }
                if engine_ms > 5.0 && ms > engine_ms * 1.2 + 3.0 {
                    slower.push(format!("{name} / {label}: {ms:.0} ms, motor {engine_ms:.0} ms"));
                }
                for (mode, got) in [("forçado", &forced), ("automático", &via)] {
                    if !same(got, &engine) {
                        differences.push(format!(
                            "{name} / {label} / {} filtro(s) / {mode}\n  duckdb {:?} {:?}\n  motor  {:?} {:?}",
                            req.filters.len(),
                            got.categories,
                            got.series.first().map(|s| &s.data),
                            engine.categories,
                            engine.series.first().map(|s| &s.data),
                        ));
                    }
                }
                if req.filters.is_empty() {
                    outcome = if via.engine == "duckdb" {
                        format!("duckdb {ms:.0}/{engine_ms:.0}")
                    } else {
                        format!("motor {engine_ms:.0}: {}", via.diagnostic.unwrap_or_default())
                    };
                    let values: Vec<Option<f64>> =
                        engine.series.first().map(|s| s.data.iter().take(3).copied().collect()).unwrap_or_default();
                    if label == "card" || label == "Ano" {
                        println!("valor {name} / {label}: {values:?}");
                    }
                }
            }
            cells.push((label, outcome));
        }
        table.push((name.clone(), cells));
    }
    for (name, cells) in &table {
        println!("| {name} | {} |", cells.iter().map(|(l, o)| format!("{l}: {o}")).collect::<Vec<_>>().join(" | "));
    }
    // All measures in one visual, per axis.
    for (label, field) in axes.iter().skip(1) {
        let req = NativeVisualQueryRequest {
            visual_id: (*label).into(),
            visual_type: if field.is_none() { "multi-card".into() } else { "column".into() },
            table_id: base.clone(),
            x_axis_field: field.map(str::to_string),
            y_axis_fields: names.clone(),
            ..Default::default()
        };
        let t = Instant::now();
        let engine = execute_visual_query(&model, &req).expect("engine");
        let engine_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let via = execute_visual_query_with_conn(&model, &req, Some(&conn)).expect("auto");
        println!(
            "todas / {label}: {} {:.0} ms, motor {engine_ms:.0} ms, {:?}",
            via.engine,
            t.elapsed().as_secs_f64() * 1000.0,
            via.diagnostic
        );
        let forced = execute_visual_query_forced(&model, &req, Some(&conn)).expect("forced");
        if !same(&via, &engine) || !same(&forced, &engine) {
            differences.push(format!("todas / {label}"));
        }
    }
    println!("soma dos casos isolados: automático {auto_total:.0} ms, motor {engine_total:.0} ms");
    println!("{} casos relevantes mais lentos que o motor:\n{}", slower.len(), slower.join("\n"));
    assert!(differences.is_empty(), "{} diferenças:\n{}", differences.len(), differences.join("\n"));
    // Times only mean something in release; 10% is the noise margin.
    if !cfg!(debug_assertions) {
        // The choice is an estimate: a wrong one may cost little, never much.
        assert!(worst <= MAX_LOSS_MS, "o automático perdeu {worst:.0} ms para o motor num visual");
        assert!(auto_total <= engine_total * 1.1, "soma {auto_total:.0} ms > motor {engine_total:.0} ms");
    }
}
