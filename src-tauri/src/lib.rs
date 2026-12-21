pub mod cli;
pub mod connectors;
pub mod dax;
pub mod engine;
pub mod etl;
pub mod migrate_legacy;
pub mod pbi;
pub mod project_store;
pub mod updater;
// v0.13 Rodada 2, Frente D (docs/V013.md §D): exportação de dados de
// visual (CSV/XLSX), PNG de visual e PDF do relatório.
pub mod export;

// Coverage-only test modules for v0.10 round 1 (see docs/TEST_COVERAGE.md).
// These live outside src/dax/**, src/pbi/** and updater.rs (other fronts'
// territory) and test only through the crate's pub/pub(crate) API.
#[cfg(test)]
mod tests_cov_dax;
#[cfg(test)]
mod tests_cov_pbi;
#[cfg(test)]
mod tests_cov_updater;
#[cfg(test)]
mod tests_window_engine;

use connectors::{
    CredentialStore, ConnectionManager, ConnectorConfig, DbConnectionInfo, DbSchemaInfo,
    DbTableInfo, NativeKeyringStore, PreviewResult,
};
use connectors::manager::ImportSource;
use dax::{build_filter_context, DaxModel, DaxModelSyncPayload, NativeFilterInput};
use engine::{DuckDbStore, EngineInfo, ImportedTablePayload, SqlQueryResult, TableSummary};
use pbi::pbip_writer::ExportPbipPayload;
use pbi::PbiProjectSummary;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager, State, Window, WindowEvent};

/// v0.14 Frente G: o motor (DuckDB + DaxModel + conexões externas) de UMA
/// janela. Cada `WebviewWindow` tem o seu próprio `WindowEngine`, criado na
/// primeira vez que algum comando dessa janela é chamado (ver
/// `AppState::engine_for`) e destruído quando a janela fecha (ver
/// `AppState::drop_engine`, chamado em `WindowEvent::Destroyed`). Tabelas
/// DuckDB e o `DaxModel` de uma janela nunca aparecem em outra.
pub struct WindowEngine {
    pub db: DuckDbStore,
    pub dax_model: Mutex<DaxModel>,
    /// Conexões de banco de dados ativas (ATTACH) DESTA janela — ver
    /// `connectors::manager`. Movido de `AppState` para aqui no v0.14-G: o
    /// ATTACH roda na conexão DuckDB da própria janela, então a tabela de
    /// conexões tem que seguir o mesmo motor (ver docs/V013.md §"Plano de
    /// isolamento por janela", risco final: `connectors::manager` presumia
    /// um `db` único).
    pub connections: ConnectionManager,
}

impl WindowEngine {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            db: DuckDbStore::new_in_memory()?,
            dax_model: Mutex::new(DaxModel::new()),
            connections: ConnectionManager::new(),
        })
    }
}

pub struct AppState {
    /// Mapa `window.label() -> WindowEngine`. Protocolo de travas: um
    /// comando trava `engines` só o tempo de pegar/criar o `Arc` da SUA
    /// janela (clona o Arc e solta o mapa) — nunca mantém o lock de
    /// `engines` enquanto trava `db`/`dax_model`/`connections` por dentro,
    /// e nunca segura as travas de DUAS janelas diferentes ao mesmo tempo
    /// (cada comando só resolve a janela dele). Dentro de um mesmo
    /// `WindowEngine`, o protocolo antigo entre `db` e `dax_model` continua
    /// valendo (ver `sync_model_to_rust`): nunca segura os dois ao mesmo
    /// tempo, nunca os adquire na ordem reversa.
    pub engines: Mutex<HashMap<String, Arc<WindowEngine>>>,
    /// Pacote de atualização já verificado (assinatura + SHA). O frontend só
    /// pode pedir para instalar este, nunca uma URL arbitrária. Global: não
    /// guarda estado de projeto, é por processo (updater único).
    pub pending_update: Mutex<Option<updater::PendingUpdate>>,
    /// Credenciais (senhas de conexão + chave de IA), nunca enviadas ao
    /// frontend; ver `connectors::keyring_store`. Global por design: o
    /// chaveiro do SO não é por janela.
    pub credentials: Box<dyn CredentialStore>,
}

impl AppState {
    pub fn new(credentials: Box<dyn CredentialStore>) -> Self {
        Self {
            engines: Mutex::new(HashMap::new()),
            pending_update: Mutex::new(None),
            credentials,
        }
    }

    /// Resolve (criando se for a primeira vez) o motor da janela `label`.
    pub fn engine_for(&self, label: &str) -> Result<Arc<WindowEngine>, String> {
        let mut engines = self
            .engines
            .lock()
            .map_err(|_| "Lock de motores corrompido".to_string())?;
        if let Some(engine) = engines.get(label) {
            return Ok(engine.clone());
        }
        let engine = Arc::new(WindowEngine::new()?);
        engines.insert(label.to_string(), engine.clone());
        Ok(engine)
    }

