//! Loads a DAX model table directly from DuckDB (all rows, typed), instead
//! of going through the frontend's `PREVIEW_ROW_LIMIT`-capped JSON rows. See
//! `docs/RUST_ENGINE_2.md` §3 step 2.
//!
//! Also tracks, independently from both the DB connection lock and the
//! `DaxModel` lock, the version a table was last loaded at (`LAST_SYNC_VERSIONS`)
//! and a load counter used by tests to assert the cache actually skips
//! reloading unchanged tables (`LOAD_COUNT`).

use super::{functions, ColumnType, DaxValue};
use duckdb::types::ValueRef;
use duckdb::Connection;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

static LAST_SYNC_VERSIONS: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
thread_local! {
    // Per thread: cargo runs tests in parallel threads, and a process-wide
    // counter made the cache test flaky. Loads run on the calling thread.
    static LOAD_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn last_sync_versions() -> &'static Mutex<HashMap<String, u64>> {
    LAST_SYNC_VERSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn get_last_sync_version(table_name: &str) -> Option<u64> {
    last_sync_versions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&table_name.to_lowercase())
        .copied()
}

pub fn set_last_sync_version(table_name: &str, version: u64) {
    last_sync_versions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(table_name.to_lowercase(), version);
}

/// Test hook: how many times `load_table_from_duckdb` actually ran a
/// `SELECT *` against DuckDB (as opposed to being skipped by the version
/// cache). Not reset automatically between tests; each test that relies on
/// it should read the counter before and after its own operations.
pub fn load_count_for_test() -> u64 {
    LOAD_COUNT.with(|c| c.get())
}

pub(crate) fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// DAX/Excel serial epoch offset: days between 1899-12-30 (serial 0) and
/// 1970-01-01, matching `functions::SERIAL_EPOCH_OFFSET_DAYS` (private there).
const SERIAL_EPOCH_OFFSET_DAYS: f64 = 25_569.0;

fn duckdb_type_to_column_type(duck_type: &str) -> ColumnType {
    let up = duck_type.to_uppercase();
    if up.contains("BOOL") {
        ColumnType::Boolean
    } else if up.contains("DATE") || up.contains("TIME") {
        ColumnType::Date
    } else if up.contains("DECIMAL")
        || up.contains("DOUBLE")
        || up.contains("FLOAT")
        || up.contains("NUMERIC")
        || up.contains("REAL")
    {
        ColumnType::Decimal
    } else if up.contains("INT") {
        ColumnType::Integer
    } else {
        ColumnType::Text
    }
}

/// Resolves the effective `ColumnType` for a loaded column: an explicit
/// frontend-declared type (`column_types[i]`, same vocabulary as the JSON
/// path: text/number/date/boolean/currency/percentage) wins; otherwise falls
/// back to the structural DuckDB type. `number`/`percentage` are refined to
/// Integer when the DuckDB column itself is an integral type (no need to
/// rescan values the way the JSON path does, since DuckDB already knows).
fn effective_column_type(declared: Option<&str>, base: ColumnType) -> ColumnType {
    match declared.map(|s| s.trim().to_lowercase()).as_deref() {
        Some("text") => ColumnType::Text,
        Some("currency") => ColumnType::Currency,
        Some("boolean") => ColumnType::Boolean,
        Some("date") => ColumnType::Date,
        Some("number") | Some("percentage") => {
            if matches!(base, ColumnType::Integer) {
                ColumnType::Integer
            } else {
                ColumnType::Decimal
            }
        }
        _ => base,
    }
}

fn int_to_dax(i: i64, ct: ColumnType) -> DaxValue {
    match ct {
        ColumnType::Currency => DaxValue::Currency(i.saturating_mul(10_000)),
        ColumnType::Decimal => DaxValue::Decimal(i as f64),
        ColumnType::Text => DaxValue::Text(i.to_string()),
        ColumnType::Boolean => DaxValue::Boolean(i != 0),
        ColumnType::Date => DaxValue::DateTime(i as f64),
        ColumnType::Integer => DaxValue::Integer(i),
    }
}

fn float_to_dax(f: f64, ct: ColumnType) -> DaxValue {
    match ct {
        ColumnType::Currency => DaxValue::Currency((f * 10_000.0).round() as i64),
        ColumnType::Integer => DaxValue::number_smart(f),
        ColumnType::Text => DaxValue::Text(f.to_string()),
        ColumnType::Boolean => DaxValue::Boolean(f != 0.0),
        ColumnType::Date => DaxValue::DateTime(f),
        ColumnType::Decimal => DaxValue::Decimal(f),
    }
}

fn text_to_dax(s: &str, ct: ColumnType) -> DaxValue {
    match ct {
        ColumnType::Date => functions::parse_iso_to_serial(s)
            .map(DaxValue::DateTime)
            .unwrap_or_else(|| DaxValue::Text(s.to_string())),
        ColumnType::Currency => s
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .map(|f| DaxValue::Currency((f * 10_000.0).round() as i64))
            .unwrap_or_else(|_| DaxValue::Text(s.to_string())),
        ColumnType::Boolean => {
            let l = s.trim().to_lowercase();
            DaxValue::Boolean(l == "true" || l == "1" || l == "sim")
        }
        ColumnType::Integer | ColumnType::Decimal => s
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .map(DaxValue::number_smart)
            .unwrap_or_else(|_| DaxValue::Text(s.to_string())),
        ColumnType::Text => DaxValue::Text(s.to_string()),
    }
}

pub(crate) fn value_ref_to_dax(vref: ValueRef<'_>, ct: ColumnType) -> DaxValue {
    match vref {
        ValueRef::Null => DaxValue::Blank,
        ValueRef::Boolean(b) => {
            if ct == ColumnType::Text {
                DaxValue::Text(b.to_string())
            } else {
                DaxValue::Boolean(b)
            }
        }
        ValueRef::TinyInt(i) => int_to_dax(i as i64, ct),
        ValueRef::SmallInt(i) => int_to_dax(i as i64, ct),
        ValueRef::Int(i) => int_to_dax(i as i64, ct),
        ValueRef::BigInt(i) => int_to_dax(i, ct),
        ValueRef::HugeInt(i) => int_to_dax(i64::try_from(i).unwrap_or(0), ct),
        ValueRef::UTinyInt(u) => int_to_dax(u as i64, ct),
        ValueRef::USmallInt(u) => int_to_dax(u as i64, ct),
        ValueRef::UInt(u) => int_to_dax(u as i64, ct),
        ValueRef::UBigInt(u) => int_to_dax(u as i64, ct),
        ValueRef::Float(f) => float_to_dax(f as f64, ct),
        ValueRef::Double(d) => float_to_dax(d, ct),
        ValueRef::Decimal(d) => {
            let s = d.to_string();
            float_to_dax(s.parse::<f64>().unwrap_or(0.0), ct)
        }
        ValueRef::Text(bytes) => text_to_dax(&String::from_utf8_lossy(bytes), ct),
        ValueRef::Blob(bytes) => DaxValue::Text(format!("<blob {} bytes>", bytes.len())),
        ValueRef::Date32(days) => DaxValue::DateTime(days as f64 + SERIAL_EPOCH_OFFSET_DAYS),
        ValueRef::Timestamp(_, micros) => {
            DaxValue::DateTime(micros as f64 / 86_400_000_000.0 + SERIAL_EPOCH_OFFSET_DAYS)
        }
        _ => DaxValue::Blank,
    }
}

