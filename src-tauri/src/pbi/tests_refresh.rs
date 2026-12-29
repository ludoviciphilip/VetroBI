// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: Atualizar (`refresh_single_table`) e a carga de partições
//! do .pbip, conferindo valores e TIPOS.

use crate::engine::duckdb_store::execute_select_query;
use crate::engine::{DuckDbStore, ImportedTablePayload};
use crate::pbi::m_loader::{materialize_pbip_tables, refresh_single_table, RefreshTableRequest};
use crate::pbi::{PbiPartitionMeta, PbiTableMeta};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vetrobi_refresh_{}_{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn req(table: &str, source_type: &str, path: &Path) -> RefreshTableRequest {
    RefreshTableRequest {
        table_name: table.into(),
        source_type: source_type.into(),
        file_path: Some(path.to_string_lossy().into_owned()),
        sheet_name: None,
        m_script: None,
        pbip_root: None,
    }
}

fn shape(p: &ImportedTablePayload) -> Vec<(&str, &str)> {
    p.columns.iter().map(|c| (c.name.as_str(), c.data_type.as_str())).collect()
}

fn values(db: &DuckDbStore, sql: &str) -> Vec<Value> {
    let conn = db.connection().lock().unwrap();
    execute_select_query(&conn, sql)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.into_iter().next().unwrap().1)
        .collect()
}

#[test]
fn refresh_rereads_every_source_kind_after_it_grows() {
    let dir = temp("kinds");
    let db = DuckDbStore::new_in_memory().unwrap();
    let csv = dir.join("v.csv");
    let json_file = dir.join("v.json");
    let parquet = dir.join("v.parquet");
    let write = |n: usize| {
        let body: String = (1..=n).map(|i| format!("{i},a{i}\n")).collect();
        std::fs::write(&csv, format!("id,nome\n{body}")).unwrap();
        let rows: Vec<Value> = (1..=n).map(|i| json!({"id": i, "nome": format!("a{i}")})).collect();
        std::fs::write(&json_file, serde_json::to_string(&rows).unwrap()).unwrap();
        let conn = db.connection().lock().unwrap();
        conn.execute_batch(&format!(
            "COPY (SELECT i AS id, 'a' || i AS nome FROM range(1, {}) t(i)) TO '{}' (FORMAT PARQUET)",
            n + 1,
            parquet.to_string_lossy().replace('\'', "''")
        ))
        .unwrap();
    };
    for n in [2usize, 5] {
        write(n);
        for (kind, path) in [("csv", &csv), ("json", &json_file), ("Parquet", &parquet)] {
            let p = refresh_single_table(&req("t", kind, path), &db).unwrap();
            assert_eq!(p.total_rows, n, "{kind}");
            assert_eq!(p.table_name, "t");
            assert_eq!(shape(&p), [("id", "number"), ("nome", "text")], "{kind}");
            assert_eq!(p.source_path.as_deref(), Some(path.to_string_lossy().as_ref()));
        }
    }
}

#[test]
fn refresh_reports_what_is_wrong_and_keeps_the_old_table() {
    let dir = temp("errors");
    let db = DuckDbStore::new_in_memory().unwrap();
    let csv = dir.join("v.csv");
    std::fs::write(&csv, "a\n1\n").unwrap();
    refresh_single_table(&req("t", "csv", &csv), &db).unwrap();

    let gone = dir.join("sumiu.csv");
    let err = refresh_single_table(&req("t", "csv", &gone), &db).unwrap_err();
    assert!(err.contains("sumiu.csv") && err.contains("'t'"), "{err}");

    let err = refresh_single_table(&req("t", "pdf", &csv), &db).unwrap_err();
    assert!(err.contains("pdf"), "{err}");

    let mut none = req("t", "csv", &csv);
    none.file_path = None;
    let err = refresh_single_table(&none, &db).unwrap_err();
    assert!(err.contains("não possui arquivo fonte"), "{err}");

    assert_eq!(values(&db, "SELECT a FROM t"), [json!(1)]);
}