    /// Libera o motor da janela `label` (chamado em `WindowEvent::Destroyed`).
    /// `Arc::strong_count` volta a 1 (só a entrada do mapa) em uso normal,
    /// então remover a entrada dropa o `DuckDbStore`/`DaxModel` dela.
    pub fn drop_engine(&self, label: &str) {
        if let Ok(mut engines) = self.engines.lock() {
            engines.remove(label);
        }
    }

    /// Número de motores vivos — usado pelo teste de ciclo de vida.
    pub fn engine_count(&self) -> usize {
        self.engines.lock().map(|e| e.len()).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeDaxEvalResult {
    pub value: JsonValue,
    pub display: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshPbipResult {
    pub loaded_tables: Vec<ImportedTablePayload>,
    pub warnings: Vec<String>,
}

#[tauri::command]
fn get_engine_info(window: Window, state: State<'_, AppState>) -> Result<EngineInfo, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.get_engine_info()
}

#[tauri::command]
fn import_csv_native(
    window: Window,
    state: State<'_, AppState>,
    path: String,
    table_name: Option<String>,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.import_csv(&PathBuf::from(path), table_name.as_deref())
}

#[tauri::command]
fn import_parquet_native(
    window: Window,
    state: State<'_, AppState>,
    path: String,
    table_name: Option<String>,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.import_parquet(&PathBuf::from(path), table_name.as_deref())
}

#[tauri::command]
fn import_json_native(
    window: Window,
    state: State<'_, AppState>,
    path: String,
    table_name: Option<String>,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.import_json_file(&PathBuf::from(path), table_name.as_deref())
}

#[tauri::command]
fn import_xlsx_native(
    window: Window,
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<ImportedTablePayload>, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.import_xlsx(&PathBuf::from(path))
}

#[tauri::command]
fn import_xlsx_sheet_native(
    window: Window,
    state: State<'_, AppState>,
    path: String,
    sheet_name: Option<String>,
    table_name: Option<String>,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.import_xlsx_sheet(
        &PathBuf::from(path),
        sheet_name.as_deref(),
        table_name.as_deref(),
    )
}

#[tauri::command]
fn refresh_table_native(
    window: Window,
    state: State<'_, AppState>,
    request: pbi::m_loader::RefreshTableRequest,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    pbi::m_loader::refresh_single_table(&request, &engine.db)
}

#[tauri::command]
fn refresh_pbip_tables(
    window: Window,
    state: State<'_, AppState>,
    path: String,
) -> Result<RefreshPbipResult, String> {
    let engine = state.engine_for(window.label())?;
    let summary = pbi::pbip::open_pbip_project(&PathBuf::from(path), Some(&engine.db))?;
    Ok(RefreshPbipResult {
        loaded_tables: summary.loaded_tables,
        warnings: summary.warnings,
    })
}

#[tauri::command]
fn query_duckdb(window: Window, state: State<'_, AppState>, sql: String) -> Result<SqlQueryResult, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.query_sql(&sql)
}

#[tauri::command]
fn list_duckdb_tables(window: Window, state: State<'_, AppState>) -> Result<Vec<TableSummary>, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.list_tables()
}

#[tauri::command]
fn get_table_preview(
    window: Window,
    state: State<'_, AppState>,
    table_name: String,
    limit: Option<usize>,
) -> Result<SqlQueryResult, String> {
    let engine = state.engine_for(window.label())?;
    engine.db.get_table_preview(&table_name, limit.unwrap_or(500))
}

#[tauri::command]
fn open_pbip_project(
    window: Window,
    state: State<'_, AppState>,
    path: String,
) -> Result<PbiProjectSummary, String> {
    let engine = state.engine_for(window.label())?;
    let summary = pbi::pbip::open_pbip_project(&PathBuf::from(path), Some(&engine.db))?;
    // Sync loaded tables, relationships, and measures into native Rust DaxModel
    if !summary.loaded_tables.is_empty() {
        let sync_payload = DaxModelSyncPayload {
            tables: summary
                .loaded_tables
                .iter()
                .map(|t| {
                    let sort_by_columns = summary
                        .tables
                        .iter()
                        .find(|tm| tm.name.eq_ignore_ascii_case(&t.table_name))
                        .map(|tm| {
                            tm.columns
                                .iter()
                                .filter_map(|c| c.sort_by_column.as_ref().map(|sb| (c.name.clone(), sb.clone())))
                                .collect::<HashMap<String, String>>()
                        })
                        .unwrap_or_default();
                    // v0.11 Rodada 2 Frente F: carry the TMDL formatString
                    // per column so the DAX Query View's integer/year
                    // columns don't get a grouping thousand separator that
                    // isn't in the model's own format (see
                    // `dax::query_view::qexec::DaxQueryColumn::format_string`).
                    let column_format_strings = summary
                        .tables
                        .iter()
                        .find(|tm| tm.name.eq_ignore_ascii_case(&t.table_name))
                        .map(|tm| {
                            tm.columns
                                .iter()
                                .filter_map(|c| c.format_string.as_ref().map(|fs| (c.name.clone(), fs.clone())))
                                .collect::<HashMap<String, String>>()
                        })
                        .unwrap_or_default();
                    dax::DaxTableInput { calculation_group: None, 
                        name: t.table_name.clone(),
                        columns: t.columns.iter().map(|c| c.name.clone()).collect(),
                        rows: t.rows.clone(),
                        column_types: vec![],
                        duckdb_table: Some(t.table_name.clone()),
                        sort_by_columns, is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new(),
                        column_format_strings,
                    }
                })
                .collect(),
            relationships: summary
                .relationships
                .iter()
                .map(|r| dax::DaxRelationshipInput {
                    from_table: r.from_table.clone(),
                    from_column: r.from_column.clone(),
                    to_table: r.to_table.clone(),
                    to_column: r.to_column.clone(),
                    cross_filter_direction: r.cross_filter_direction.clone(),
                    is_active: r.is_active, cardinality: "N:1".into(), })
                .collect(),
            measures: summary
                .tables
                .iter()
                .flat_map(|t| t.measures.iter())
                .map(|m| dax::DaxMeasureInput {
                    name: m.name.clone(),
                    table_name: m.table_name.clone(),
                    formula: m.expression.clone(),
                    // v0.11 Rodada 2 Frente F (bugfix): carry the TMDL
                    // formatString here too, same as `column_format_strings`
                    // above, so a DEFINE MEASURE referencing this measure in
                    // the DAX Query View can inherit its format.
                    format_string: m.format_string.clone(),
                })
                .collect(),
            // v0.13 Frente B: UDF library, read from `functions.tmdl` by
            // `pbi::pbip::open_pbip_project` into `summary.functions`.
            functions: summary
                .functions
                .iter()
                .map(|f| dax::DaxUdfInput {
                    name: f.name.clone(),
                    params: f.params.clone(),
                    body: f.body.clone(),
                })
                .collect(),
        };
        if let Ok(mut guard) = engine.dax_model.lock() {
            guard.sync_from_payload(sync_payload);
        }
    }
    Ok(summary)
}

#[tauri::command]
fn open_pbix_file(path: String) -> Result<PbiProjectSummary, String> {
    pbi::pbix::open_pbix_file(&PathBuf::from(path))
}

#[tauri::command]
fn save_pbip_project(target_dir: String, payload: ExportPbipPayload) -> Result<String, String> {
    pbi::pbip_writer::save_pbip_project(&PathBuf::from(target_dir), &payload)
}

/// Grava texto arbitrário num caminho absoluto escolhido pelo diálogo de
/// salvar do Tauri (plugin dialog). Usado pela exportação `.insight`: o
/// frontend monta o JSON e pede o caminho via `save()` do plugin-dialog;
/// este comando só escreve, sem silenciar erros (ver bug #1 do v0.12-D:
/// o `<a download>` antigo falhava sem aviso dentro do webview Tauri).
#[tauri::command]
fn save_text_file(path: String, content: String) -> Result<String, String> {
    let target = PathBuf::from(&path);
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Falha ao preparar o diretório de destino: {e}"))?;
        }
    }
    std::fs::write(&target, content)
        .map_err(|e| format!("Falha ao gravar o arquivo em {}: {e}", target.display()))?;
    Ok(path)
}

#[tauri::command]
fn sync_model_to_rust(
    window: Window,
    state: State<'_, AppState>,
    payload: DaxModelSyncPayload,
) -> Result<usize, String> {
    let engine = state.engine_for(window.label())?;
    let count = payload.tables.len();

    // Step 1: lock only the DB connection, load (or decide to reuse) every
    // duckdb_table-backed table, then release the lock before ever touching
    // dax_model. Never hold both locks at once, and never acquire them in
    // the reverse order anywhere else (see docs/RUST_ENGINE_2.md §3 step 2).
    // Both locks belong to THIS window's engine only.
    let freshly_loaded: HashMap<String, (u64, dax::DaxTableData)>;
    {
        let conn_guard = engine
            .db
            .connection()
            .lock()
            .map_err(|_| "Lock DuckDB corrompido".to_string())?;
        // v0.14 Rodada 2, Frente K (docs/V014.md §"Rodada 2"): orçamento de
        // memória ANTES de carregar. Estima (schema + COUNT(*), nunca puxa
        // linhas) o custo das tabelas que vão ser (re)carregadas agora e
        // avisa a janela quando passar do limite configurado — nunca
        // recusa a carga por conta própria (regra "nada de automação
        // silenciosa"/"sem recusar em silêncio").
        let pre_estimates = dax::duckdb_load::estimate_tables_memory_from_duckdb(&conn_guard, &payload.tables);
        let pre_total: u64 = pre_estimates.iter().map(|t| t.estimated_bytes).sum();
        let limit = dax::duckdb_load::get_memory_limit_bytes();
        if pre_total > limit {
            let _ = window.emit(
                "model-memory-warning",
                serde_json::json!({
                    "estimatedBytes": pre_total,
                    "limitBytes": limit,
                    "tables": pre_estimates.iter().map(|t| &t.table).collect::<Vec<_>>(),
                }),
            );
        }
        freshly_loaded = dax::duckdb_load::load_changed_tables(&conn_guard, &payload.tables);
        drop(conn_guard);
    }

    // Step 2: now lock dax_model (db lock is already released).
    let mut guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    guard.sync_from_payload_with_duckdb(payload, freshly_loaded);
    Ok(count)
}

/// v0.12 Frente A2 (RLS): loads role definitions (from TMDL
/// `definition/roles/*.tmdl` via `open_pbip_project`, or the UI's own role
/// editor in `GovernanceView.tsx`). Independent from `sync_model_to_rust` so
/// switching "view as role" never requires resyncing the whole model.
#[tauri::command]
fn set_rls_roles(window: Window, state: State<'_, AppState>, roles: Vec<dax::DaxRoleInput>) -> Result<(), String> {
    let engine = state.engine_for(window.label())?;
    let mut guard = engine.dax_model.lock().map_err(|_| "Lock DaxModel corrompido".to_string())?;
    guard.roles = roles;
    // Dropping active roles no longer defined avoids a stale "visualizar
    // como papel" silently keeping an old filter active.
    let known: std::collections::HashSet<String> =
        guard.roles.iter().map(|r| r.name.to_lowercase()).collect();
    guard.active_roles.retain(|r| known.contains(&r.to_lowercase()));
    Ok(())
}

/// v0.12 Frente A2 (RLS): "visualizar como papel". Empty = Admin geral
/// (sem restrição). Vários papéis simultâneos unem (OR) as linhas visíveis
/// por tabela — ver `dax::build_rls_row_masks`.
#[tauri::command]
fn set_active_roles(window: Window, state: State<'_, AppState>, roles: Vec<String>) -> Result<(), String> {
    let engine = state.engine_for(window.label())?;
    let mut guard = engine.dax_model.lock().map_err(|_| "Lock DaxModel corrompido".to_string())?;
    guard.active_roles = roles;
    Ok(())
}

/// v0.12 Frente A2 (RLS): usuário simulado para `USERPRINCIPALNAME()`/
/// `USERNAME()` dentro de uma `tablePermission`. Vazio por padrão.
#[tauri::command]
fn set_simulated_user(window: Window, state: State<'_, AppState>, user: String) -> Result<(), String> {
    let engine = state.engine_for(window.label())?;
    let mut guard = engine.dax_model.lock().map_err(|_| "Lock DaxModel corrompido".to_string())?;
    guard.simulated_user = user;
    Ok(())
}

#[tauri::command]
fn evaluate_dax_native(
    window: Window,
    state: State<'_, AppState>,
    expression: String,
    filters: Option<Vec<NativeFilterInput>>,
) -> Result<NativeDaxEvalResult, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    let ctx = build_filter_context(&filters.unwrap_or_default(), &guard);
    let val = guard.evaluate_dax(&expression, &ctx)?;
    Ok(NativeDaxEvalResult {
        display: val.as_display_string(),
        value: val.to_json(),
    })
}