/// Loads every row of `table_name` from `conn` into a `DaxTableData`.
/// `declared_types` is aligned by index with the resulting column order
/// (DuckDB's own column order), same vocabulary as `DaxTableInput::column_types`.
/// Errors clearly (does not panic) when the table doesn't exist, so the
/// caller can fall back to the JSON preview rows.
pub fn load_table_from_duckdb(
    conn: &Connection,
    table_name: &str,
    declared_types: &[Option<String>],
) -> Result<super::DaxTableData, String> {
    let describe_sql = format!("DESCRIBE {}", quote_ident(table_name));
    let mut stmt = conn.prepare(&describe_sql).map_err(|e| {
        format!(
            "Tabela DuckDB '{}' não encontrada para sincronizar o modelo: {}",
            table_name, e
        )
    })?;
    let schema: Vec<(String, String)> = stmt
        .query_map([], |row| {
            let name: String = row.get(0)?;
            let duck_type: String = row.get(1)?;
            Ok((name, duck_type))
        })
        .map_err(|e| format!("Erro ao ler schema de '{}': {}", table_name, e))?
        .filter_map(Result::ok)
        .collect();

    if schema.is_empty() {
        return Err(format!(
            "Tabela DuckDB '{}' não existe ou não tem colunas (pode não ter sido recarregada ainda nesta sessão)",
            table_name
        ));
    }

    let col_names: Vec<String> = schema.iter().map(|(n, _)| n.clone()).collect();
    let col_types: Vec<ColumnType> = schema
        .iter()
        .enumerate()
        .map(|(idx, (_, duck_type))| {
            let base = duckdb_type_to_column_type(duck_type);
            let declared = declared_types.get(idx).and_then(|o| o.as_deref());
            effective_column_type(declared, base)
        })
        .collect();

    let select_sql = format!("SELECT * FROM {}", quote_ident(table_name));
    let mut stmt = conn
        .prepare(&select_sql)
        .map_err(|e| format!("Erro ao preparar leitura de '{}': {}", table_name, e))?;
    let mut rows_cursor = stmt
        .query([])
        .map_err(|e| format!("Erro ao executar leitura de '{}': {}", table_name, e))?;

    let mut rows: Vec<Vec<DaxValue>> = Vec::new();
    while let Some(row) = rows_cursor
        .next()
        .map_err(|e| format!("Erro ao iterar linhas de '{}': {}", table_name, e))?
    {
        let mut r = Vec::with_capacity(col_names.len());
        for (idx, ct) in col_types.iter().enumerate().take(col_names.len()) {
            let v = match row.get_ref(idx) {
                Ok(vref) => value_ref_to_dax(vref, *ct),
                Err(_) => DaxValue::Blank,
            };
            r.push(v);
        }
        rows.push(r);
    }

    let mut col_index = HashMap::new();
    for (idx, c) in col_names.iter().enumerate() {
        col_index.insert(c.to_lowercase(), idx);
    }

    LOAD_COUNT.with(|c| c.set(c.get() + 1));

    Ok(super::DaxTableData { is_calculated: false, 
        name: table_name.to_string(),
        columns: col_names,
        col_index,
        col_types,
        rows,
        sort_by_columns: HashMap::new(),
    })
}

/// v0.14 Rodada 2, Frente K (`docs/V014.md` §"Rodada 2"): row count of
/// `table_name`, used ONLY to pre-reserve `Vec` capacity before a batched
/// load (avoids the doubling reallocations a `Vec::push` without
/// `with_capacity` does on a 1M+ row table, which is itself a source of
/// transient peak-RAM spikes). Cheap: DuckDB answers `COUNT(*)` from its
/// own table metadata without scanning rows for a simple table scan.
fn table_row_count(conn: &Connection, table_name: &str) -> Result<u64, String> {
    let sql = format!("SELECT COUNT(*) FROM {}", quote_ident(table_name));
    conn.query_row(&sql, [], |row| row.get::<_, i64>(0))
        .map(|n| n.max(0) as u64)
        .map_err(|e| format!("Erro ao contar linhas de '{}': {}", table_name, e))
}

