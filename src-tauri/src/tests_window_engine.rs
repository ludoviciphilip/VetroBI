//! v0.14 Rodada 1, Frente G: testes do motor por janela (`AppState`/
//! `WindowEngine` em `lib.rs`). Vive FORA de `src/dax/**`/`src/pbi/**`
//! (território de outras frentes), só contra a API pub(crate)/pub da raiz
//! do crate — mesmo padrão de `tests_cov_dax.rs`/`tests_cov_pbi.rs`.
//!
//! Não usa `tauri::Window` de verdade (criar uma janela real pede um
//! `AppHandle`/event loop, fora do escopo de um teste unitário) — os
//! comandos só fazem `state.engine_for(window.label())?` e então operam no
//! `WindowEngine` devolvido, então testar `AppState::engine_for`/
//! `drop_engine` direto, com labels de string, cobre o mesmo contrato sem
//! precisar abrir um webview.

use crate::dax::{DaxModelSyncPayload, DaxTableInput};
use crate::{AppState, NativeKeyringStore};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

fn table_payload(name: &str, rows: Vec<serde_json::Map<String, serde_json::Value>>) -> DaxTableInput {
    DaxTableInput {
        calculation_group: None,
        name: name.to_string(),
        columns: vec!["Valor".to_string()],
        rows,
        column_types: vec![],
        duckdb_table: None,
        sort_by_columns: HashMap::new(),
        is_calculated: false,
        expression: None,
        calculated_columns: HashMap::new(),
        column_format_strings: HashMap::new(),
    }
}

fn row(v: i64) -> serde_json::Map<String, serde_json::Value> {
    let mut m = serde_json::Map::new();
    m.insert("Valor".to_string(), serde_json::json!(v));
    m
}

fn new_state() -> AppState {
    AppState::new(Box::new(NativeKeyringStore::new()))
}

// ---------------------------------------------------------------------
// 1. Isolamento: dois motores com modelos diferentes respondem cada um
//    com os próprios dados.
// ---------------------------------------------------------------------
#[test]
fn two_window_engines_keep_independent_dax_models() {
    let state = new_state();
    let engine_a = state.engine_for("window-a").expect("cria motor A");
    let engine_b = state.engine_for("window-b").expect("cria motor B");

    {
        let mut guard = engine_a.dax_model.lock().unwrap();
        guard.sync_from_payload(DaxModelSyncPayload {
            tables: vec![table_payload("Vendas", vec![row(1), row(2), row(3)])],
            relationships: vec![],
            measures: vec![],
            functions: vec![],
        });
    }
    {
        let mut guard = engine_b.dax_model.lock().unwrap();
        guard.sync_from_payload(DaxModelSyncPayload {
            tables: vec![table_payload("Vendas", vec![row(100)])],
            relationships: vec![],
            measures: vec![],
            functions: vec![],
        });
    }

    let count_a = engine_a.dax_model.lock().unwrap().tables.get("vendas").map(|t| t.rows.len());
    let count_b = engine_b.dax_model.lock().unwrap().tables.get("vendas").map(|t| t.rows.len());
    assert_eq!(count_a, Some(3), "motor A deve ver só as 3 linhas que ele sincronizou");
    assert_eq!(count_b, Some(1), "motor B deve ver só a 1 linha que ele sincronizou, não as 3 do A");
}

/// Tabelas DuckDB de uma janela nunca aparecem na outra: cada
/// `WindowEngine` tem sua própria conexão DuckDB em memória.
#[test]
fn two_window_engines_keep_independent_duckdb_tables() {
    let state = new_state();
    let engine_a = state.engine_for("window-a").expect("cria motor A");
    let engine_b = state.engine_for("window-b").expect("cria motor B");

    {
        let conn = engine_a.db.connection().lock().unwrap();
        conn.execute_batch("CREATE TABLE only_in_a AS SELECT 1 AS x").unwrap();
    }

    let tables_b = engine_b.db.list_tables().expect("list_tables motor B");
    assert!(
        !tables_b.iter().any(|t| t.table_name == "only_in_a"),
        "a tabela criada na janela A não pode aparecer na janela B"
    );
    let tables_a = engine_a.db.list_tables().expect("list_tables motor A");
    assert!(tables_a.iter().any(|t| t.table_name == "only_in_a"));
}