#[tauri::command]
fn evaluate_dax_batch_native(
    window: Window,
    state: State<'_, AppState>,
    items: Vec<(String, String, Vec<NativeFilterInput>)>,
) -> Result<HashMap<String, JsonValue>, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    let mut out = HashMap::with_capacity(items.len());
    for (key, expr, flist) in items {
        let ctx = build_filter_context(&flist, &guard);
        let val = guard.evaluate_dax(&expr, &ctx).unwrap_or(dax::DaxValue::Blank);
        out.insert(key, val.to_json());
    }
    Ok(out)
}

#[tauri::command]
fn query_visual_native(
    window: Window,
    state: State<'_, AppState>,
    request: dax::query_planner::NativeVisualQueryRequest,
) -> Result<dax::query_planner::NativeVisualQueryResult, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    // v0.11 Frente A: tenta o pushdown para o DuckDB antes do motor DAX (ver
    // dax::pushdown); cai no caminho de sempre em qualquer rejeição/erro.
    let conn = engine.db.connection().lock().map_err(|_| "Lock DuckDB corrompido".to_string())?;
    dax::query_planner::execute_visual_query_with_conn(&guard, &request, Some(&conn))
}

/// v0.11 Rodada 2, Frente E: native "table" visual query over ALL rows of
/// the model (no 5.000-row preview cap), with server-side sort/Top N and
/// offset/limit pagination so a 10M-row table never crosses IPC at once.
#[tauri::command]
fn query_table_native(
    window: Window,
    state: State<'_, AppState>,
    request: dax::query_planner::NativeTableQueryRequest,
) -> Result<dax::query_planner::NativeTableQueryResult, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    dax::query_planner::execute_table_query(&guard, &request)
}