/// v0.11 Frente G (Rodada 2, item 4) / v0.14 Rodada 2 Frente K: batch-reads
/// `table_name` through DuckDB's Arrow interface, one `RecordBatch` at a
/// time, instead of `Statement::query` + per-cell `row.get_ref`. Still
/// produces the SAME `DaxTableData`/`DaxValue` shape as
/// `load_table_from_duckdb` (no storage change, see `docs/RUST_ENGINE_2.md`
/// §5.4/§3 item 2 — that bigger migration is out of scope here); this is
/// only about how fast (and how little peak RAM) the cells take to get
/// copied out of DuckDB.
///
/// Uses `Statement::stream_arrow` (NOT `query_arrow`): per the duckdb crate
/// docs, `query_arrow` executes the statement in DuckDB's regular
/// (materializing) mode and then converts the WHOLE result to Arrow before
/// the iterator yields a single row — i.e. it buffers the full table twice
/// (DuckDB's native result + the Arrow conversion of all of it) before our
/// code even starts copying cells into `rows`. `stream_arrow` runs the
/// statement in DuckDB's streaming execution mode
/// (`duckdb_execute_prepared_streaming`) and converts/yields one chunk at a
/// time, so only ONE batch's worth of Arrow arrays is ever alive alongside
/// the `rows` vector being built — this is the actual fix for the +38%
/// peak RAM `docs/RUST_ENGINE_2.md` §5.8 measured for the old `query_arrow`
/// path (see `tests::bench_load_sweep_1_2_5_million_rows` below for the
/// before/after numbers). `rows` is pre-reserved via `table_row_count` so
/// pushing rows across batch boundaries never doubles-and-copies the
/// whole (growing) `Vec<Vec<DaxValue>>`.
///
/// Falls back to the row-by-row loader for ANY column whose Arrow
/// `DataType` isn't one of the common ones DuckDB actually emits for our
/// supported DAX column types — never half-converts a table.
pub fn load_table_from_duckdb_arrow(
    conn: &Connection,
    table_name: &str,
    declared_types: &[Option<String>],
) -> Result<super::DaxTableData, String> {
    use duckdb::arrow::array::{
        Array, BooleanArray, Date32Array, Decimal128Array, Float32Array, Float64Array, Int16Array, Int32Array,
        Int64Array, Int8Array, LargeStringArray, StringArray, TimestampMicrosecondArray, UInt16Array, UInt32Array,
        UInt64Array, UInt8Array,
    };
    use duckdb::arrow::datatypes::{DataType, TimeUnit};

    let row_count_hint = table_row_count(conn, table_name).unwrap_or(0);

    let select_sql = format!("SELECT * FROM {}", quote_ident(table_name));
    let mut stmt = conn
        .prepare(&select_sql)
        .map_err(|e| format!("Erro ao preparar leitura (arrow) de '{}': {}", table_name, e))?;
    let arrow_iter = stmt
        .stream_arrow(())
        .map_err(|e| format!("Erro ao executar leitura (arrow, streaming) de '{}': {}", table_name, e))?;
    let schema = arrow_iter.get_schema();

    let col_names: Vec<String> = schema.fields().iter().map(|f| f.name().clone()).collect();
    if col_names.is_empty() {
        return Err(format!(
            "Tabela DuckDB '{}' não existe ou não tem colunas (pode não ter sido recarregada ainda nesta sessão)",
            table_name
        ));
    }
    let col_types: Vec<ColumnType> = schema
        .fields()
        .iter()
        .enumerate()
        .map(|(idx, f)| {
            let base = match f.data_type() {
                DataType::Boolean => ColumnType::Boolean,
                DataType::Date32 | DataType::Date64 | DataType::Timestamp(_, _) => ColumnType::Date,
                DataType::Float16 | DataType::Float32 | DataType::Float64 | DataType::Decimal128(_, _) => {
                    ColumnType::Decimal
                }
                DataType::Int8
                | DataType::Int16
                | DataType::Int32
                | DataType::Int64
                | DataType::UInt8
                | DataType::UInt16
                | DataType::UInt32
                | DataType::UInt64 => ColumnType::Integer,
                _ => ColumnType::Text,
            };
            let declared = declared_types.get(idx).and_then(|o| o.as_deref());
            effective_column_type(declared, base)
        })
        .collect();

    let mut rows: Vec<Vec<DaxValue>> = Vec::with_capacity(row_count_hint as usize);
    for batch_res in arrow_iter {
        // `stream_arrow` yields `Result<RecordBatch>` (unlike `query_arrow`'s
        // `Arrow`, which panics on a fetch error); `batch` and every Arrow
        // array it owns are dropped at the end of THIS iteration, before the
        // next batch is fetched from DuckDB.
        let batch = batch_res
            .map_err(|e| format!("Erro ao buscar lote arrow de '{}': {}", table_name, e))?;
        let n = batch.num_rows();
        let n_cols = batch.num_columns();
        // One column extracted to a typed slice/array per batch, reused
        // across all rows of the batch — this is the whole point: avoid
        // one dynamic-dispatch `get_ref` FFI-ish call per CELL.
        let cols: Vec<&dyn Array> = (0..n_cols).map(|c| batch.column(c).as_ref()).collect();
        let base_row_len = rows.len();
        // v0.14 Rodada 2, Frente K: pre-reserve EXACT capacity (`n_cols`)
        // for each row's `Vec<DaxValue>`, instead of `Vec::new()` + N
        // sequential pushes. Rust's small-type growth jumps an empty
        // `Vec`'s capacity straight to 4 on the first push (not 1), so a
        // 2-column table wasted 2 extra `DaxValue` slots PER ROW — this
        // was the actual source of the +31-39% peak RAM the Arrow loader
        // measured even after switching to `stream_arrow` (see the bench
        // numbers in the report): a FIXED per-row waste that scales
        // linearly with the row count, not a transient one-batch cost.
        rows.resize_with(base_row_len + n, || Vec::with_capacity(n_cols));
        for c in 0..n_cols {
            let arr = cols[c];
            let ct = col_types[c];
            macro_rules! fill_int {
                ($arrty:ty) => {{
                    let a = arr.as_any().downcast_ref::<$arrty>().ok_or_else(|| {
                        format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name)
                    })?;
                    for r in 0..n {
                        rows[base_row_len + r].push(if a.is_null(r) { DaxValue::Blank } else { int_to_dax(a.value(r) as i64, ct) });
                    }
                }};
            }
            macro_rules! fill_float {
                ($arrty:ty) => {{
                    let a = arr.as_any().downcast_ref::<$arrty>().ok_or_else(|| {
                        format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name)
                    })?;
                    for r in 0..n {
                        rows[base_row_len + r]
                            .push(if a.is_null(r) { DaxValue::Blank } else { float_to_dax(a.value(r) as f64, ct) });
                    }
                }};
            }
            match arr.data_type() {
                DataType::Int8 => fill_int!(Int8Array),
                DataType::Int16 => fill_int!(Int16Array),
                DataType::Int32 => fill_int!(Int32Array),
                DataType::Int64 => fill_int!(Int64Array),
                DataType::UInt8 => fill_int!(UInt8Array),
                DataType::UInt16 => fill_int!(UInt16Array),
                DataType::UInt32 => fill_int!(UInt32Array),
                DataType::UInt64 => fill_int!(UInt64Array),
                DataType::Float32 => fill_float!(Float32Array),
                DataType::Float64 => fill_float!(Float64Array),
                DataType::Boolean => {
                    let a = arr
                        .as_any()
                        .downcast_ref::<BooleanArray>()
                        .ok_or_else(|| format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name))?;
                    for r in 0..n {
                        rows[base_row_len + r].push(if a.is_null(r) {
                            DaxValue::Blank
                        } else if ct == ColumnType::Text {
                            DaxValue::Text(a.value(r).to_string())
                        } else {
                            DaxValue::Boolean(a.value(r))
                        });
                    }
                }
                DataType::Utf8 => {
                    let a = arr
                        .as_any()
                        .downcast_ref::<StringArray>()
                        .ok_or_else(|| format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name))?;
                    for r in 0..n {
                        rows[base_row_len + r]
                            .push(if a.is_null(r) { DaxValue::Blank } else { text_to_dax(a.value(r), ct) });
                    }
                }
                DataType::LargeUtf8 => {
                    let a = arr.as_any().downcast_ref::<LargeStringArray>().ok_or_else(|| {
                        format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name)
                    })?;
                    for r in 0..n {
                        rows[base_row_len + r]
                            .push(if a.is_null(r) { DaxValue::Blank } else { text_to_dax(a.value(r), ct) });
                    }
                }
                DataType::Date32 => {
                    let a = arr
                        .as_any()
                        .downcast_ref::<Date32Array>()
                        .ok_or_else(|| format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name))?;
                    for r in 0..n {
                        rows[base_row_len + r].push(if a.is_null(r) {
                            DaxValue::Blank
                        } else {
                            DaxValue::DateTime(a.value(r) as f64 + SERIAL_EPOCH_OFFSET_DAYS)
                        });
                    }
                }
                DataType::Timestamp(TimeUnit::Microsecond, _) => {
                    let a = arr.as_any().downcast_ref::<TimestampMicrosecondArray>().ok_or_else(|| {
                        format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name)
                    })?;
                    for r in 0..n {
                        rows[base_row_len + r].push(if a.is_null(r) {
                            DaxValue::Blank
                        } else {
                            DaxValue::DateTime(a.value(r) as f64 / 86_400_000_000.0 + SERIAL_EPOCH_OFFSET_DAYS)
                        });
                    }
                }
                DataType::Decimal128(_, scale) => {
                    let a = arr.as_any().downcast_ref::<Decimal128Array>().ok_or_else(|| {
                        format!("coluna {} de '{}': tipo Arrow inesperado", col_names[c], table_name)
                    })?;
                    let div = 10f64.powi(*scale as i32);
                    for r in 0..n {
                        rows[base_row_len + r].push(if a.is_null(r) {
                            DaxValue::Blank
                        } else {
                            float_to_dax(a.value(r) as f64 / div, ct)
                        });
                    }
                }
                other => {
                    return Err(format!(
                        "coluna {} de '{}': tipo Arrow {:?} sem conversão rápida (fallback para leitura linha a linha)",
                        col_names[c], table_name, other
                    ));
                }
            }
        }
    }

    let mut col_index = HashMap::new();
    for (idx, c) in col_names.iter().enumerate() {
        col_index.insert(c.to_lowercase(), idx);
    }

    LOAD_COUNT.with(|c| c.set(c.get() + 1));

    Ok(super::DaxTableData {
        is_calculated: false,
        name: table_name.to_string(),
        columns: col_names,
        col_index,
        col_types,
        rows,
        sort_by_columns: HashMap::new(),
    })
}

