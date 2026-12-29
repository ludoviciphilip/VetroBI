// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: cache de reabertura. Nunca servir dados velhos nem perder
//! o cache bom quando uma gravação falha.

use super::*;
use duckdb::Connection;

fn meta(name: &str, rows: usize, source: &str) -> TableCacheMeta {
    TableCacheMeta {
        name: name.into(),
        columns_signature: "a:number".into(),
        source_signature: source.into(),
        row_count: rows,
    }
}

fn conn() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE f AS SELECT * FROM range(3) t(a); CREATE TABLE d AS SELECT 'x' AS a")
        .unwrap();
    c
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

#[test]
fn stale_cache_is_refused_and_leaves_the_session_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("c");
    let saved = vec![meta("f", 3, "csv@1"), meta("d", 1, "csv@1")];
    save_project_cache(&conn(), &cache, &saved, "t").unwrap();

    let cases = [
        (vec![meta("f", 3, "csv@2"), meta("d", 1, "csv@1")], "mudou de schema/fonte"),
        (vec![meta("f", 4, "csv@1"), meta("d", 1, "csv@1")], "contagem de linhas"),
        (vec![meta("f", 3, "csv@1"), meta("outra", 1, "csv@1")], "não está no cache"),
        (vec![meta("f", 3, "csv@1")], "número de tabelas"),
    ];
    for (expected, why) in cases {
        let fresh = Connection::open_in_memory().unwrap();
        let out = load_project_cache(&fresh, &cache, &expected).unwrap();
        assert!(!out.loaded && out.tables.is_empty(), "{why}");
        assert!(out.reason.as_deref().unwrap().contains(why), "{:?}", out.reason);
        let tables: i64 = fresh
            .query_row("SELECT count(*) FROM information_schema.tables", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tables, 0, "{why}");
    }
}

#[test]
fn failed_save_keeps_the_previous_cache_and_a_new_save_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("c");
    let c = conn();
    save_project_cache(&c, &cache, &[meta("f", 3, "v1")], "t").unwrap();

    let err = save_project_cache(&c, &cache, &[meta("f", 3, "v2"), meta("sumiu", 1, "v2")], "t").unwrap_err();
    assert!(err.contains("sumiu"), "{err}");
    assert!(cache_info(&cache, &[meta("f", 3, "v1")]).valid);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "sobrou pasta temporária");

    c.execute_batch("INSERT INTO f VALUES (9)").unwrap();
    save_project_cache(&c, &cache, &[meta("f", 4, "v2")], "t").unwrap();
    let fresh = Connection::open_in_memory().unwrap();
    assert!(load_project_cache(&fresh, &cache, &[meta("f", 4, "v2")]).unwrap().loaded);
    assert_eq!(count(&fresh, "f"), 4);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