/// v0.11 Rodada 2, Frente E: native "scatter" visual query, with
/// deterministic Power-BI-style point sampling (default ~3.500 points).
#[tauri::command]
fn query_scatter_native(
    window: Window,
    state: State<'_, AppState>,
    request: dax::query_planner::NativeScatterQueryRequest,
) -> Result<dax::query_planner::NativeScatterQueryResult, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    dax::query_planner::execute_scatter_query(&guard, &request)
}

#[tauri::command]
fn dax_query_execute(
    window: Window,
    state: State<'_, AppState>,
    query: String,
    opts: Option<dax::query_view::DaxQueryOptions>,
) -> Result<dax::query_view::DaxQueryExecuteResult, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    Ok(dax::query_view::execute_query(&guard, &query, &opts.unwrap_or_default()))
}

#[tauri::command]
fn dax_validate(
    window: Window,
    state: State<'_, AppState>,
    expression: String,
    context: String,
    table: Option<String>,
) -> Result<dax::query_view::ValidationResult, String> {
    let ctx = dax::query_view::ValidateContext::parse(&context)
        .ok_or_else(|| format!("Contexto de validação desconhecido: '{}'.", context))?;
    let engine = state.engine_for(window.label())?;
    let guard = engine
        .dax_model
        .lock()
        .map_err(|_| "Lock DaxModel corrompido".to_string())?;
    Ok(dax::query_view::validate_expression(&guard, &expression, ctx, table.as_deref()))
}

