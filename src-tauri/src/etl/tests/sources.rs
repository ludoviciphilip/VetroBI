// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: cada tipo de fonte bruta e os erros que o usuário vê.

use super::*;
use crate::engine::duckdb_store::execute_select_query;
use crate::etl::commands::etl_apply_inner;
use rust_xlsxwriter::Workbook;
use serde_json::{json, Value};
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vetrobi_etlsrc_{}_{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sql(db: &DuckDbStore, q: &str) {
    db.connection().lock().unwrap().execute_batch(q).unwrap();
}

fn file_source(kind: SourceKind, path: &std::path::Path) -> EtlSource {
    let mut src = EtlSource::empty(kind);
    src.path = Some(path.to_string_lossy().into_owned());
    src
}

fn load_err(source: EtlSource) -> String {
    let db = DuckDbStore::new_in_memory().unwrap();
    etl_load_raw_impl(&db, "t", &source, None).unwrap_err()
}

#[test]
fn parquet_and_json_keep_types_and_source_order() {
    let dir = temp("pj");
    let parquet = dir.join("a.parquet");
    let db = DuckDbStore::new_in_memory().unwrap();
    sql(&db, &format!(
        "COPY (SELECT * FROM (VALUES (3, 'c'), (1, 'a')) v(id, \"__row_idx\")) TO '{}' (FORMAT PARQUET)",
        parquet.to_string_lossy().replace('\'', "''")
    ));
    let json_path = dir.join("a.json");
    std::fs::write(&json_path, r#"[{"id":3,"ok":true},{"id":1,"ok":false}]"#).unwrap();

    let p = preview(&db, &query(file_source(SourceKind::Parquet, &parquet), vec![]), None);
    // Uma coluna do arquivo chamada `__row_idx` não pode tomar o lugar da ordem interna.
    assert_cols(&p, &["id", "__row_idx_src"]);
    assert_rows(&p, &[json!([3, "c"]), json!([1, "a"])]);

    let j = preview(&db, &query(file_source(SourceKind::Json, &json_path), vec![]), None);
    assert_cols(&j, &["id", "ok"]);
    assert_eq!(j.types, ["integer", "boolean"].map(String::from));
    assert_rows(&j, &[json!([3, true]), json!([1, false])]);
}

#[test]
fn table_and_attached_db_sources_read_the_relation() {
    let db = DuckDbStore::new_in_memory().unwrap();
    sql(&db, "CREATE TABLE \"Minha Base\" AS SELECT 7 AS n; CREATE SCHEMA s; CREATE TABLE s.x AS SELECT 'z' AS c");
    let mut src = EtlSource::empty(SourceKind::Table);
    src.table = Some("Minha Base".into());
    assert_rows(&preview(&db, &query(src, vec![]), None), &[json!([7])]);
    let mut src = EtlSource::empty(SourceKind::Db);
    src.table = Some("s.x".into());
    assert_rows(&preview(&db, &query(src, vec![]), None), &[json!(["z"])]);
}

#[test]
fn excel_sheet_by_name_ignoring_case_and_missing_sheet() {
    let dir = temp("xl");
    let path = dir.join("e.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet().set_name("Dados").unwrap();
    ws.write_string(0, 0, "v").unwrap();
    ws.write_number(2, 0, 2.0).unwrap();
    wb.save(&path).unwrap();

    let mut src = file_source(SourceKind::Excel, &path);
    src.sheet = Some("dados".into());
    let db = DuckDbStore::new_in_memory().unwrap();
    let r = preview(&db, &query(src.clone(), vec![]), None);
    assert_rows(&r, &[json!(["v"]), json!([null]), json!(["2"])]);

    src.sheet = Some("Outra".into());
    let e = load_err(src);
    assert!(e.contains("'Outra'") && e.contains("Dados"), "{e}");
}

#[test]
fn bad_sources_are_clear_errors() {
    assert!(load_err(EtlSource::empty(SourceKind::Csv)).contains("sem 'path'"));
    let gone = temp("bad").join("nao.csv");
    assert!(load_err(file_source(SourceKind::Csv, &gone)).contains("nao.csv"));
    assert!(load_err(EtlSource::empty(SourceKind::Table)).contains("sem 'table'"));
    assert!(load_err(EtlSource::empty(SourceKind::Db)).contains("sem 'table'"));
    assert!(load_err(EtlSource::opaque("Web.Contents()")).contains("opaqueM"));
    let e = load_err(EtlSource::inline(strs(&["a", "b"]), vec![vec![s("1")]]));
    assert!(e.contains("número de células"), "{e}");

    let mut dates = EtlSource::empty(SourceKind::ListDates);
    assert!(load_err(dates.clone()).contains("sem 'start'"));
    dates.start = Some("2024-13-01".into());
    dates.count = Some(1);
    assert!(load_err(dates.clone()).contains("data inicial inválida"));
    dates.start = Some("2024-01-01".into());
    dates.count = Some(2_000_000);
    assert!(load_err(dates).contains("muito grande"));
}

#[test]
fn list_dates_steps_across_a_leap_day() {
    let mut src = EtlSource::empty(SourceKind::ListDates);
    src.start = Some("2024-02-28".into());
    src.count = Some(3);
    let r = run(&query(src, vec![]));
    assert_rows(&r, &[json!(["2024-02-28"]), json!(["2024-02-29"]), json!(["2024-03-01"])]);
}

#[test]
fn inline_column_types_follow_every_value() {
    let src = EtlSource::inline(
        strs(&["num", "bool", "misto", "vazio"]),
        vec![
            vec![n(1.0), Scalar::Bool(true), n(2.0), Scalar::Null],
            vec![Scalar::Null, Scalar::Bool(false), s("x"), Scalar::Null],
        ],
    );
    let r = run(&query(src, vec![]));
    assert_eq!(r.types, ["decimal", "boolean", "text", "text"].map(String::from));
    assert_rows(&r, &[json!([1.0, true, "2", null]), json!([null, false, "x", null])]);
}

#[test]
fn apply_without_columns_drops_the_target_and_refuses_to_read_itself() {
    let db = DuckDbStore::new_in_memory().unwrap();
    sql(&db, "CREATE TABLE \"Medidas\" AS SELECT 1 AS velho");
    let empty = query(
        text_source(&["a"], &[&[Some("1")]]),
        vec![StepKind::RemoveColumns { columns: strs(&["a"]) }],
    );
    etl_load_raw_impl(&db, "t", &empty.source, None).unwrap();
    assert!(etl_apply_inner(&db, &empty, "Medidas").unwrap().is_none());
    assert!(etl_apply_impl(&db, &empty, "Medidas").unwrap_err().contains("nenhuma coluna"));
    let conn = db.connection().lock().unwrap();
    assert!(execute_select_query(&conn, "SELECT * FROM \"Medidas\"").is_err());
    drop(conn);

    let mut src = EtlSource::empty(SourceKind::Table);
    src.table = Some("base".into());
    let e = etl_apply_impl(&db, &query(src, vec![]), "Base").unwrap_err();
    assert!(e.contains("própria tabela de destino"), "{e}");
}

#[test]
fn a_step_that_only_fails_at_runtime_returns_the_previous_data() {
    let db = DuckDbStore::new_in_memory().unwrap();
    let q = query(
        text_source(&["v"], &[&[Some("1")], &[Some("abc")]]),
        vec![
            StepKind::KeepTopRows { count: 5 },
            StepKind::ChangeType {
                columns: vec![ColumnTypeSpec { column: "v".into(), ty: EtlType::Integer }],
                culture: None,
            },
        ],
    );
    etl_load_raw_impl(&db, "t", &q.source, None).unwrap();
    let r = etl_preview_impl(&db, &q, None, None).unwrap();
    // Conversão inválida vira erro de célula (como no Power BI), não derruba a prévia.
    assert!(r.failed_step.is_none(), "{:?}", r.failed_step);
    assert_eq!(r.row_count, 2);
    assert_eq!(r.rows[0]["v"], Value::from(1));
    assert_eq!(r.rows[1]["v"], Value::Null);
}