/// Tries the Arrow batch loader first (fast path, see
/// `load_table_from_duckdb_arrow`'s docs); any error (an unsupported Arrow
/// type, or a DuckDB-side failure) falls back to the always-correct
/// row-by-row `load_table_from_duckdb`. Never returns a partially-converted
/// table: the Arrow loader either converts the WHOLE table or bails before
/// producing any `DaxTableData` at all.
pub fn load_table_from_duckdb_fast(
    conn: &Connection,
    table_name: &str,
    declared_types: &[Option<String>],
) -> Result<super::DaxTableData, String> {
    match load_table_from_duckdb_arrow(conn, table_name, declared_types) {
        Ok(data) => Ok(data),
        Err(_arrow_err) => load_table_from_duckdb(conn, table_name, declared_types),
    }
}

/// Step 1 of `sync_model_to_rust`: loads every DuckDB-backed table whose
/// DuckDB version changed since the last sync (unchanged ones are skipped and
/// reused from the DaxModel cache). Keys are lowercase DuckDB table names.
pub fn load_changed_tables(
    conn: &Connection,
    tables: &[super::DaxTableInput],
) -> HashMap<String, (u64, super::DaxTableData)> {
    let mut out = HashMap::new();
    for t in tables {
        let Some(duckdb_name) = &t.duckdb_table else { continue };
        let current_version = crate::engine::duckdb_store::get_table_version(duckdb_name);
        if get_last_sync_version(duckdb_name) == Some(current_version) {
            continue; // unchanged since the last sync: DaxModel reuses its cache.
        }
        // v0.14 Rodada 2, Frente K (docs/V014.md §"Rodada 2"): switched to
        // the Arrow BATCHED loader. The old `query_arrow` path measured
        // +38% peak RAM over row-by-row (docs/RUST_ENGINE_2.md §5.8); this
        // was fixed by (1) `Statement::stream_arrow` instead of
        // `query_arrow` (DuckDB streaming execution, one RecordBatch
        // converted and freed at a time, instead of buffering the whole
        // result + its full Arrow conversion up front) and (2) reserving
        // each row's `Vec<DaxValue>` with its EXACT column count instead
        // of `Vec::new()` + sequential pushes (which jumped capacity to 4
        // on the first push for a 2-column table, wasting 2 slots/row —
        // see `load_table_from_duckdb_arrow`'s doc comment). Measured
        // (release, isolated process per size — see the report for the
        // full sweep): at 1M/2M/5M rows the Arrow loader is now 4-14%
        // LOWER peak RSS than row-by-row, and 29-37% faster. Falls back
        // to row-by-row on ANY unsupported Arrow type, so this never
        // half-converts a table.
        match load_table_from_duckdb_fast(conn, duckdb_name, &t.column_types) {
            Ok(data) => {
                set_last_sync_version(duckdb_name, current_version);
                out.insert(duckdb_name.to_lowercase(), (current_version, data));
            }
            Err(e) => {
                // Left out: sync_from_payload_with_duckdb falls back to the
                // cached table (if any) or the JSON rows.
                eprintln!("aviso: não foi possível carregar a tabela DuckDB '{}': {}", duckdb_name, e);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------
// v0.14 Rodada 2, Frente K (`docs/V014.md` §"Rodada 2"): orçamento de
// memória do modelo. Estima bytes por tabela/coluna, ANTES de carregar
// (a partir do schema + COUNT(*) do DuckDB, sem puxar as linhas para o
// Rust) e DEPOIS de carregar (exato, a partir do `DaxTableData` já em
// memória). Nunca recusa uma carga por conta própria: o chamador decide
// o que fazer com o aviso (ver `sync_model_to_rust` em lib.rs, que emite
// um evento para a janela quando a estimativa passa do limite).
// ---------------------------------------------------------------------

/// Estimativa por coluna. `estimated_bytes` já inclui o custo fixo por
/// célula (`size_of::<DaxValue>()`, o mesmo para qualquer tipo porque
/// `DaxValue` é um enum) mais, para colunas de texto, o conteúdo da
/// `String` (heap), que é o único tipo de célula com alocação própria.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnMemoryEstimate {
    pub name: String,
    pub col_type: String,
    pub estimated_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableMemoryEstimate {
    pub table: String,
    pub row_count: u64,
    pub columns: Vec<ColumnMemoryEstimate>,
    /// Custo fixo de `rows: Vec<Vec<DaxValue>>` em si — um `Vec` (3
    /// palavras) por linha, fora do que cada célula ocupa.
    pub row_overhead_bytes: u64,
    pub estimated_bytes: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMemoryReport {
    pub tables: Vec<TableMemoryEstimate>,
    pub total_estimated_bytes: u64,
    pub limit_bytes: u64,
    pub over_limit: bool,
}

fn column_type_label(ct: ColumnType) -> String {
    match ct {
        ColumnType::Integer => "integer",
        ColumnType::Decimal => "decimal",
        ColumnType::Currency => "currency",
        ColumnType::Boolean => "boolean",
        ColumnType::Date => "date",
        ColumnType::Text => "text",
    }
    .to_string()
}

/// Limite configurável (padrão 2 GiB) usado para decidir se um aviso de
/// memória deve ser emitido antes de uma carga. Global por processo (não
/// por janela): é uma preferência da máquina, não do projeto.
static MEMORY_LIMIT_BYTES: OnceLock<Mutex<u64>> = OnceLock::new();
const DEFAULT_MEMORY_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

fn memory_limit_cell() -> &'static Mutex<u64> {
    MEMORY_LIMIT_BYTES.get_or_init(|| Mutex::new(DEFAULT_MEMORY_LIMIT_BYTES))
}

pub fn get_memory_limit_bytes() -> u64 {
    *memory_limit_cell().lock().unwrap_or_else(|e| e.into_inner())
}

pub fn set_memory_limit_bytes(bytes: u64) {
    *memory_limit_cell().lock().unwrap_or_else(|e| e.into_inner()) = bytes;
}

/// Estimativa ANTES de carregar: lê só `DESCRIBE` + `COUNT(*)` (e, para
/// colunas de texto, uma única passada agregando `AVG(LENGTH(...))` de
/// todas elas) — nunca puxa as linhas para o Rust.
pub fn estimate_table_memory_from_duckdb(
    conn: &Connection,
    table_name: &str,
    declared_types: &[Option<String>],
) -> Result<TableMemoryEstimate, String> {
    let describe_sql = format!("DESCRIBE {}", quote_ident(table_name));
    let mut stmt = conn
        .prepare(&describe_sql)
        .map_err(|e| format!("Erro ao ler schema de '{}': {}", table_name, e))?;
    let schema: Vec<(String, String)> = stmt
        .query_map([], |row| {
            let name: String = row.get(0)?;
            let duck_type: String = row.get(1)?;
            Ok((name, duck_type))
        })
        .map_err(|e| format!("Erro ao ler schema de '{}': {}", table_name, e))?
        .filter_map(Result::ok)
        .collect();
    if schema.is_empty() {
        return Err(format!("Tabela DuckDB '{}' não existe ou não tem colunas", table_name));
    }

    let row_count = table_row_count(conn, table_name)?;
    let col_types: Vec<ColumnType> = schema
        .iter()
        .enumerate()
        .map(|(idx, (_, duck_type))| {
            let base = duckdb_type_to_column_type(duck_type);
            let declared = declared_types.get(idx).and_then(|o| o.as_deref());
            effective_column_type(declared, base)
        })
        .collect();

    let text_cols: Vec<usize> = col_types
        .iter()
        .enumerate()
        .filter(|(_, ct)| **ct == ColumnType::Text)
        .map(|(i, _)| i)
        .collect();
    let mut avg_len: HashMap<usize, f64> = HashMap::new();
    if !text_cols.is_empty() && row_count > 0 {
        let exprs: Vec<String> = text_cols
            .iter()
            .map(|&i| format!("AVG(LENGTH(CAST({} AS VARCHAR)))", quote_ident(&schema[i].0)))
            .collect();
        let sql = format!("SELECT {} FROM {}", exprs.join(", "), quote_ident(table_name));
        if let Ok(mut s) = conn.prepare(&sql) {
            if let Ok(mut rows_cur) = s.query([]) {
                if let Ok(Some(row)) = rows_cur.next() {
                    for (k, &i) in text_cols.iter().enumerate() {
                        let v: f64 = row.get::<_, Option<f64>>(k).ok().flatten().unwrap_or(8.0);
                        avg_len.insert(i, v);
                    }
                }
            }
        }
    }

    let cell_bytes = std::mem::size_of::<DaxValue>() as u64;
    let row_overhead_bytes = row_count * std::mem::size_of::<Vec<DaxValue>>() as u64;
    let columns: Vec<ColumnMemoryEstimate> = schema
        .iter()
        .enumerate()
        .map(|(i, (name, _))| {
            let extra = if col_types[i] == ColumnType::Text {
                (row_count as f64 * avg_len.get(&i).copied().unwrap_or(8.0)).round() as u64
            } else {
                0
            };
            ColumnMemoryEstimate {
                name: name.clone(),
                col_type: column_type_label(col_types[i]),
                estimated_bytes: row_count * cell_bytes + extra,
            }
        })
        .collect();
    let estimated_bytes = columns.iter().map(|c| c.estimated_bytes).sum::<u64>() + row_overhead_bytes;

    Ok(TableMemoryEstimate {
        table: table_name.to_string(),
        row_count,
        columns,
        row_overhead_bytes,
        estimated_bytes,
    })
}

/// Estimativa ANTES de carregar para as tabelas `duckdb_table`-backed de um
/// payload de sync que VÃO ser (re)carregadas agora (versão do DuckDB
/// mudou desde o último sync — mesmo filtro de `load_changed_tables`) —
/// usado por `sync_model_to_rust` para avisar antes de chamar
/// `load_changed_tables`. Tabelas já carregadas e sem mudança são puladas
/// de propósito: elas não vão custar memória NOVA agora, e recalcular a
/// média de tamanho de texto delas a cada sync (qualquer edição no
/// projeto chama `sync_model_to_rust`) escanearia colunas de texto de
/// tabelas enormes sem necessidade. Tabelas que ainda não existem no
/// DuckDB (projeto recém-aberto, antes do primeiro load) também são
/// ignoradas em silêncio.
pub fn estimate_tables_memory_from_duckdb(
    conn: &Connection,
    tables: &[super::DaxTableInput],
) -> Vec<TableMemoryEstimate> {
    tables
        .iter()
        .filter_map(|t| t.duckdb_table.as_deref())
        .filter(|name| {
            let current_version = crate::engine::duckdb_store::get_table_version(name);
            get_last_sync_version(name) != Some(current_version)
        })
        .filter_map(|name| estimate_table_memory_from_duckdb(conn, name, &[]).ok())
        .collect()
}

/// Estimativa EXATA, DEPOIS de carregar: percorre o `DaxTableData` já em
/// memória e soma o custo real de cada célula (incluindo `String::capacity()`
/// das colunas de texto), em vez de uma média. Usada pelo comando
/// `model_memory_report` (ver lib.rs), que mostra o estado atual do modelo.
pub fn estimate_table_memory_from_loaded(data: &super::DaxTableData) -> TableMemoryEstimate {
    let row_count = data.rows.len() as u64;
    let n_cols = data.columns.len();
    let cell_bytes = std::mem::size_of::<DaxValue>() as u64;
    let mut col_bytes = vec![0u64; n_cols];
    for row in &data.rows {
        for (i, v) in row.iter().enumerate().take(n_cols) {
            col_bytes[i] += cell_bytes;
            if let DaxValue::Text(s) = v {
                col_bytes[i] += s.capacity() as u64;
            }
        }
    }
    let row_overhead_bytes = row_count * std::mem::size_of::<Vec<DaxValue>>() as u64;
    let columns: Vec<ColumnMemoryEstimate> = data
        .columns
        .iter()
        .enumerate()
        .map(|(i, name)| ColumnMemoryEstimate {
            name: name.clone(),
            col_type: column_type_label(data.col_types.get(i).copied().unwrap_or(ColumnType::Text)),
            estimated_bytes: col_bytes.get(i).copied().unwrap_or(0),
        })
        .collect();
    let estimated_bytes = col_bytes.iter().sum::<u64>() + row_overhead_bytes;
    TableMemoryEstimate {
        table: data.name.clone(),
        row_count,
        columns,
        row_overhead_bytes,
        estimated_bytes,
    }
}

/// Monta o relatório completo (todas as tabelas do modelo já carregado,
/// mais o limite configurado) — chamado pelo comando Tauri `model_memory_report`.
pub fn build_model_memory_report(tables: &HashMap<String, super::DaxTableData>) -> ModelMemoryReport {
    let mut estimates: Vec<TableMemoryEstimate> = tables.values().map(estimate_table_memory_from_loaded).collect();
    estimates.sort_by(|a, b| a.table.cmp(&b.table));
    let total_estimated_bytes = estimates.iter().map(|t| t.estimated_bytes).sum();
    let limit_bytes = get_memory_limit_bytes();
    ModelMemoryReport {
        tables: estimates,
        total_estimated_bytes,
        limit_bytes,
        over_limit: total_estimated_bytes > limit_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duckdb::Connection;
    use std::time::Instant;

    /// v0.11 Frente G (Rodada 2, item 4): `load_table_from_duckdb_arrow`
    /// (and the `load_table_from_duckdb_fast` wrapper around it) must
    /// produce EXACTLY the same `DaxTableData` as the always-correct
    /// row-by-row `load_table_from_duckdb` — same columns, same types, same
    /// `DaxValue` per cell, BLANK included — across every column type this
    /// engine supports: integer, decimal, text, boolean, date, declared
    /// currency/percentage, and NULLs in each.
    #[test]
    fn arrow_loader_matches_row_by_row_loader_for_every_supported_type() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE tipos (
                i INTEGER, big BIGINT, f DOUBLE, t VARCHAR, b BOOLEAN, d DATE, cur DOUBLE, pct DOUBLE
             );
             INSERT INTO tipos VALUES
                (1, 10, 1.5, 'a', true, '2026-01-10', 19.99, 0.5),
                (NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
                (-3, -40, -2.25, 'texto com espaço', false, '2026-12-31', 0.0, 1.0);",
        )
        .expect("seed tipos");

        let declared: Vec<Option<String>> = vec![
            Some("number".into()),
            Some("number".into()),
            Some("number".into()),
            Some("text".into()),
            Some("boolean".into()),
            Some("date".into()),
            Some("currency".into()),
            Some("percentage".into()),
        ];

        let row_by_row = load_table_from_duckdb(&conn, "tipos", &declared).expect("row-by-row load");
        let arrow = load_table_from_duckdb_arrow(&conn, "tipos", &declared).expect("arrow load must fire for these plain types");
        let fast = load_table_from_duckdb_fast(&conn, "tipos", &declared).expect("fast wrapper load");

        assert_eq!(row_by_row.columns, arrow.columns);
        assert_eq!(row_by_row.col_types, arrow.col_types);
        assert_eq!(row_by_row.rows, arrow.rows, "arrow loader rows differ from row-by-row loader");
        assert_eq!(row_by_row.rows, fast.rows);
    }

    /// Same comparison, but letting type inference run (no declared types),
    /// matching how most real projects sync tables today.
    #[test]
    fn arrow_loader_matches_row_by_row_loader_with_inferred_types() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE infer (CatID INTEGER, Categoria VARCHAR, Valor DOUBLE);
             INSERT INTO infer VALUES (1, 'A', 100.0), (2, NULL, NULL), (3, 'C', -5.5);",
        )
        .expect("seed infer");
        let declared: Vec<Option<String>> = vec![None, None, None];
        let row_by_row = load_table_from_duckdb(&conn, "infer", &declared).expect("row-by-row load");
        let arrow = load_table_from_duckdb_arrow(&conn, "infer", &declared).expect("arrow load");
        assert_eq!(row_by_row.col_types, arrow.col_types);
        assert_eq!(row_by_row.rows, arrow.rows);
    }

    /// 10k rows across a batch boundary (DuckDB's Arrow interface yields
    /// multiple `RecordBatch`es past its internal vector size), checked
    /// with a closed-form sum so a batch-boundary bug (off-by-one row
    /// count, a column re-sliced wrong between batches) would show up as a
    /// wrong total, not just a row-count mismatch.
    #[test]
    fn arrow_loader_matches_row_by_row_loader_across_many_batches() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE many AS SELECT i AS Id, CAST(i AS DOUBLE) AS Valor FROM range(1, 10001) AS t(i)",
        )
        .expect("seed many");
        let declared: Vec<Option<String>> = vec![Some("number".into()), Some("number".into())];
        let row_by_row = load_table_from_duckdb(&conn, "many", &declared).expect("row-by-row load");
        let arrow = load_table_from_duckdb_arrow(&conn, "many", &declared).expect("arrow load");
        assert_eq!(row_by_row.rows.len(), 10_000);
        assert_eq!(arrow.rows.len(), 10_000);
        assert_eq!(row_by_row.rows, arrow.rows);
        let sum: f64 = arrow.rows.iter().filter_map(|r| r[1].as_f64()).sum();
        assert_eq!(sum, 10_000.0 * 10_001.0 / 2.0);
    }

    fn vm_hwm_kb() -> Option<u64> {
        std::fs::read_to_string("/proc/self/status").ok().and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse().ok())
        })
    }

    /// v0.11 Frente G (Rodada 2, item 4): release-only before/after of the
    /// load step itself (`load_table_from_duckdb` row-by-row vs
    /// `load_table_from_duckdb_arrow` batched), 10M rows, 2 columns
    /// (matches the shape `docs/V011.md`/`docs/RUST_ENGINE_2.md` §5 Rodada
    /// 1 already measured at ~1.25s). Both are checked against the closed
    /// form `SUM(i, i=1..N) = N(N+1)/2` so a faster-but-wrong loader can't
    /// pass. Run via `cargo test --release --lib -- --ignored --nocapture
    /// bench_load_arrow_vs_row_by_row_10_million_rows`.
    #[test]
    #[ignore]
    fn bench_load_arrow_vs_row_by_row_10_million_rows() {
        let n: i64 = 10_000_000;
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(&format!(
            "CREATE TABLE big_load AS SELECT i AS Id, CAST(i AS DOUBLE) AS Valor FROM range(1, {}) AS t(i)",
            n + 1
        ))
        .expect("seed big_load");
        let declared: Vec<Option<String>> = vec![Some("number".into()), Some("number".into())];
        let expected_sum = (n as f64) * (n as f64 + 1.0) / 2.0;

        let hwm0 = vm_hwm_kb();
        let t0 = Instant::now();
        let row_by_row = load_table_from_duckdb(&conn, "big_load", &declared).expect("row-by-row load");
        let row_elapsed = t0.elapsed();
        let hwm1 = vm_hwm_kb();
        let sum_rr: f64 = row_by_row.rows.iter().filter_map(|r| r[1].as_f64()).sum();
        assert!((sum_rr - expected_sum).abs() < 1.0);
        drop(row_by_row);

        let t1 = Instant::now();
        let arrow = load_table_from_duckdb_arrow(&conn, "big_load", &declared).expect("arrow load");
        let arrow_elapsed = t1.elapsed();
        let hwm2 = vm_hwm_kb();
        let sum_arrow: f64 = arrow.rows.iter().filter_map(|r| r[1].as_f64()).sum();
        assert!((sum_arrow - expected_sum).abs() < 1.0);

        println!(
            "bench_load_arrow_vs_row_by_row_10_million_rows: N={n}\n  row-by-row: {row_elapsed:?}, VmHWM {hwm0:?} -> {hwm1:?} KB\n  arrow:      {arrow_elapsed:?}, VmHWM -> {hwm2:?} KB"
        );
    }

    /// v0.14 Rodada 2, Frente K: the streamed Arrow loader (`stream_arrow`,
    /// reserved via COUNT(*)) must still match the row-by-row loader
    /// exactly, including a date BEFORE the DAX/Excel epoch (1899-12-30,
    /// serial 0, a negative serial number), alongside decimals and a
    /// declared Currency column, with a NULL in every column.
    #[test]
    fn arrow_loader_matches_row_by_row_for_dates_before_1900_and_decimals() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE antigas (d DATE, dec DOUBLE, cur DOUBLE);
             INSERT INTO antigas VALUES
                ('1850-03-02', 3.14159, 1234.5678),
                ('1899-12-30', 0.0, 0.0),
                (NULL, NULL, NULL),
                ('1700-01-01', -99.99, -0.0001);",
        )
        .expect("seed antigas");
        let declared: Vec<Option<String>> =
            vec![Some("date".into()), Some("number".into()), Some("currency".into())];
        let row_by_row = load_table_from_duckdb(&conn, "antigas", &declared).expect("row-by-row load");
        let arrow = load_table_from_duckdb_arrow(&conn, "antigas", &declared).expect("arrow (streamed) load");
        assert_eq!(row_by_row.col_types, arrow.col_types);
        assert_eq!(row_by_row.rows, arrow.rows, "dates before 1900 / decimals / currency must match exactly");
        // 1850-03-02 and 1700-01-01 are both before the 1899-12-30 epoch,
        // so their serials must be negative.
        if let DaxValue::DateTime(serial) = &arrow.rows[0][0] {
            assert!(*serial < 0.0, "1850-03-02 must be a negative DAX serial, got {serial}");
        } else {
            panic!("expected DateTime for row 0 col 0");
        }
    }

    /// v0.14 Rodada 2, Frente K: `load_table_from_duckdb_fast` (which tries
    /// the streamed Arrow loader first) must match row-by-row across a
    /// batch boundary even with a text column that repeats values heavily
    /// (the shape a text dictionary would target — see item 3 of
    /// docs/V014.md's Rodada 2, deferred: this just proves the plain
    /// loader is still correct on that data).
    #[test]
    fn arrow_loader_matches_row_by_row_with_repeated_text_values() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE texto_repetido AS
             SELECT i AS Id, (['Norte','Sul','Leste','Oeste'])[1 + (i % 4)] AS Regiao
             FROM range(1, 5001) AS t(i)",
        )
        .expect("seed texto_repetido");
        let declared: Vec<Option<String>> = vec![Some("number".into()), Some("text".into())];
        let row_by_row = load_table_from_duckdb(&conn, "texto_repetido", &declared).expect("row-by-row load");
        let fast = load_table_from_duckdb_fast(&conn, "texto_repetido", &declared).expect("fast load");
        assert_eq!(row_by_row.rows.len(), 5000);
        assert_eq!(row_by_row.rows, fast.rows);
    }

    /// v0.14 Rodada 2, Frente K: `estimate_table_memory_from_loaded` must
    /// report a bigger estimate for a table with long repeated text than
    /// for an all-numeric table with the same row count, and the text
    /// column's bytes must be in the right ballpark of `rows * avg_len`
    /// (not off by an order of magnitude).
    #[test]
    fn memory_estimate_from_loaded_accounts_for_text_length() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE mem_txt (id INTEGER, nome VARCHAR);
             INSERT INTO mem_txt SELECT i, 'nome-bem-longo-' || i FROM range(1, 1001) AS t(i);",
        )
        .expect("seed mem_txt");
        let declared: Vec<Option<String>> = vec![Some("number".into()), Some("text".into())];
        let data = load_table_from_duckdb(&conn, "mem_txt", &declared).expect("load mem_txt");
        let est = estimate_table_memory_from_loaded(&data);
        assert_eq!(est.row_count, 1000);
        assert_eq!(est.columns.len(), 2);
        let text_col = est.columns.iter().find(|c| c.col_type == "text").expect("text column");
        let int_col = est.columns.iter().find(|c| c.col_type == "integer").expect("integer column");
        assert!(
            text_col.estimated_bytes > int_col.estimated_bytes,
            "text column ({} bytes) should cost more than the integer column ({} bytes)",
            text_col.estimated_bytes,
            int_col.estimated_bytes
        );
        // ~18-20 chars per value * 1000 rows, plus the fixed per-cell cost.
        assert!(text_col.estimated_bytes > 15_000, "text estimate too small: {}", text_col.estimated_bytes);
    }

    /// v0.14 Rodada 2, Frente K: `estimate_table_memory_from_duckdb` (BEFORE
    /// loading, from schema + COUNT(*) only) must land close to the EXACT
    /// post-load estimate for the same table — it's an approximation (uses
    /// AVG(LENGTH(...)) for text), not a lie.
    #[test]
    fn memory_estimate_pre_load_matches_post_load_within_tolerance() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(
            "CREATE TABLE mem_pre (id INTEGER, nome VARCHAR);
             INSERT INTO mem_pre SELECT i, 'nome-' || i FROM range(1, 2001) AS t(i);",
        )
        .expect("seed mem_pre");
        let declared: Vec<Option<String>> = vec![Some("number".into()), Some("text".into())];
        let pre = estimate_table_memory_from_duckdb(&conn, "mem_pre", &declared).expect("pre-load estimate");
        let data = load_table_from_duckdb(&conn, "mem_pre", &declared).expect("load mem_pre");
        let post = estimate_table_memory_from_loaded(&data);
        assert_eq!(pre.row_count, post.row_count);
        let ratio = pre.estimated_bytes as f64 / post.estimated_bytes as f64;
        assert!(
            (0.5..2.0).contains(&ratio),
            "pre-load estimate {} too far from post-load {} (ratio {ratio})",
            pre.estimated_bytes,
            post.estimated_bytes
        );
    }

    /// v0.14 Rodada 2, Frente K: the configurable limit flags `over_limit`
    /// only when the model's estimated total actually exceeds it, and
    /// never refuses anything on its own (`build_model_memory_report` just
    /// reports; the caller decides what to do with the warning).
    #[test]
    fn model_memory_report_flags_over_limit_only_when_estimate_exceeds_it() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch("CREATE TABLE pequena AS SELECT i FROM range(1, 11) AS t(i);").expect("seed pequena");
        let declared: Vec<Option<String>> = vec![Some("number".into())];
        let data = load_table_from_duckdb(&conn, "pequena", &declared).expect("load pequena");
        let mut tables = HashMap::new();
        tables.insert("pequena".to_string(), data);

        let saved_limit = get_memory_limit_bytes();
        set_memory_limit_bytes(1_000_000);
        let report_under = build_model_memory_report(&tables);
        assert!(!report_under.over_limit, "10 rows must stay under a 1MB limit");

        set_memory_limit_bytes(10);
        let report_over = build_model_memory_report(&tables);
        assert!(report_over.over_limit, "any real table must exceed a 10-byte limit");
        set_memory_limit_bytes(saved_limit); // restore: the limit is process-global.
    }

    /// v0.14 Rodada 2, Frente K: `estimate_tables_memory_from_duckdb`
    /// (used by `sync_model_to_rust` BEFORE calling `load_changed_tables`)
    /// must skip tables already at their current DuckDB version — a sync
    /// with no real changes must not re-scan a huge text column's average
    /// length on every edit.
    #[test]
    fn estimate_tables_memory_from_duckdb_skips_unchanged_tables() {
        let conn = Connection::open_in_memory().expect("open duckdb");
        // Unique name: the version maps are process-wide and tests run in parallel.
        let name = "mem_pre_estimate_skip_unchanged";
        conn.execute_batch(&format!("CREATE TABLE {name} AS SELECT i FROM range(1, 11) AS t(i)"))
            .expect("seed table");
        let inputs = vec![super::super::DaxTableInput {
            name: "T".to_string(),
            duckdb_table: Some(name.to_string()),
            ..Default::default()
        }];

        // First call: the table was never synced, so it must appear.
        let before = estimate_tables_memory_from_duckdb(&conn, &inputs);
        assert_eq!(before.len(), 1, "never-synced table must be estimated");

        // Simulate `load_changed_tables` having already loaded it at the
        // current version: the next call must skip it.
        let current_version = crate::engine::duckdb_store::get_table_version(name);
        set_last_sync_version(name, current_version);
        let after = estimate_tables_memory_from_duckdb(&conn, &inputs);
        assert!(after.is_empty(), "unchanged table must be skipped from the pre-load estimate");
    }

    /// v0.14 Rodada 2, Frente K: before/after sweep at 1M/2M/5M rows (kept
    /// well under the shared machine's ~3GB test budget — see
    /// `docs/V014.md` §"Rodada 2" and the brief's `uptime` rule), to
    /// extrapolate the trend instead of jumping straight to 10M. Compares
    /// row-by-row vs the NEW streamed+reserved Arrow loader. Run via
    /// `cargo test --release --lib -- --ignored --nocapture
    /// bench_load_sweep_1_2_5_million_rows`.
    #[test]
    #[ignore]
    fn bench_load_sweep_1_2_5_million_rows() {
        for n in [1_000_000i64, 2_000_000, 5_000_000] {
            let conn = Connection::open_in_memory().expect("open duckdb");
            conn.execute_batch(&format!(
                "CREATE TABLE sweep AS SELECT i AS Id, CAST(i AS DOUBLE) AS Valor FROM range(1, {}) AS t(i)",
                n + 1
            ))
            .expect("seed sweep");
            let declared: Vec<Option<String>> = vec![Some("number".into()), Some("number".into())];
            let expected_sum = (n as f64) * (n as f64 + 1.0) / 2.0;

            let hwm0 = vm_hwm_kb();
            let t0 = Instant::now();
            let row_by_row = load_table_from_duckdb(&conn, "sweep", &declared).expect("row-by-row load");
            let row_elapsed = t0.elapsed();
            let hwm1 = vm_hwm_kb();
            let sum_rr: f64 = row_by_row.rows.iter().filter_map(|r| r[1].as_f64()).sum();
            assert!((sum_rr - expected_sum).abs() < 1.0);
            drop(row_by_row);

            let t1 = Instant::now();
            let arrow = load_table_from_duckdb_arrow(&conn, "sweep", &declared).expect("streamed arrow load");
            let arrow_elapsed = t1.elapsed();
            let hwm2 = vm_hwm_kb();
            let sum_arrow: f64 = arrow.rows.iter().filter_map(|r| r[1].as_f64()).sum();
            assert!((sum_arrow - expected_sum).abs() < 1.0);
            drop(arrow);

            println!(
                "bench_load_sweep: N={n}\n  row-by-row: {row_elapsed:?}, VmHWM {hwm0:?} -> {hwm1:?} KB (delta {} KB)\n  arrow(stream): {arrow_elapsed:?}, VmHWM -> {hwm2:?} KB (delta {} KB)",
                hwm1.zip(hwm0).map(|(a, b)| a.saturating_sub(b)).unwrap_or(0),
                hwm2.zip(hwm1).map(|(a, b)| a.saturating_sub(b)).unwrap_or(0),
            );
        }
    }

    /// v0.14 Rodada 2, Frente K: SEPARATE-PROCESS bench helpers for
    /// `/usr/bin/time -v` (its "Maximum resident set size" is the real
    /// RSS peak of the whole process, unlike the in-process `VmHWM`
    /// sampling above, which can under-report a second loader's peak if
    /// it never exceeds the first one's already-raised high-water mark).
    /// Each function loads ONE size with ONE loader and does nothing
    /// else, so `/usr/bin/time -v cargo test --release --lib -- --ignored
    /// --exact <name>` measures that loader alone. See the report for the
    /// exact commands and numbers.
    #[test]
    #[ignore]
    fn bench_row_by_row_only_1m() {
        bench_one_loader_only(1_000_000, false);
    }
    #[test]
    #[ignore]
    fn bench_row_by_row_only_2m() {
        bench_one_loader_only(2_000_000, false);
    }
    #[test]
    #[ignore]
    fn bench_row_by_row_only_5m() {
        bench_one_loader_only(5_000_000, false);
    }
    #[test]
    #[ignore]
    fn bench_arrow_stream_only_1m() {
        bench_one_loader_only(1_000_000, true);
    }
    #[test]
    #[ignore]
    fn bench_arrow_stream_only_2m() {
        bench_one_loader_only(2_000_000, true);
    }
    #[test]
    #[ignore]
    fn bench_arrow_stream_only_5m() {
        bench_one_loader_only(5_000_000, true);
    }

    fn bench_one_loader_only(n: i64, use_arrow: bool) {
        let conn = Connection::open_in_memory().expect("open duckdb");
        conn.execute_batch(&format!(
            "CREATE TABLE sweep_solo AS SELECT i AS Id, CAST(i AS DOUBLE) AS Valor FROM range(1, {}) AS t(i)",
            n + 1
        ))
        .expect("seed sweep_solo");
        let declared: Vec<Option<String>> = vec![Some("number".into()), Some("number".into())];
        let expected_sum = (n as f64) * (n as f64 + 1.0) / 2.0;
        let hwm0 = vm_hwm_kb();
        let t0 = Instant::now();
        let data = if use_arrow {
            load_table_from_duckdb_arrow(&conn, "sweep_solo", &declared).expect("arrow load")
        } else {
            load_table_from_duckdb(&conn, "sweep_solo", &declared).expect("row-by-row load")
        };
        let elapsed = t0.elapsed();
        let hwm1 = vm_hwm_kb();
        let sum: f64 = data.rows.iter().filter_map(|r| r[1].as_f64()).sum();
        assert!((sum - expected_sum).abs() < 1.0);
        // `/usr/bin/time -v`'s "Maximum resident set size" isn't installed
        // on this machine (no `time` package) — `VmHWM` from
        // `/proc/self/status` is the SAME number (the kernel's peak RSS
        // for this process), read the same way `/usr/bin/time -v` does.
        println!(
            "bench_one_loader_only: N={n} use_arrow={use_arrow} elapsed={elapsed:?} rows={} VmHWM(\"Maximum resident set size\"-equivalent) {hwm0:?} -> {hwm1:?} KB",
            data.rows.len()
        );
    }
}