#[tauri::command]
fn check_for_updates(
    state: State<'_, AppState>,
    current_version: String,
) -> Result<updater::UpdateCheckResult, String> {
    let (result, pending) = updater::check_for_updates(&current_version)?;
    *state
        .pending_update
        .lock()
        .map_err(|_| "Lock do updater corrompido".to_string())? = pending;
    Ok(result)
}

#[tauri::command]
fn download_and_install_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<updater::UpdateInstallResult, String> {
    let pending = state
        .pending_update
        .lock()
        .map_err(|_| "Lock do updater corrompido".to_string())?
        .clone()
        .ok_or_else(|| {
            "Nenhuma atualização verificada pendente. Verifique atualizações novamente.".to_string()
        })?;
    let result = updater::download_and_install_update(&pending)?;
    // No Windows, o `.msi` precisa que o app saia para o instalador
    // substituir os arquivos em uso; dá tempo do frontend mostrar a
    // mensagem antes de fechar.
    if cfg!(windows) && result.installed && result.needs_restart {
        let handle = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(800));
            handle.exit(0);
        });
    }
    Ok(result)
}

// ---------------------------------------------------------------------
// Conectores nativos de banco de dados (v0.8.0) — ver connectors::manager
// ---------------------------------------------------------------------

#[tauri::command]
fn db_connect(
    window: Window,
    state: State<'_, AppState>,
    config: ConnectorConfig,
    persist_credential_key: Option<String>,
) -> Result<DbConnectionInfo, String> {
    let engine = state.engine_for(window.label())?;
    let password = config.extract_password();
    let info = engine.connections.connect(&engine.db, config)?;
    if let (Some(key), Some(pw)) = (persist_credential_key, password) {
        if !pw.is_empty() {
            state.credentials.set(&key, &pw)?;
        }
    }
    Ok(info)
}