#[test]
fn refresh_finds_the_source_named_only_in_m_and_keeps_changed_type() {
    let dir = temp("monly");
    std::fs::create_dir_all(dir.join("dados")).unwrap();
    std::fs::write(dir.join("dados").join("vendas.csv"), "id,cod\n1,007\n2,010\n").unwrap();
    let db = DuckDbStore::new_in_memory().unwrap();
    let request = RefreshTableRequest {
        table_name: "Vendas".into(),
        source_type: "csv".into(),
        file_path: None,
        sheet_name: None,
        m_script: Some(
            r#"let
    Source = Csv.Document(File.Contents("D:\outro pc\vendas.csv"),[Delimiter=",", Encoding=65001]),
    Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]),
    Typed = Table.TransformColumnTypes(Promoted,{{"id", Int64.Type}, {"cod", type text}})
in
    Typed"#
                .into(),
        ),
        pbip_root: Some(dir.to_string_lossy().into_owned()),
    };
    let p = refresh_single_table(&request, &db).unwrap();
    assert_eq!(shape(&p), [("id", "number"), ("cod", "text")]);
    assert_eq!(values(&db, "SELECT cod FROM \"Vendas\" ORDER BY id"), [json!("007"), json!("010")]);
}

fn partition(name: &str, source_type: &str, expression: &str) -> PbiTableMeta {
    PbiTableMeta {
        name: name.into(),
        columns: vec![],
        measures: vec![],
        partitions: vec![PbiPartitionMeta {
            name: name.into(),
            mode: "import".into(),
            source_type: source_type.into(),
            expression: expression.into(),
        }],
        is_calculated: false,
        is_hidden: false,
        calculation_group: None,
        lineage_tag: None,
        raw_tmdl: None,
    }
}

#[test]
fn datatable_keeps_blank_and_escaped_quotes() {
    let table = partition(
        "dTipo",
        "calculated",
        r#"DATATABLE("Nome", STRING, "Peso", INTEGER, "Ativo", BOOLEAN, { {"a, ""b""", 2, TRUE}, {BLANK(), BLANK(), FALSE} })"#,
    );
    let db = DuckDbStore::new_in_memory().unwrap();
    let mut warnings = vec![];
    let loaded = materialize_pbip_tables(&[table], &temp("dt"), &db, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(shape(&loaded[0]), [("Nome", "text"), ("Peso", "number"), ("Ativo", "boolean")]);
    assert_eq!(
        Value::Array(loaded[0].rows.iter().cloned().map(Value::Object).collect()),
        json!([
            {"Nome": "a, \"b\"", "Peso": 2.0, "Ativo": true},
            {"Nome": null, "Peso": null, "Ativo": false},
        ])
    );
}

#[test]
fn calendar_with_unreadable_start_warns_instead_of_inventing_dates() {
    let table = partition(
        "dCalendario",
        "m",
        "let Source = List.Dates(Inicio, Dias, #duration(1,0,0,0)), T = Funcao.Desconhecida(Source) in T",
    );
    let db = DuckDbStore::new_in_memory().unwrap();
    let mut warnings = vec![];
    let loaded = materialize_pbip_tables(&[table], &temp("cal"), &db, &mut warnings);
    assert!(loaded.is_empty(), "{:?}", loaded.first().map(|p| p.total_rows));
    assert!(warnings.iter().any(|w| w.starts_with("Calendário 'dCalendario'")), "{warnings:?}");
}

#[test]
fn missing_csv_and_auto_date_tables() {
    let tables = [
        partition("LocalDateTable_x", "m", "let S = 1 in S"),
        partition("f", "m", r#"let S = Csv.Document(File.Contents("Z:\nao\existe.csv")) in S"#),
    ];
    let db = DuckDbStore::new_in_memory().unwrap();
    let mut warnings = vec![];
    assert!(materialize_pbip_tables(&tables, &temp("miss"), &db, &mut warnings).is_empty());
    assert!(warnings.iter().any(|w| w.contains("existe.csv") && w.contains("'f'")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("LocalDateTable")), "{warnings:?}");
}
