// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: importar Excel/CSV nunca pode perder valores em silêncio.

use super::duckdb_store::{execute_select_query, DuckDbStore};
use rust_xlsxwriter::Workbook;
use serde_json::{json, Value};
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vetrobi_import_{}_{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Escreve uma aba com cabeçalho e linhas (`Value::Number`/`String`/`Bool`/`Null`).
fn xlsx(name: &str, headers: &[&str], rows: &[Vec<Value>]) -> PathBuf {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    for (r, row) in rows.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            let (r, c) = (r as u32 + 1, c as u16);
            match v {
                Value::Number(n) => drop(ws.write_number(r, c, n.as_f64().unwrap()).unwrap()),
                Value::String(s) => drop(ws.write_string(r, c, s).unwrap()),
                Value::Bool(b) => drop(ws.write_boolean(r, c, *b).unwrap()),
                _ => {}
            }
        }
    }
    let path = temp(name).join("dados.xlsx");
    wb.save(&path).unwrap();
    path
}

fn column(db: &DuckDbStore, table: &str, col: &str) -> Vec<Value> {
    let conn = db.connection().lock().unwrap();
    execute_select_query(&conn, &format!("SELECT \"{col}\" AS v FROM \"{table}\" ORDER BY rowid"))
        .unwrap()
        .rows
        .into_iter()
        .map(|mut r| r.remove("v").unwrap())
        .collect()
}

#[test]
fn excel_column_with_some_text_stays_text_instead_of_blanking_it() {
    // 8 de 10 são números (acima do corte de 70%): os 2 códigos não podem virar BLANK.
    let mut rows: Vec<Vec<Value>> = (1..=8).map(|i| vec![json!(i)]).collect();
    rows.push(vec![json!("A12")]);
    rows.push(vec![json!("B7")]);
    let db = DuckDbStore::new_in_memory().unwrap();
    let p = db.import_xlsx_sheet(&xlsx("codigo", &["Codigo"], &rows), None, Some("t")).unwrap();
    assert_eq!(p.columns[0].data_type, "text");
    let got = column(&db, "t", "Codigo");
    assert_eq!(&got[7..], &[json!("8"), json!("A12"), json!("B7")]);
}

#[test]
fn excel_text_after_the_type_sample_is_not_lost() {
    let mut rows: Vec<Vec<Value>> = (1..=250).map(|i| vec![json!(i), json!(i % 2 == 0)]).collect();
    rows.push(vec![json!("sem valor"), json!("talvez")]);
    let db = DuckDbStore::new_in_memory().unwrap();
    let p = db.import_xlsx_sheet(&xlsx("amostra", &["Valor", "Ativo"], &rows), None, Some("t")).unwrap();
    assert_eq!(p.total_rows, 251);
    assert_eq!(column(&db, "t", "Valor")[250], json!("sem valor"));
    assert_eq!(column(&db, "t", "Ativo")[250], json!("talvez"));
}

#[test]
fn excel_clean_columns_keep_their_types() {
    let rows = vec![
        vec![json!(1.5), json!(true), json!("2"), json!("x")],
        vec![Value::Null, json!("não"), json!("3,5"), Value::Null],
        vec![json!(2), json!("sim"), json!(4), json!("y")],
        vec![json!(3), json!(false), json!(5), json!("z")],
        vec![json!(4), json!(true), json!(6), json!("z")],
    ];
    let db = DuckDbStore::new_in_memory().unwrap();
    let p = db
        .import_xlsx_sheet(&xlsx("limpo", &["n", "b", "nt", "s"], &rows), None, Some("t"))
        .unwrap();
    let types: Vec<&str> = p.columns.iter().map(|c| c.data_type.as_str()).collect();
    assert_eq!(types, ["number", "boolean", "number", "text"]);
    assert_eq!(column(&db, "t", "n"), [json!(1.5), Value::Null, json!(2.0), json!(3.0), json!(4.0)]);
    assert_eq!(column(&db, "t", "b")[1], json!(false));
    assert_eq!(column(&db, "t", "nt")[1], json!(3.5));
}

#[test]
fn excel_headers_differing_only_in_case_do_not_break_the_import() {
    let db = DuckDbStore::new_in_memory().unwrap();
    let p = db
        .import_xlsx_sheet(
            &xlsx("caixa", &["Valor", "valor"], &[vec![json!(1), json!(2)]]),
            None,
            Some("t"),
        )
        .unwrap();
    let names: Vec<&str> = p.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Valor", "valor_2"]);
    assert_eq!(column(&db, "t", "valor_2"), [json!(2.0)]);
}

#[test]
fn missing_sheet_and_file_are_clear_errors() {
    let db = DuckDbStore::new_in_memory().unwrap();
    let path = xlsx("aba", &["a"], &[vec![json!(1)]]);
    let err = db.import_xlsx_sheet(&path, Some("Vendas"), None).unwrap_err();
    assert!(err.contains("Vendas") && err.contains("Sheet1"), "{err}");
    let err = db.import_xlsx_sheet(&temp("aba").join("nao.xlsx"), None, None).unwrap_err();
    assert!(err.contains("nao.xlsx"), "{err}");
}

#[test]
fn every_sheet_is_imported_and_empty_ones_skipped() {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet().set_name("Clientes").unwrap();
    ws.write_string(0, 0, "nome").unwrap();
    ws.write_string(1, 0, "Ana").unwrap();
    wb.add_worksheet().set_name("Vazia").unwrap();
    let ws = wb.add_worksheet().set_name("Itens").unwrap();
    ws.write_string(0, 0, "q").unwrap();
    ws.write_number(1, 0, 3.0).unwrap();
    let path = temp("abas").join("tres.xlsx");
    wb.save(&path).unwrap();
    let db = DuckDbStore::new_in_memory().unwrap();
    let got: Vec<(String, usize)> = db
        .import_xlsx(&path)
        .unwrap()
        .into_iter()
        .map(|p| (p.table_name, p.total_rows))
        .collect();
    assert_eq!(got, [("Clientes".to_string(), 1), ("Itens".to_string(), 1)]);
}

#[test]
fn query_results_keep_every_duckdb_type() {
    let db = DuckDbStore::new_in_memory().unwrap();
    let conn = db.connection().lock().unwrap();
    let r = execute_select_query(
        &conn,
        "SELECT 1::TINYINT a, 2::SMALLINT b, 3::INTEGER c, 4::BIGINT d, 5::HUGEINT e, \
         170141183460469231731687303715884105727::HUGEINT f, 6::UTINYINT g, 7::USMALLINT h, \
         8::UINTEGER i, 9::UBIGINT j, 1.5::FLOAT k, 'nan'::DOUBLE l, 12.34::DECIMAL(10,2) m, \
         DATE '2024-02-29' n, NULL o, false p",
    )
    .unwrap();
    let row = &r.rows[0];
    let want = json!({"a":1,"b":2,"c":3,"d":4,"e":5,"f":"170141183460469231731687303715884105727",
        "g":6,"h":7,"i":8,"j":9,"k":1.5,"l":null,"m":12.34,"n":"2024-02-29","o":null,"p":false});
    assert_eq!(Value::Object(row.clone()), want);
}