#[tauri::command]
fn db_list_schemas(
    window: Window,
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<Vec<DbSchemaInfo>, String> {
    let engine = state.engine_for(window.label())?;
    engine.connections.list_schemas(&engine.db, &connection_id)
}

#[tauri::command]
fn db_list_tables(
    window: Window,
    state: State<'_, AppState>,
    connection_id: String,
    schema: Option<String>,
) -> Result<Vec<DbTableInfo>, String> {
    let engine = state.engine_for(window.label())?;
    engine
        .connections
        .list_tables(&engine.db, &connection_id, schema.as_deref())
}

#[tauri::command]
fn db_preview_table(
    window: Window,
    state: State<'_, AppState>,
    connection_id: String,
    schema: String,
    table: String,
    limit: Option<usize>,
) -> Result<PreviewResult, String> {
    let engine = state.engine_for(window.label())?;
    engine.connections.preview_table(
        &engine.db,
        &connection_id,
        &schema,
        &table,
        limit.unwrap_or(500),
    )
}

#[tauri::command]
fn db_query_preview(
    window: Window,
    state: State<'_, AppState>,
    connection_id: String,
    sql: String,
    limit: Option<usize>,
) -> Result<PreviewResult, String> {
    let engine = state.engine_for(window.label())?;
    engine
        .connections
        .query_preview(&engine.db, &connection_id, &sql, limit.unwrap_or(500))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(tag = "mode")]
enum DbImportSourcePayload {
    Table { schema: String, table: String },
    Sql { sql: String },
}

#[tauri::command]
fn db_import_table(
    window: Window,
    state: State<'_, AppState>,
    connection_id: String,
    source: DbImportSourcePayload,
    target_table_name: String,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    let source = match source {
        DbImportSourcePayload::Table { schema, table } => ImportSource::Table { schema, table },
        DbImportSourcePayload::Sql { sql } => ImportSource::Sql(sql),
    };
    engine
        .connections
        .import_table(&engine.db, &connection_id, source, &target_table_name)
}

#[tauri::command]
fn db_disconnect(window: Window, state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    let engine = state.engine_for(window.label())?;
    engine.connections.disconnect(&engine.db, &connection_id)
}

/// Usado pelo botão "Atualizar Dados" para tabelas de origem `db`:
/// reconecta efemeramente usando a senha guardada no keyring (identificada
/// por `credential_key`, nunca pelo `connection_id` de sessão, que não é
/// estável entre execuções do app), reimporta e desconecta em seguida.
#[tauri::command]
fn db_refresh_import(
    window: Window,
    state: State<'_, AppState>,
    config: ConnectorConfig,
    credential_key: Option<String>,
    source: DbImportSourcePayload,
    target_table_name: String,
) -> Result<ImportedTablePayload, String> {
    let engine = state.engine_for(window.label())?;
    let password = match &credential_key {
        Some(key) => state.credentials.get(key)?,
        None => None,
    };
    let full_config = config.with_password(password);
    let info = engine.connections.connect(&engine.db, full_config)?;
    let source = match source {
        DbImportSourcePayload::Table { schema, table } => ImportSource::Table { schema, table },
        DbImportSourcePayload::Sql { sql } => ImportSource::Sql(sql),
    };
    let result = engine.connections.import_table(
        &engine.db,
        &info.connection_id,
        source,
        &target_table_name,
    );
    let _ = engine.connections.disconnect(&engine.db, &info.connection_id);
    result
}

// ---------------------------------------------------------------------
// Credenciais seguras (chaveiro Linux Secret Service) — v0.8.0
// ---------------------------------------------------------------------

#[tauri::command]
fn credentials_set(state: State<'_, AppState>, key: String, secret: String) -> Result<(), String> {
    state.credentials.set(&key, &secret)
}

#[tauri::command]
fn credentials_get_exists(state: State<'_, AppState>, key: String) -> Result<bool, String> {
    state.credentials.exists(&key)
}

#[tauri::command]
fn credentials_delete(state: State<'_, AppState>, key: String) -> Result<(), String> {
    state.credentials.delete(&key)
}

/// Usado exclusivamente pela migração da chave Gemini (`aiConfig.ts`):
/// lê o valor salvo no chaveiro para reconstituir a sessão de IA em
/// memória do frontend sem jamais persistir a chave fora do keyring.
#[tauri::command]
fn credentials_get(state: State<'_, AppState>, key: String) -> Result<Option<String>, String> {
    state.credentials.get(&key)
}

// ---------------------------------------------------------------------
// Cache colunar de projeto (v0.11 Frente B) — ver project_store::.
// ---------------------------------------------------------------------

/// Diretório-base para o cache de sessão interna (sem arquivo .insight
/// salvo em disco): `<app_data_dir>/projects/<hash(project_key)>/`.
/// Usa `dirs::data_dir()` diretamente (mesmo padrão de
/// `migrate_legacy_app_dirs`), sem depender do `AppHandle`.
fn app_cache_base_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("VetroBI")
}

#[tauri::command]
fn project_cache_save(
    window: Window,
    state: State<'_, AppState>,
    project_key: String,
    tables: Vec<project_store::TableCacheMeta>,
    dir: Option<String>,
) -> Result<project_store::SaveOutcome, String> {
    let engine = state.engine_for(window.label())?;
    let base = app_cache_base_dir();
    let cache_dir = project_store::resolve_cache_dir(&project_key, &base, dir.as_deref())?;
    let conn = engine.db.connection().lock().map_err(|_| "Lock DuckDB corrompido".to_string())?;
    project_store::save_project_cache(&conn, &cache_dir, &tables, env!("CARGO_PKG_VERSION"))
}

#[tauri::command]
fn project_cache_load(
    window: Window,
    state: State<'_, AppState>,
    project_key: String,
    tables: Vec<project_store::TableCacheMeta>,
    dir: Option<String>,
) -> Result<project_store::LoadOutcome, String> {
    let engine = state.engine_for(window.label())?;
    let base = app_cache_base_dir();
    let cache_dir = project_store::resolve_cache_dir(&project_key, &base, dir.as_deref())?;
    let conn = engine.db.connection().lock().map_err(|_| "Lock DuckDB corrompido".to_string())?;
    project_store::load_project_cache(&conn, &cache_dir, &tables)
}

#[tauri::command]
fn project_cache_info(
    project_key: String,
    tables: Vec<project_store::TableCacheMeta>,
    dir: Option<String>,
) -> Result<project_store::CacheInfo, String> {
    let base = app_cache_base_dir();
    let cache_dir = project_store::resolve_cache_dir(&project_key, &base, dir.as_deref())?;
    Ok(project_store::cache_info(&cache_dir, &tables))
}