// ---------------------------------------------------------------------
// 2. Ciclo de vida: fechar uma janela libera o motor dela sem afetar a
//    outra; a memória do mapa (número de entradas) volta ao tamanho
//    anterior.
// ---------------------------------------------------------------------
#[test]
fn closing_one_window_drops_only_its_engine() {
    let state = new_state();
    assert_eq!(state.engine_count(), 0);

    let engine_a = state.engine_for("window-a").unwrap();
    let _engine_b = state.engine_for("window-b").unwrap();
    assert_eq!(state.engine_count(), 2);

    {
        let mut guard = engine_a.dax_model.lock().unwrap();
        guard.sync_from_payload(DaxModelSyncPayload {
            tables: vec![table_payload("T", vec![row(1)])],
            relationships: vec![],
            measures: vec![],
            functions: vec![],
        });
    }
    drop(engine_a);

    // Simula WindowEvent::Destroyed da janela A.
    state.drop_engine("window-a");
    assert_eq!(state.engine_count(), 1, "o mapa deve voltar ao tamanho de antes de abrir a janela A");

    // A janela B continua intacta (não foi afetada pelo fechamento de A).
    let engine_b_again = state.engine_for("window-b").expect("motor B continua vivo");
    assert_eq!(state.engine_count(), 1, "resolver a janela B de novo não deve criar um motor novo");
    assert!(engine_b_again.dax_model.lock().unwrap().tables.is_empty());

    // Reabrir uma janela com o MESMO label de uma fechada cria um motor
    // NOVO e vazio (nunca herda o modelo antigo).
    let engine_a_new = state.engine_for("window-a").expect("recria motor A");
    assert!(
        engine_a_new.dax_model.lock().unwrap().tables.is_empty(),
        "reabrir a janela A não pode herdar o DaxModel da sessão anterior"
    );
    assert_eq!(state.engine_count(), 2);
}

#[test]
fn drop_engine_on_unknown_label_is_a_no_op() {
    let state = new_state();
    state.engine_for("window-a").unwrap();
    assert_eq!(state.engine_count(), 1);
    state.drop_engine("window-does-not-exist");
    assert_eq!(state.engine_count(), 1);
}

// ---------------------------------------------------------------------
// 3. Concorrência: acesso simultâneo de duas janelas, sem deadlock.
//    Cada thread segue o MESMO protocolo de `sync_model_to_rust` (trava só
//    db, solta, trava só dax_model) e nunca segura a trava de outra janela
//    — qualquer violação travaria o teste até o timeout do join.
// ---------------------------------------------------------------------
#[test]
fn concurrent_access_from_two_windows_never_deadlocks() {
    let state = Arc::new(new_state());
    let mut handles = Vec::new();

    for label in ["window-a", "window-b"] {
        let state = state.clone();
        let label = label.to_string();
        handles.push(std::thread::spawn(move || {
            for i in 0..200 {
                let engine = state.engine_for(&label).unwrap();
                // Protocolo: db primeiro, solta, depois dax_model (nunca
                // os dois ao mesmo tempo) — igual a `sync_model_to_rust`.
                {
                    let conn = engine.db.connection().lock().unwrap();
                    conn.execute_batch(&format!(
                        "CREATE OR REPLACE TABLE t AS SELECT {} AS x",
                        i
                    ))
                    .unwrap();
                }
                {
                    let mut guard = engine.dax_model.lock().unwrap();
                    guard.simulated_user = format!("{}-{}", label, i);
                }
            }
        }));
    }

    for h in handles {
        // join_timeout não existe na std; usamos um canal + timeout via
        // outra thread para não travar o test runner se houver deadlock.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(h.join());
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("thread não terminou em 10s — possível deadlock")
            .expect("thread da janela entrou em panic");
    }

    assert_eq!(state.engine_count(), 2);
}

/// `engine_for` chamado concorrentemente para a MESMA janela nova nunca
/// cria dois motores (a corrida é resolvida pelo lock do mapa): todas as
/// threads devem acabar com o mesmo `Arc` (mesmo endereço do `WindowEngine`).
#[test]
fn concurrent_first_resolution_of_the_same_window_creates_a_single_engine() {
    let state = Arc::new(new_state());
    let mut handles = Vec::new();
    for _ in 0..16 {
        let state = state.clone();
        handles.push(std::thread::spawn(move || state.engine_for("window-new").unwrap()));
    }
    let ptrs: Vec<*const crate::WindowEngine> = handles
        .into_iter()
        .map(|h| Arc::as_ptr(&h.join().unwrap()))
        .collect();
    assert_eq!(state.engine_count(), 1);
    assert!(
        ptrs.iter().all(|p| *p == ptrs[0]),
        "toda thread deveria ter resolvido o MESMO WindowEngine (sem duplicar sob corrida)"
    );
}