#[tauri::command]
fn project_cache_invalidate(
    project_key: String,
    dir: Option<String>,
) -> Result<(), String> {
    let base = app_cache_base_dir();
    let cache_dir = project_store::resolve_cache_dir(&project_key, &base, dir.as_deref())?;
    project_store::invalidate_cache(&cache_dir)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Migra dados do PrismBI (identifier antigo) para o VetroBI ANTES de
    // qualquer janela/webview ser criada — veja migrate_legacy.rs. Usa a
    // crate `dirs` diretamente (sem AppHandle) para rodar o mais cedo
    // possível em run(), sem depender da inicialização do Tauri.
    migrate_legacy::migrate_legacy_app_dirs(
        &[
            dirs::data_dir(),
            dirs::config_dir(),
            dirs::cache_dir(),
            dirs::data_local_dir(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>(),
    );

    let db = DuckDbStore::new_in_memory().expect("Falha ao inicializar DuckDB nativo");
    // Motor da janela "main": pré-cria aqui (em vez de deixar o primeiro
    // comando criar on-demand) só para reaproveitar o `db` já aberto acima
    // sem custo extra de abrir outra conexão DuckDB em memória.
    let main_engine = WindowEngine {
        db,
        dax_model: Mutex::new(DaxModel::new()),
        connections: ConnectionManager::new(),
    };
    let mut initial_engines = HashMap::new();
    initial_engines.insert("main".to_string(), Arc::new(main_engine));

    tauri::Builder::default()
        // Frente C (v0.13): precisa ser o PRIMEIRO plugin registrado (doc do
        // plugin). Segunda instância manda o arquivo (.pbip/.pbix/.insight)
        // para esta via o evento `vetrobi://open-file` — ver `get_startup_file`
        // (fim deste arquivo) e `src/App.tsx`.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            cli::notify_second_instance(app, &argv);
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            engines: Mutex::new(initial_engines),
            pending_update: Mutex::new(None),
            credentials: Box::new(NativeKeyringStore::new()),
        })
        // v0.14 Frente G: ao fechar QUALQUER janela, libera o `WindowEngine`
        // dela (DuckDB + DaxModel + conexões) — sem isso, abrir e fechar
        // janelas acumula memória para sempre. Ver `AppState::drop_engine`
        // e o teste de ciclo de vida em `tests_window_engine.rs`.
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                if let Some(state) = window.try_state::<AppState>() {
                    state.drop_engine(window.label());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_engine_info,
            import_csv_native,
            import_parquet_native,
            import_json_native,
            import_xlsx_native,
            import_xlsx_sheet_native,
            refresh_table_native,
            refresh_pbip_tables,
            query_duckdb,
            list_duckdb_tables,
            get_table_preview,
            open_pbip_project,
            open_pbix_file,
            save_pbip_project,
            save_text_file,
            sync_model_to_rust,
            set_rls_roles,
            set_active_roles,
            set_simulated_user,
            evaluate_dax_native,
            evaluate_dax_batch_native,
            query_visual_native,
            dax_query_execute,
            dax_validate,
            query_table_native,
            query_scatter_native,
            check_for_updates,
            download_and_install_update,
            db_connect,
            db_list_schemas,
            db_list_tables,
            db_preview_table,
            db_query_preview,
            db_import_table,
            db_disconnect,
            db_refresh_import,
            credentials_set,
            credentials_get_exists,
            credentials_delete,
            credentials_get,
            etl::commands::etl_load_raw,
            etl::commands::etl_preview,
            etl::commands::etl_apply,
            etl::commands::etl_to_m,
            etl::commands::etl_from_m,
            etl::commands::etl_step_m,
            project_cache_save,
            project_cache_load,
            project_cache_info,
            project_cache_invalidate,
            dax::uniqueness::column_uniqueness,
            validate_udf_definition,
            cli::startup::get_startup_file,
            export_visual_csv,
            export_visual_xlsx,
            export_matrix_xlsx,
            save_binary_file,
            export_report_pdf,
            model_memory_report,
            set_model_memory_limit_mb,
        ])
        .run(tauri::generate_context!())
        .expect("Erro ao executar VetroBI");
}

/// v0.13 Frente B: validates a UDF library entry (name + raw params text +
/// raw body text) against the real Rust parser
/// (`dax::udf::parse_udf_definition`), WITHOUT touching `AppState` — called
/// by `UdfLibraryModal.tsx` on save, so the UI can show "aceito pelo
/// motor" / the exact parse error (recursion itself can only be detected
/// at call time, not here; the signature/body syntax, parameter grammar
/// and native-name collision are all caught here).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UdfValidationResult {
    pub ok: bool,
    pub error: Option<String>,
    /// Rebuilt signature text (e.g. `(x: SCALAR VAL, t: TABLE)`), present
    /// only when `ok`. Used by the UI/autocomplete as the canonical display
    /// form once the engine has normalized defaults (bare `x` -> `ANYVAL VAL`).
    pub signature: Option<String>,
}

#[tauri::command]
fn validate_udf_definition(name: String, params: String, body: String) -> UdfValidationResult {
    match dax::udf::parse_udf_definition(&name, &params, &body) {
        Ok(def) => UdfValidationResult { ok: true, error: None, signature: Some(def.signature()) },
        Err(e) => UdfValidationResult { ok: false, error: Some(e), signature: None },
    }
}

// ---------------------------------------------------------------------
// v0.13 Rodada 2, Frente D (docs/V013.md §D): exportação de visual
// (CSV/XLSX dos dados agregados e filtrados, já computados no frontend —
// ver `export/mod.rs`) e PDF do relatório. Wrappers finos sobre
// `export::*`, acrescentados aqui no FIM do arquivo (regra da rodada).
// ---------------------------------------------------------------------

/// CSV dos dados AGREGADOS que o visual mostra (menu "..." -> "Exportar
/// dados"), respeitando todos os filtros já aplicados pelo frontend na
/// consulta que gerou `rows`/`columns`.
#[tauri::command]
fn export_visual_csv(
    columns: Vec<export::ExportColumn>,
    rows: Vec<Vec<JsonValue>>,
    path: String,
) -> Result<usize, String> {
    export::export_visual_csv(&columns, &rows, &PathBuf::from(path))
}

/// Excel (.xlsx) dos dados AGREGADOS que o visual mostra, com os tipos
/// certos (número/data/texto) e o formato de número da medida.
#[tauri::command]
fn export_visual_xlsx(
    columns: Vec<export::ExportColumn>,
    rows: Vec<Vec<JsonValue>>,
    path: String,
) -> Result<usize, String> {
    export::export_visual_xlsx(&columns, &rows, &PathBuf::from(path))
}

/// Grava bytes arbitrários (PNG de um visual) no caminho escolhido pelo
/// diálogo nativo de salvar — par binário de `save_text_file`.
#[tauri::command]
fn save_binary_file(path: String, bytes: Vec<u8>) -> Result<String, String> {
    export::save_binary(&PathBuf::from(&path), &bytes)?;
    Ok(path)
}

/// PDF multipágina do relatório (uma página do relatório por folha), a
/// partir de PNGs já renderizados em 2x pelo frontend — ver
/// `export::export_report_pdf` para a justificativa da abordagem.
#[tauri::command]
fn export_report_pdf(
    pages: Vec<export::PdfPageInput>,
    path: String,
    page_size: export::PdfPageSize,
) -> Result<usize, String> {
    export::export_report_pdf(&pages, &PathBuf::from(path), page_size)
}

// ---------------------------------------------------------------------
// v0.14 Rodada 1, Frente I (docs/V014.md §I): exportação da MATRIZ
// hierárquica com cabeçalho de coluna multinível MESCLADO e linhas de
// subtotal/Total geral em NEGRITO, como aparece na tela — acrescentado
// aqui no FIM do arquivo (regra da rodada). CSV não precisa de comando
// novo: o contrato `ExportColumn`/`rows` de `export_visual_csv` já é
// suficiente (colunas de nível de linha são só texto, com célula vazia
// quando o nível não aplica à linha — ver `buildExportFromMatrix` no TS).
#[tauri::command]
fn export_matrix_xlsx(
    columns: Vec<export::ExportColumn>,
    rows: Vec<Vec<JsonValue>>,
    header_cells: Vec<export::MatrixHeaderCell>,
    header_row_count: u32,
    row_meta: Vec<export::MatrixRowMeta>,
    row_level_column_count: u16,
    path: String,
) -> Result<usize, String> {
    export::export_matrix_xlsx(
        &columns,
        &rows,
        &header_cells,
        header_row_count,
        &row_meta,
        row_level_column_count,
        &PathBuf::from(path),
    )
}

// ---------------------------------------------------------------------
// v0.14 Rodada 2, Frente K (docs/V014.md §"Rodada 2"): orçamento de
// memória do modelo DAX. Acrescentados aqui no FIM do arquivo, como
// pedido pelas regras duras da rodada. Ver `dax::duckdb_load` para a
// estimativa em si (por tabela/coluna, antes e depois de carregar).
// ---------------------------------------------------------------------

/// Relatório de memória do modelo da JANELA atual: por tabela/coluna,
/// bytes estimados (exatos, a partir do `DaxTableData` já carregado) e se
/// o total passa do limite configurado. Mostrado, por exemplo, nas
/// informações do motor ou num futuro Analisador de Desempenho (ver
/// `tauriBridge.ts` -> `modelMemoryReport`).
#[tauri::command]
fn model_memory_report(window: Window, state: State<'_, AppState>) -> Result<dax::duckdb_load::ModelMemoryReport, String> {
    let engine = state.engine_for(window.label())?;
    let guard = engine.dax_model.lock().map_err(|_| "Lock DaxModel corrompido".to_string())?;
    Ok(dax::duckdb_load::build_model_memory_report(&guard.tables))
}

/// Ajusta o limite de memória (em MiB) usado para decidir se um aviso
/// (`model-memory-warning`, emitido em `sync_model_to_rust`) deve disparar
/// antes de uma carga. Global por processo, não por janela (preferência
/// da máquina, não do projeto) — ver `dax::duckdb_load::set_memory_limit_bytes`.
#[tauri::command]
fn set_model_memory_limit_mb(mb: u64) -> Result<(), String> {
    dax::duckdb_load::set_memory_limit_bytes(mb.saturating_mul(1024 * 1024));
    Ok(())
}
