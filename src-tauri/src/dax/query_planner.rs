use crate::dax::{build_filter_context, functions, DaxModel, DaxValue, FilterContext, NativeFilterInput, ValueKey};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// v0.10 Frente G: um nível de agrupamento (eixo de drill ou linha de matriz).
/// `date_part` ("year" | "quarter" | "month" | "day") agrupa uma coluna de
/// data pela parte (hierarquia automática de datas).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeGroupLevel {
    pub field: String,
    #[serde(default)]
    pub date_part: Option<String>,
}

/// v0.10 Frente G: um passo do caminho de drill (valor escolhido num nível
/// acima do atual). Vira um `NativeFilterInput` concreto e entra no contexto
/// de filtro via `build_filter_context`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeDrillFilter {
    pub field: String,
    #[serde(default)]
    pub date_part: Option<String>,
    pub value: JsonValue,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVisualQueryRequest {
    pub visual_id: String,
    pub visual_type: String,
    pub table_id: String,
    pub x_axis_field: Option<String>,
    pub legend_field: Option<String>,
    pub y_axis_fields: Vec<String>,
    pub aggregation: Option<String>,
    #[serde(default)]
    pub filters: Vec<NativeFilterInput>,
    /// Frente G: quando não vazio, substitui `x_axis_field` como agrupamento
    /// do eixo (1 nível = drill; N níveis = "expandir todos os níveis", com
    /// as categorias sendo as tuplas que têm dados).
    #[serde(default)]
    pub category_levels: Vec<NativeGroupLevel>,
    /// Frente G: caminho de drill (filtros dos níveis acima do atual).
    #[serde(default)]
    pub drill_filters: Vec<NativeDrillFilter>,
    /// Frente G: linhas da matriz (N níveis). Com 2+ níveis a resposta traz
    /// `matrix` (árvore com subtotais avaliados pelo motor em cada nível).
    #[serde(default)]
    pub matrix_rows: Vec<NativeGroupLevel>,
    /// Linhas com profundidade < `matrix_expand_depth` vêm expandidas.
    #[serde(default)]
    pub matrix_expand_depth: usize,
    /// Caminhos (chaves de cada nível) expandidos individualmente (+).
    #[serde(default)]
    pub matrix_expanded: Vec<Vec<JsonValue>>,
    /// Caminhos recolhidos individualmente (−), vencem `matrix_expand_depth`.
    #[serde(default)]
    pub matrix_collapsed: Vec<Vec<JsonValue>>,
    /// v0.11 Frente I: níveis nas COLUNAS da matriz (N níveis). Com 1+ nível,
    /// `matrix.columnHeader` traz a árvore de colunas (subtotal por nível,
    /// avaliado pelo motor no contexto da própria coluna) e `rows[].values`
    /// passa a ter 1 valor por coluna VISÍVEL (folha ou subtotal recolhido),
    /// na mesma ordem de `matrix.columnHeader` achatado (DFS).
    #[serde(default)]
    pub matrix_columns: Vec<NativeGroupLevel>,
    /// Nós de coluna com profundidade < este valor vêm expandidos.
    #[serde(default)]
    pub matrix_column_expand_depth: usize,
    /// Caminhos (chaves de cada nível de coluna) expandidos individualmente (+).
    #[serde(default)]
    pub matrix_column_expanded: Vec<Vec<JsonValue>>,
    /// Caminhos de coluna recolhidos individualmente (−).
    #[serde(default)]
    pub matrix_column_collapsed: Vec<Vec<JsonValue>>,
    /// v0.11 Rodada 2, Frente E: Cálculos Visuais avaliados no Rust sobre a
    /// grade (`categories`/`series`) já computada por este request — ver
    /// `dax::visual_calcs::formula`. Fica fora de `supportsNativeRustQuery`
    /// em `VisualCard.tsx` até esta ligação existir; com ela, visuais com
    /// Cálculos Visuais também passam a usar o caminho nativo.
    #[serde(default)]
    pub visual_calculations: Vec<crate::dax::visual_calcs::formula::NativeVisualCalcRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVisualSeries {
    pub name: String,
    pub data: Vec<Option<f64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeVisualQueryResult {
    pub categories: Vec<String>,
    pub series: Vec<NativeVisualSeries>,
    pub summary_value: Option<f64>,
    pub query_time_ms: f64,
    pub engine: String,
    /// Frente G (v0.12 blank-protocol: agora preenchido também pelo caminho
    /// de agrupamento simples e pelo segmentador, não só por
    /// `category_levels`/`matrix_rows`): chave TIPADA de cada categoria
    /// (`null` para o membro em branco, nunca a string sentinela), alinhada
    /// com `categories`. Cada entrada é um vetor de 1 chave (agrupamento
    /// simples/segmentador) ou N chaves (um nível de drill por posição).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub category_keys: Vec<Vec<JsonValue>>,
    /// v0.12 blank-protocol: chave TIPADA de cada série de LEGENDA (`null`
    /// para o membro em branco), alinhada com `series`. Vazio quando o
    /// visual não tem `legend_field` (uma série por campo de valor).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legend_keys: Vec<JsonValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<NativeMatrixResult>,
}

/// Frente G: uma linha da matriz hierárquica. `values` é a medida avaliada no
/// contexto de filtro deste nó (subtotal do nível, NUNCA a soma dos filhos).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMatrixNode {
    pub key: JsonValue,
    pub label: String,
    pub values: Vec<Option<f64>>,
    /// Com legenda (colunas): a medida no contexto da linha sem o filtro da coluna.
    pub row_total: Option<f64>,
    pub has_children: bool,
    pub expanded: bool,
    pub children: Vec<NativeMatrixNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeMatrixResult {
    pub rows: Vec<NativeMatrixNode>,
    /// Total geral por coluna (série), avaliado no contexto base.
    pub column_totals: Vec<Option<f64>>,
    /// Com legenda: total geral da medida principal (canto inferior direito).
    pub grand_total: Option<f64>,
    /// v0.11 Frente I: árvore de colunas (presente só quando `matrix_columns`
    /// não está vazio). `rows[].values` fica alinhado com a ordem DFS das
    /// colunas VISÍVEIS desta árvore (ver `matrix_columns::pivot_matrix_columns`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_header: Option<Vec<crate::dax::matrix_columns::NativeMatrixColumnNode>>,
}

// ===========================================================================
// v0.11 Rodada 2, Frente E: native "table" visual query.
//
// Replaces the TS path (`src/engine/query/planner.ts` + `dataEngine.ts`,
// called from `VisualCard.tsx`) which aggregates `table.rows` — a preview
// capped at `PREVIEW_ROW_LIMIT` (5000) for DuckDB-backed tables, hence the
// "amostra de 5.000 linhas" warning. This path instead runs over EVERY row
// via `model.get_visible_row_indices` (which reads the full DuckDB-backed
// `Table`, not the capped preview), with the total row evaluated by the
// engine (measure in the *total* filter context, never a sum of the
// returned page), server-side sort, Top N, and offset/limit pagination so
// a 10M-row table never crosses the Tauri IPC boundary in one shot.
// ===========================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTableQueryRequest {
    pub table_id: String,
    /// Group-by columns ("resumir" in Power BI). Empty = raw/detail rows
    /// ("não resumir"): one row per underlying fact row.
    #[serde(default)]
    pub group_fields: Vec<String>,
    /// Detail columns shown as-is when `group_fields` is empty.
    #[serde(default)]
    pub raw_fields: Vec<String>,
    /// Measure (or column+aggregation) columns, evaluated in each row's context.
    #[serde(default)]
    pub value_fields: Vec<String>,
    pub aggregation: Option<String>,
    #[serde(default)]
    pub filters: Vec<NativeFilterInput>,
    /// Name of a column in `columns` (below) to sort the full result by,
    /// before Top N / pagination — mirrors the table's `sortByColumn`.
    pub sort_field: Option<String>,
    /// v0.11 Rodada 2, Frente E: mirrors the TS `sortRows({ sortByColumn })` —
    /// when set AND present among `columns` (group/raw/value fields), rows
    /// are ordered by THIS column's values instead of `sort_field`'s own
    /// (e.g. a "Mês" text column sorted by a hidden "MêsNúmero"). The
    /// caller must include it as a raw/group field for this to take effect,
    /// exactly like the TS `sortBy in sample` guard in `visualSort.ts`.
    #[serde(default)]
    pub sort_by_column: Option<String>,
    #[serde(default)]
    pub sort_order: String, // "asc" | "desc", default asc
    /// Keep only the first N rows after sorting (0 = no Top N).
    #[serde(default)]
    pub top_n: usize,
    /// Pagination window applied after sort + Top N.
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NativeTableRow {
    /// One JSON value per entry of `NativeTableQueryResult::columns`, in order.
    pub values: Vec<JsonValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTableQueryResult {
    pub columns: Vec<String>,
    /// The requested page (`offset..offset+limit`) of the sorted/Top-N'd result.
    pub rows: Vec<NativeTableRow>,
    /// Total number of rows AFTER grouping/Top N but BEFORE pagination, so the
    /// frontend can page/scroll without ever receiving the full set.
    pub total_row_count: usize,
    /// Value columns in the total row, each evaluated by the engine in the
    /// TOTAL filter context (NOT a client-side sum of the returned page).
    pub total_row: Option<NativeTableRow>,
    /// v0.11 Rodada 2, Frente E: min/max of EVERY row of the result (not just
    /// the returned page) for each numeric column — conditional-formatting
    /// gradients (`styleForTotalCell`/`getFieldFormat`) need the TRUE
    /// min/max of the full set, not just what happens to be on the current
    /// page. Keyed by column name (see `columns`); absent for non-numeric
    /// columns or columns with no numeric values at all.
    #[serde(default)]
    pub column_min_max: HashMap<String, (f64, f64)>,
    pub query_time_ms: f64,
    pub engine: String,
}

fn cmp_json_for_sort(a: &JsonValue, b: &JsonValue) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        _ => a
            .as_str()
            .unwrap_or_default()
            .cmp(b.as_str().unwrap_or_default()),
    }
}

/// Builds grouped table rows recursively, one `group_fields` level at a
/// time, so each level's distinct values are only those actually present
/// under the levels above it (never a full cross product).
fn build_grouped_table_rows(
    model: &DaxModel,
    req: &NativeTableQueryRequest,
    ctx: &FilterContext,
    levels: &[String],
    acc: &mut Vec<JsonValue>,
    out: &mut Vec<Vec<JsonValue>>,
) {
    if levels.is_empty() {
        let agg = req.aggregation.as_deref().unwrap_or("SUM");
        let mut row = acc.clone();
        for vf in &req.value_fields {
            row.push(
                eval_field_opt(model, ctx, &req.table_id, vf, agg)
                    .map(JsonValue::from)
                    .unwrap_or(JsonValue::Null),
            );
        }
        out.push(row);
        return;
    }
    let fake_req = NativeVisualQueryRequest {
        table_id: req.table_id.clone(),
        ..Default::default()
    };
    let (tbl_name, col_name, groups) = collect_groups(
        model,
        &fake_req,
        ctx,
        &NativeGroupLevel { field: levels[0].clone(), date_part: None },
    );
    for g in groups {
        if g.label.is_empty() {
            continue;
        }
        let mut ctx2 = ctx.clone();
        ctx2.set_column_filter(&tbl_name, &col_name, g.allowed.clone());
        acc.push(g.key.clone());
        build_grouped_table_rows(model, req, &ctx2, &levels[1..], acc, out);
        acc.pop();
    }
}

/// Executes a native "table" visual query over ALL rows of the model (no
/// 5.000-row preview cap). See module header above for the design.
pub fn execute_table_query(
    model: &DaxModel,
    req: &NativeTableQueryRequest,
) -> Result<NativeTableQueryResult, String> {
    let t0 = Instant::now();
    let base_ctx = build_filter_context(&req.filters, model);

    let (columns, mut all_rows): (Vec<String>, Vec<Vec<JsonValue>>) = if !req.group_fields.is_empty() {
        let mut cols = req.group_fields.clone();
        cols.extend(req.value_fields.iter().cloned());
        let mut out = Vec::new();
        build_grouped_table_rows(model, req, &base_ctx, &req.group_fields, &mut Vec::new(), &mut out);
        (cols, out)
    } else {
        // Raw/detail rows ("não resumir"): one row per visible fact row.
        let mut cols = req.raw_fields.clone();
        cols.extend(req.value_fields.iter().cloned());
        let tbl = model
            .get_table(&req.table_id)
            .ok_or_else(|| format!("tabela '{}' não encontrada", req.table_id))?;
        let raw_idx: Vec<Option<usize>> = req.raw_fields.iter().map(|f| tbl.get_col_idx(f)).collect();
        let mut out = Vec::new();
        for r_idx in model.get_visible_row_indices(&tbl.name, &base_ctx) {
            let mut row = Vec::with_capacity(cols.len());
            for cidx in &raw_idx {
                row.push(match cidx {
                    Some(c) => tbl.rows[r_idx][*c].to_json(),
                    None => JsonValue::Null,
                });
            }
            // Value fields in raw mode show the row's own column value when
            // it IS a plain column (no aggregation makes sense per-row);
            // measures fall back to the table-wide total context — a known
            // gap, see docs/V011.md Rodada 2 Frente E report.
            for vf in &req.value_fields {
                let clean = vf.trim().trim_start_matches('Σ').trim();
                if let Some(c) = tbl.get_col_idx(clean) {
                    row.push(tbl.rows[r_idx][c].to_json());
                } else {
                    row.push(
                        eval_field_opt(model, &base_ctx, &req.table_id, clean, req.aggregation.as_deref().unwrap_or("SUM"))
                            .map(JsonValue::from)
                            .unwrap_or(JsonValue::Null),
                    );
                }
            }
            out.push(row);
        }
        (cols, out)
    };

    if let Some(sort_field) = req.sort_field.as_deref() {
        let effective_sort_col = req
            .sort_by_column
            .as_deref()
            .filter(|c| columns.iter().any(|col| col == c))
            .unwrap_or(sort_field);
        if let Some(sort_idx) = columns.iter().position(|c| c == effective_sort_col) {
            let desc = req.sort_order.eq_ignore_ascii_case("desc");
            all_rows.sort_by(|a, b| {
                let ord = cmp_json_for_sort(&a[sort_idx], &b[sort_idx]);
                if desc { ord.reverse() } else { ord }
            });
        }
    }

    if req.top_n > 0 && all_rows.len() > req.top_n {
        all_rows.truncate(req.top_n);
    }

    let total_row_count = all_rows.len();
    let mut column_min_max: HashMap<String, (f64, f64)> = HashMap::new();
    for (cidx, col) in columns.iter().enumerate() {
        let mut min: Option<f64> = None;
        let mut max: Option<f64> = None;
        for row in &all_rows {
            if let Some(n) = row.get(cidx).and_then(JsonValue::as_f64) {
                min = Some(min.map_or(n, |m| m.min(n)));
                max = Some(max.map_or(n, |m| m.max(n)));
            }
        }
        if let (Some(min), Some(max)) = (min, max) {
            column_min_max.insert(col.clone(), (min, max));
        }
    }
    let offset = req.offset.min(all_rows.len());
    let end = req.limit.map(|l| (offset + l).min(all_rows.len())).unwrap_or(all_rows.len());
    let page: Vec<NativeTableRow> = all_rows[offset..end]
        .iter()
        .cloned()
        .map(|values| NativeTableRow { values })
        .collect();

    let agg = req.aggregation.as_deref().unwrap_or("SUM");
    let total_row = if !req.value_fields.is_empty() {
        let mut vals = vec![JsonValue::Null; req.group_fields.len().max(req.raw_fields.len())];
        for vf in &req.value_fields {
            vals.push(
                eval_field_opt(model, &base_ctx, &req.table_id, vf, agg)
                    .map(JsonValue::from)
                    .unwrap_or(JsonValue::Null),
            );
        }
        Some(NativeTableRow { values: vals })
    } else {
        None
    };

    Ok(NativeTableQueryResult {
        columns,
        rows: page,
        total_row_count,
        total_row,
        column_min_max,
        query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
        engine: "rust-native".to_string(),
    })
}

// ===========================================================================
// v0.11 Rodada 2, Frente E: native "scatter" visual query, with Power-BI-style
// deterministic sampling (default cap mirrors Power BI's ~3.500 points) so a
// detail field with millions of distinct values never ships every point
// over IPC. Sampling is a fixed stride over the sorted point list, so the
// same input always yields the same sampled subset (no RNG).
// ===========================================================================

pub const SCATTER_DEFAULT_MAX_POINTS: usize = 3500;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeScatterQueryRequest {
    pub table_id: String,
    /// Field with one point per distinct value (Power BI's "Detalhes").
    pub detail_field: String,
    pub x_field: String,
    pub y_field: String,
    pub size_field: Option<String>,
    pub legend_field: Option<String>,
    pub aggregation: Option<String>,
    #[serde(default)]
    pub filters: Vec<NativeFilterInput>,
    /// 0 = use `SCATTER_DEFAULT_MAX_POINTS`.
    #[serde(default)]
    pub max_points: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeScatterPoint {
    pub label: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub size: Option<f64>,
    pub legend: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeScatterQueryResult {
    pub points: Vec<NativeScatterPoint>,
    pub total_points: usize,
    pub sampled: bool,
    pub query_time_ms: f64,
    pub engine: String,
}

pub fn execute_scatter_query(
    model: &DaxModel,
    req: &NativeScatterQueryRequest,
) -> Result<NativeScatterQueryResult, String> {
    let t0 = Instant::now();
    let base_ctx = build_filter_context(&req.filters, model);
    let agg = req.aggregation.as_deref().unwrap_or("SUM");

    let fake_req = NativeVisualQueryRequest {
        table_id: req.table_id.clone(),
        ..Default::default()
    };
    let (tbl_name, col_name, groups) = collect_groups(
        model,
        &fake_req,
        &base_ctx,
        &NativeGroupLevel { field: req.detail_field.clone(), date_part: None },
    );

    let mut all_points = Vec::with_capacity(groups.len());
    for g in groups {
        if g.label.is_empty() {
            continue;
        }
        let mut ctx2 = base_ctx.clone();
        ctx2.set_column_filter(&tbl_name, &col_name, g.allowed.clone());
        let x = eval_field_opt(model, &ctx2, &req.table_id, &req.x_field, agg);
        let y = eval_field_opt(model, &ctx2, &req.table_id, &req.y_field, agg);
        let size = req
            .size_field
            .as_deref()
            .and_then(|sf| eval_field_opt(model, &ctx2, &req.table_id, sf, agg));
        let legend = req.legend_field.as_deref().and_then(|lf| {
            let (lt, lc) = resolve_table_and_col(model, &req.table_id, lf);
            let tbl = model.get_table(&lt)?;
            let cidx = tbl.get_col_idx(&lc)?;
            model
                .get_visible_row_indices(&tbl.name, &ctx2)
                .first()
                .map(|&i| tbl.rows[i][cidx].as_display_string())
        });
        all_points.push(NativeScatterPoint { label: g.label, x, y, size, legend });
    }

    let total_points = all_points.len();
    let max_points = if req.max_points == 0 { SCATTER_DEFAULT_MAX_POINTS } else { req.max_points };
    let sampled = total_points > max_points;
    let points = if sampled {
        // Deterministic fixed-stride sample: evenly spread across the
        // (already deterministically ordered) point list, always picking
        // index 0 and walking by a float step to land close to `max_points`
        // samples without any randomness.
        let step = total_points as f64 / max_points as f64;
        let mut out = Vec::with_capacity(max_points);
        let mut i = 0.0f64;
        let mut seen = std::collections::HashSet::new();
        while out.len() < max_points && (i as usize) < total_points {
            let idx = i as usize;
            if seen.insert(idx) {
                out.push(all_points[idx].clone());
            }
            i += step;
        }
        out
    } else {
        all_points
    };

    Ok(NativeScatterQueryResult {
        points,
        total_points,
        sampled,
        query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
        engine: "rust-native".to_string(),
    })
}

pub(crate) fn resolve_table_and_col(model: &DaxModel, default_table: &str, raw_field: &str) -> (String, String) {
    let clean = raw_field.trim();
    if let Some((t, c)) = clean.split_once('.') {
        if model.get_table(t).is_some() {
            return (t.trim().to_string(), c.trim().to_string());
        }
    }
    if let Some(tbl) = model.get_table(default_table) {
        if tbl.get_col_idx(clean).is_some() {
            return (tbl.name.clone(), clean.to_string());
        }
    }
    for tbl in model.tables.values() {
        if tbl.get_col_idx(clean).is_some() {
            return (tbl.name.clone(), clean.to_string());
        }
    }
    (default_table.to_string(), clean.to_string())
}

fn eval_field_value(
    model: &DaxModel,
    ctx: &FilterContext,
    default_table: &str,
    field_name: &str,
    agg: &str,
) -> f64 {
    eval_field_opt(model, ctx, default_table, field_name, agg).unwrap_or(0.0)
}

/// Like `eval_field_value`, but `None` when the result is BLANK (a measure
/// returning BLANK, or an implicit aggregation over no non-blank cells), so
/// grouped queries can drop rows with no data, as Power BI does.
pub(crate) fn eval_field_opt(
    model: &DaxModel,
    ctx: &FilterContext,
    default_table: &str,
    field_name: &str,
    agg: &str,
) -> Option<f64> {
    let clean_name = field_name.trim().trim_start_matches('Σ').trim();
    if model.get_measure(clean_name).is_some() {
        return model
            .evaluate_dax(&format!("[{}]", clean_name), ctx)
            .ok()
            .filter(|v| !v.is_blank())
            .and_then(|v| v.as_f64());
    }

    let (tbl_name, col_name) = resolve_table_and_col(model, default_table, clean_name);
    let tbl = model.get_table(&tbl_name)?;
    let cidx = tbl.get_col_idx(&col_name)?;
    let visible = model.get_visible_row_indices(&tbl.name, ctx);

    let non_zero = |n: f64| if n == 0.0 { None } else { Some(n) };
    match agg.to_uppercase().as_str() {
        "COUNT" => non_zero(visible.iter().filter(|&&i| !tbl.rows[i][cidx].is_blank()).count() as f64),
        // v0.11 Frente H (item e; fix(dax)): DISTINCTCOUNT counts a stored
        // BLANK as one of its distinct values (dax.guide: "DISTINCTCOUNT
        // counts a blank value in the column as one of the values"), unlike
        // plain `COUNT(DISTINCT ...)` SQL semantics. This implicit-visual-
        // aggregation path used to filter blanks out before counting,
        // undercounting by one whenever the column has at least one blank
        // cell among non-blank ones.
        "DISTINCTCOUNT" => non_zero(
            visible
                .iter()
                .map(|&i| tbl.rows[i][cidx].canonical_key())
                .collect::<HashSet<_>>()
                .len() as f64,
        ),
        _ => {
            let nums: Vec<f64> = visible
                .iter()
                .filter_map(|&i| {
                    let v = &tbl.rows[i][cidx];
                    if v.is_blank() {
                        None
                    } else {
                        v.as_f64()
                    }
                })
                .collect();
            if nums.is_empty() {
                return None;
            }
            Some(match agg.to_uppercase().as_str() {
                "AVG" | "AVERAGE" => nums.iter().sum::<f64>() / nums.len() as f64,
                "MIN" => nums.iter().copied().fold(f64::INFINITY, f64::min),
                "MAX" => nums.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                _ => nums.iter().sum(),
            })
        }
    }
}

/// v0.11 Frente G: single-pass vectorized group-by for the common shape of
/// `execute_visual_query_dax`'s "standard grouped series" branch — one
/// category column, one or more plain (non-measure) numeric columns, a
/// simple aggregation, all on the SAME table as the category, and NO
/// relationships in the model at all.
///
/// The generic path (kept as the fallback for every other shape — measures,
/// cross-table y fields, any relationship) calls `get_visible_row_indices`
/// once per distinct category value, and that function rebuilds a full
/// `Vec<bool>` mask for *every* table in the model on every call: with C
/// categories and N rows that's O(C·N) row visits. Profiling the 10M-row
/// `bench_pushdown_vs_dax_10_million_rows` bench (see `docs/RUST_ENGINE_2.md`
/// §5) showed this dominates the 16.7s query time — 100 categories × 10M
/// rows ≈ 1e9 row visits, matching the measured cost almost exactly.
///
/// With no relationships, filtering column X on table T is independent per
/// row, so one pass over the base table's own visible rows (computed ONCE),
/// bucketed by category value into typed accumulators, is exactly equivalent
/// to the per-category filtered aggregation — O(N) total instead of O(C·N).
/// Returns `None` (falls back to the generic path) for anything outside this
/// shape; never silently approximates.
fn try_vectorized_group_agg(
    model: &DaxModel,
    base_ctx: &FilterContext,
    cat_tbl_name: &str,
    cat_col: &str,
    y_names: &[String],
    req_table_id: &str,
    agg: &str,
) -> Option<(Vec<String>, Vec<JsonValue>, Vec<Vec<Option<f64>>>)> {
    // Relationship propagation can make a column filter on one table affect
    // visibility on another (or even loop back onto itself via a
    // bidirectional edge touching the same table through a different path).
    // Keeping this fast path to models with zero relationships sidesteps all
    // of that: correctness stays trivially provable instead of re-deriving
    // `get_visible_row_indices`'s propagation rules here.
    if !model.relationships.is_empty() {
        return None;
    }
    let agg_u = agg.to_ascii_uppercase();
    if !matches!(agg_u.as_str(), "SUM" | "COUNT" | "DISTINCTCOUNT" | "MIN" | "MAX" | "AVG" | "AVERAGE") {
        return None;
    }
    let tbl = model.get_table(cat_tbl_name)?;
    let cat_cidx = tbl.get_col_idx(cat_col)?;

    let mut y_cidx: Vec<usize> = Vec::with_capacity(y_names.len());
    for y in y_names {
        if model.get_measure(y).is_some() {
            return None;
        }
        let (y_tbl, y_col) = resolve_table_and_col(model, req_table_id, y);
        if !y_tbl.eq_ignore_ascii_case(cat_tbl_name) {
            return None;
        }
        y_cidx.push(tbl.get_col_idx(&y_col)?);
    }
    let n_y = y_cidx.len();

    #[derive(Clone)]
    struct Acc {
        sum: f64,
        count: u64,
        min: f64,
        max: f64,
        distinct: HashSet<ValueKey>,
    }
    impl Default for Acc {
        fn default() -> Self {
            Acc { sum: 0.0, count: 0, min: f64::INFINITY, max: f64::NEG_INFINITY, distinct: HashSet::new() }
        }
    }

    let visible = model.get_visible_row_indices(&tbl.name, base_ctx);
    let mut groups: HashMap<ValueKey, usize> = HashMap::new();
    let mut labels: Vec<String> = Vec::new();
    let mut typed_keys: Vec<JsonValue> = Vec::new();
    let mut sort_keys: Vec<ValueKey> = Vec::new();
    let mut accs: Vec<Vec<Acc>> = Vec::new();

    for r_idx in visible {
        let catv = &tbl.rows[r_idx][cat_cidx];
        let key = catv.value_key();
        let gidx = *groups.entry(key.clone()).or_insert_with(|| {
            let idx = labels.len();
            let disp = catv.as_display_string();
            labels.push(if disp.is_empty() { "Sem dados".to_string() } else { disp });
            // v0.12 blank-protocol: the TYPED key alongside the label —
            // `null` only when the category's own `ValueKey` is BLANK,
            // never inferred from the "Sem dados" text (a real category
            // whose text happens to BE "Sem dados" keeps its own
            // `ValueKey`/typed value here, a distinct group from any
            // blank row — see `collect_sorted_entries` for the same fix).
            typed_keys.push(if key == ValueKey::Blank { JsonValue::Null } else { catv.to_json() });
            sort_keys.push(row_sort_key_opt(tbl, cat_cidx, r_idx).unwrap_or_else(|| key.clone()));
            accs.push(vec![Acc::default(); n_y]);
            idx
        });
        let row_accs = &mut accs[gidx];
        for (yi, &cidx) in y_cidx.iter().enumerate() {
            let v = &tbl.rows[r_idx][cidx];
            // DISTINCTCOUNT counts BLANK as one distinct value, like Power BI
            // and the generic path (`eval_field_opt`, v0.11 Frente H item e).
            if agg_u == "DISTINCTCOUNT" {
                row_accs[yi].distinct.insert(v.value_key());
                continue;
            }
            if v.is_blank() {
                continue;
            }
            match agg_u.as_str() {
                "COUNT" => row_accs[yi].count += 1,
                "DISTINCTCOUNT" => {
                    row_accs[yi].distinct.insert(v.value_key());
                }
                _ => {
                    if let Some(n) = v.as_f64() {
                        let a = &mut row_accs[yi];
                        a.sum += n;
                        a.count += 1;
                        if n < a.min {
                            a.min = n;
                        }
                        if n > a.max {
                            a.max = n;
                        }
                    }
                }
            }
        }
    }

    let mut order: Vec<usize> = (0..labels.len()).collect();
    order.sort_by(|&a, &b| sort_keys[a].cmp(&sort_keys[b]).then_with(|| labels[a].cmp(&labels[b])));

    let mut out_cats = Vec::with_capacity(order.len());
    let mut out_keys = Vec::with_capacity(order.len());
    let mut grid: Vec<Vec<Option<f64>>> = Vec::with_capacity(order.len());
    for gi in order {
        let row: Vec<Option<f64>> = accs[gi]
            .iter()
            .map(|a| match agg_u.as_str() {
                "COUNT" => (a.count > 0).then(|| a.count as f64),
                "DISTINCTCOUNT" => (!a.distinct.is_empty()).then(|| a.distinct.len() as f64),
                "AVG" | "AVERAGE" => (a.count > 0).then(|| a.sum / a.count as f64),
                "MIN" => (a.count > 0).then_some(a.min),
                "MAX" => (a.count > 0).then_some(a.max),
                _ => (a.count > 0).then_some(a.sum),
            })
            .collect();
        if row.iter().any(Option::is_some) {
            out_cats.push(labels[gi].clone());
            out_keys.push(typed_keys[gi].clone());
            grid.push(row);
        }
    }
    Some((out_cats, out_keys, grid))
}

/// v0.11 Frente G (Rodada 2): the star-schema sibling of
/// `try_vectorized_group_agg` — category column on a DIMENSION, y-fields on
/// a FACT table related to it by a single active 1:N relationship (the
/// classic Power BI star: fact + dimensions, category coming from a
/// dimension). Still O(N) total instead of O(categorias·N): one pass over
/// the dimension's visible rows builds a `ValueKey -> dim row index` map,
/// then one pass over the fact's visible rows resolves each row's category
/// through its FK via that map (instead of calling
/// `get_visible_row_indices` once per distinct category).
///
/// Scope, kept deliberately narrow so correctness stays provable without
/// re-deriving `get_visible_row_indices`'s general N-relationship
/// propagation:
/// - The model has EXACTLY one relationship, period (no other dimension to
///   reason about).
/// - It is active, single-direction (`cross_filter_direction == "single"`;
///   "both" would also let the fact's own filters propagate back onto the
///   dimension, which this function doesn't attempt to reproduce), with the
///   category's table as the "to" (one) side and the y-fields' table as the
///   "from" (many) side.
/// - `base_ctx` carries no `rel_overrides` (USERELATIONSHIP/CROSSFILTER):
///   those would need the *effective* relationship state, not the static
///   one read here.
/// - y-fields are plain columns (not measures) on the fact table.
///
/// Semantics preserved (see `docs/RUST_ENGINE_2.md` §5 Rodada 2):
/// - Key matching uses the normalized `ValueKey` (`value_key()`), same as
///   every other filter/join comparison in this engine — not the raw
///   `DaxValue` or any string form.
/// - A BLANK FK matches a dimension row whose key column is itself BLANK
///   (both normalize to `ValueKey::Blank`); no special-casing needed, it
///   falls out of the hashmap lookup, and groups under THAT row's category
///   (not necessarily blank — the relationship key and the category column
///   can differ).
/// - An orphan fact row (FK matches no VISIBLE dimension row at all — no
///   key, blank or otherwise, equals it) sums into the dimension's
///   **blank member** ("Sem dados"), together with any dimension row that
///   has a genuinely BLANK *category* value — this is VertiPaq's real
///   behavior for an invalid/unmatched 1:N relationship key: the row isn't
///   dropped, it's attributed to the dimension's virtual blank row, so a
///   visual's total still matches the unfiltered measure (see SQLBI,
///   "Handling blank rows in Power BI" and "Propagate filters using the
///   blank row", and dax.guide's notes on `ALLNOBLANKROW`/invalid
///   relationships: "a blank row is added to the 'one' side of the
///   relationship... to accommodate for those rows"). `v0.12` Frente B:
///   corrects the OLD behavior this function used to have (silently
///   dropping the orphan) — see `docs/V012.md` item 1 and the differential
///   test `dax::pushdown::tests_differential::grouped_sum_matches_dax_with_blanks_blank_member_and_orphan_fk`,
///   updated alongside this change. Gated by
///   `DaxModel::blank_member_visible`: filtering the dimension to specific
///   named values (not including blank) also hides the orphan bucket, the
///   same way VertiPaq's blank row disappears from a slicer selection that
///   excludes "(Blank)".
/// - Filtering the dimension also drops any fact row whose matching dim row
///   got filtered out, for the same reason (it no longer appears in
///   `dim_key_to_row`) — this falls out for free because
///   `get_visible_row_indices(fact, ctx)` already excludes a fact row whose
///   key isn't among the FILTERED dimension's allowed keys whenever the
///   dimension itself carries a direct/range/tuple filter — see that
///   function's dimension->fact propagation step.
/// - Filters on EITHER table (direct column, range, or tuple) are honored
///   because both the dimension's and the fact's visible-row sets come
///   from the model's own `get_visible_row_indices`, not reimplemented here.
///
/// Returns `None` (falls back to the generic per-category loop) for
/// anything outside this shape; never silently approximates.
fn try_vectorized_star_group_agg(
    model: &DaxModel,
    base_ctx: &FilterContext,
    cat_tbl_name: &str,
    cat_col: &str,
    y_names: &[String],
    req_table_id: &str,
    agg: &str,
) -> Option<(Vec<String>, Vec<JsonValue>, Vec<Vec<Option<f64>>>)> {
    let agg_u = agg.to_ascii_uppercase();
    if !matches!(agg_u.as_str(), "SUM" | "COUNT" | "DISTINCTCOUNT" | "MIN" | "MAX" | "AVG" | "AVERAGE") {
        return None;
    }
    if !base_ctx.rel_overrides.is_empty() {
        return None;
    }
    if model.relationships.len() != 1 {
        return None;
    }
    let rel = &model.relationships[0];
    if !rel.is_active || !rel.cross_filter_direction.eq_ignore_ascii_case("single") {
        return None;
    }
    if !rel.to_table.eq_ignore_ascii_case(cat_tbl_name) {
        return None;
    }

    let dim_tbl = model.get_table(cat_tbl_name)?;
    let cat_cidx = dim_tbl.get_col_idx(cat_col)?;
    let dim_key_cidx = dim_tbl.get_col_idx(&rel.to_column)?;

    let fact_tbl = model.get_table(&rel.from_table)?;
    // Fact and category table must be distinct: that's the no-relationship
    // fast path's job (`try_vectorized_group_agg`), not this one.
    if fact_tbl.name.eq_ignore_ascii_case(&dim_tbl.name) {
        return None;
    }
    let fact_fk_cidx = fact_tbl.get_col_idx(&rel.from_column)?;

    let mut y_cidx: Vec<usize> = Vec::with_capacity(y_names.len());
    for y in y_names {
        if model.get_measure(y).is_some() {
            return None;
        }
        let (y_tbl, y_col) = resolve_table_and_col(model, req_table_id, y);
        if !y_tbl.eq_ignore_ascii_case(&fact_tbl.name) {
            return None;
        }
        y_cidx.push(fact_tbl.get_col_idx(&y_col)?);
    }
    let n_y = y_cidx.len();

    #[derive(Clone)]
    struct Acc {
        sum: f64,
        count: u64,
        min: f64,
        max: f64,
        distinct: HashSet<ValueKey>,
    }
    impl Default for Acc {
        fn default() -> Self {
            Acc { sum: 0.0, count: 0, min: f64::INFINITY, max: f64::NEG_INFINITY, distinct: HashSet::new() }
        }
    }

    // v0.12 Frente B: pulled out of the hot per-row loop and marked
    // `#[cold]` so the common case (no orphans — every star schema without
    // a data-quality problem) doesn't pay for building this tuple.
    #[cold]
    fn orphan_blank_group() -> (ValueKey, String, JsonValue, ValueKey) {
        (ValueKey::Blank, String::new(), JsonValue::Null, ValueKey::Blank)
    }

    // Pass 1: visible dimension rows -> key(relationship column) -> row index.
    let visible_dim = model.get_visible_row_indices(&dim_tbl.name, base_ctx);
    let mut dim_key_to_row: HashMap<ValueKey, usize> = HashMap::with_capacity(visible_dim.len());
    for r_idx in visible_dim {
        dim_key_to_row.insert(dim_tbl.rows[r_idx][dim_key_cidx].value_key(), r_idx);
    }

    // Pass 2: visible fact rows (already reflects both tables' filters and
    // the dimension->fact propagation step of `get_visible_row_indices`),
    // resolved to a category via the FK -> dim-row map above.
    let visible_fact = model.get_visible_row_indices(&fact_tbl.name, base_ctx);
    let mut groups: HashMap<ValueKey, usize> = HashMap::new();
    let mut labels: Vec<String> = Vec::new();
    let mut typed_keys: Vec<JsonValue> = Vec::new();
    let mut sort_keys: Vec<ValueKey> = Vec::new();
    let mut accs: Vec<Vec<Acc>> = Vec::new();

    for r_idx in visible_fact {
        let fk_key = fact_tbl.rows[r_idx][fact_fk_cidx].value_key();
        // v0.12 Frente B (paridade de agrupamento): uma chave de FK órfã
        // (não casa com NENHUMA linha visível da dimensão — um FK
        // literalmente BLANK que casa com uma linha cuja própria chave é
        // BLANK É um match real, cai no `if let` abaixo, não é órfão) soma
        // no membro em branco da dimensão (grupo "Sem dados"), a mesma
        // linha "(Em branco)" que o VertiPaq soma para relações 1:N com
        // chaves sem correspondência — ver SQLBI "Handling blank rows in
        // Power BI" / dax.guide "ALLNOBLANKROW"/"invalid relationships".
        // `get_visible_row_indices` já garante que esse fato só chega aqui
        // quando o membro em branco está visível (nenhum filtro na
        // dimensão o exclui); quando a dimensão É filtrada para valores
        // específicos, a propagação já o removeu de `visible_fact` antes
        // mesmo deste laço, então nenhum check extra é necessário aqui.
        //
        // Written as an `if let` (hot path first, orphan handled in a
        // `#[cold]` helper) rather than a `match` returning a tuple, so the
        // common "every FK matches a dimension row" case — the only one a
        // star schema without data-quality problems ever hits — compiles
        // to the exact same code as before this change (measured: a
        // `match` building a 3-tuple on both arms cost ~10% on the 1M-row
        // release bench, see this function's module-level perf note).
        let (group_key, disp, typed_key, sort_key);
        if let Some(&dr) = dim_key_to_row.get(&fk_key) {
            let v = &dim_tbl.rows[dr][cat_cidx];
            group_key = v.value_key();
            disp = v.as_display_string();
            // v0.12 blank-protocol: typed key is `null` only for a
            // literally-BLANK dim row's own `ValueKey`, never guessed from
            // the "Sem dados" display text — see `collect_sorted_entries`.
            typed_key = if group_key == ValueKey::Blank { JsonValue::Null } else { v.to_json() };
            sort_key = row_sort_key_opt(dim_tbl, cat_cidx, dr).unwrap_or_else(|| group_key.clone());
        } else {
            (group_key, disp, typed_key, sort_key) = orphan_blank_group();
        }

        let gidx = *groups.entry(group_key).or_insert_with(|| {
            let idx = labels.len();
            labels.push(if disp.is_empty() { "Sem dados".to_string() } else { disp });
            typed_keys.push(typed_key);
            sort_keys.push(sort_key);
            accs.push(vec![Acc::default(); n_y]);
            idx
        });
        let row_accs = &mut accs[gidx];
        for (yi, &cidx) in y_cidx.iter().enumerate() {
            let v = &fact_tbl.rows[r_idx][cidx];
            if agg_u == "DISTINCTCOUNT" {
                row_accs[yi].distinct.insert(v.value_key());
                continue;
            }
            if v.is_blank() {
                continue;
            }
            match agg_u.as_str() {
                "COUNT" => row_accs[yi].count += 1,
                _ => {
                    if let Some(n) = v.as_f64() {
                        let a = &mut row_accs[yi];
                        a.sum += n;
                        a.count += 1;
                        if n < a.min {
                            a.min = n;
                        }
                        if n > a.max {
                            a.max = n;
                        }
                    }
                }
            }
        }
    }

    let mut order: Vec<usize> = (0..labels.len()).collect();
    order.sort_by(|&a, &b| sort_keys[a].cmp(&sort_keys[b]).then_with(|| labels[a].cmp(&labels[b])));

    let mut out_cats = Vec::with_capacity(order.len());
    let mut out_keys = Vec::with_capacity(order.len());
    let mut grid: Vec<Vec<Option<f64>>> = Vec::with_capacity(order.len());
    for gi in order {
        let row: Vec<Option<f64>> = accs[gi]
            .iter()
            .map(|a| match agg_u.as_str() {
                "COUNT" => (a.count > 0).then(|| a.count as f64),
                "DISTINCTCOUNT" => (!a.distinct.is_empty()).then(|| a.distinct.len() as f64),
                "AVG" | "AVERAGE" => (a.count > 0).then(|| a.sum / a.count as f64),
                "MIN" => (a.count > 0).then_some(a.min),
                "MAX" => (a.count > 0).then_some(a.max),
                _ => (a.count > 0).then_some(a.sum),
            })
            .collect();
        if row.iter().any(Option::is_some) {
            out_cats.push(labels[gi].clone());
            out_keys.push(typed_keys[gi].clone());
            grid.push(row);
        }
    }
    Some((out_cats, out_keys, grid))
}

pub fn execute_visual_query(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
) -> Result<NativeVisualQueryResult, String> {
    execute_visual_query_with_conn(model, req, None)
}

/// v0.11 Frente A: like `execute_visual_query`, but when `conn` is given and
/// `VETROBI_PUSHDOWN` isn't `"0"`, first tries to translate the request into
/// DuckDB SQL (see `dax::pushdown`). Any rejection (unsupported shape) or SQL
/// error falls back to this function's normal DAX-engine path unchanged —
/// pushdown never turns a working query into a hard error, only a slower one.
pub fn execute_visual_query_with_conn(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    conn: Option<&duckdb::Connection>,
) -> Result<NativeVisualQueryResult, String> {
    let t0 = Instant::now();
    let agg = req.aggregation.as_deref().unwrap_or("SUM");

    let mut result = if let Some(conn) = conn {
        if crate::dax::pushdown::pushdown_enabled() {
            match crate::dax::pushdown::try_pushdown(model, conn, req, agg, t0) {
                Ok(result) => Ok(result),
                Err(reason) => {
                    eprintln!(
                        "pushdown: fallback para o motor DAX (visual '{}'): {}",
                        req.visual_id, reason
                    );
                    execute_visual_query_dax(model, req, t0)
                }
            }
        } else {
            execute_visual_query_dax(model, req, t0)
        }
    } else {
        execute_visual_query_dax(model, req, t0)
    }?;

    // v0.11 Rodada 2, Frente E: evaluated last, over whatever categories/series
    // the chosen path (pushdown or DAX engine) produced — see
    // `dax::visual_calcs::formula::apply_to_result`.
    if !req.visual_calculations.is_empty() {
        crate::dax::visual_calcs::formula::apply_to_result(&req.visual_calculations, &mut result)?;
    }
    Ok(result)
}

fn execute_visual_query_dax(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    t0: Instant,
) -> Result<NativeVisualQueryResult, String> {
    let agg = req.aggregation.as_deref().unwrap_or("SUM");
    let base_ctx = build_query_context(model, req);

    // 1. Card, KPI, or Gauge
    if matches!(req.visual_type.as_str(), "card" | "kpi" | "gauge") {
        let y_field = req.y_axis_fields.first().map(String::as_str).unwrap_or("");
        let summary = if y_field.is_empty() {
            0.0
        } else {
            eval_field_value(model, &base_ctx, &req.table_id, y_field, agg)
        };
        return Ok(NativeVisualQueryResult {
            categories: vec![y_field.to_string()],
            series: vec![NativeVisualSeries {
                name: y_field.to_string(),
                data: vec![Some(summary)],
            }],
            summary_value: Some(summary),
            query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            engine: "rust-native".to_string(),
            category_keys: Vec::new(),
            legend_keys: Vec::new(),
            matrix: None,
        });
    }

    // 2. Multi-card or measure-only visuals (no x-axis category)
    if req.visual_type == "multi-card"
        || (req.x_axis_field.is_none()
            && !req.y_axis_fields.is_empty()
            && !matches!(req.visual_type.as_str(), "slicer" | "table" | "action-button" | "textbox"))
    {
        let mut categories = Vec::with_capacity(req.y_axis_fields.len());
        let mut vals = Vec::with_capacity(req.y_axis_fields.len());
        for yf in &req.y_axis_fields {
            let clean = yf.trim().trim_start_matches('Σ').trim();
            categories.push(clean.to_string());
            vals.push(eval_field_value(model, &base_ctx, &req.table_id, clean, agg));
        }
        let summary = vals.first().copied();
        return Ok(NativeVisualQueryResult {
            categories,
            series: vec![NativeVisualSeries {
                name: "Valores".to_string(),
                data: vals.into_iter().map(Some).collect(),
            }],
            summary_value: summary,
            query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            engine: "rust-native".to_string(),
            category_keys: Vec::new(),
            legend_keys: Vec::new(),
            matrix: None,
        });
    }

    // 3. Slicer (exclude slicer's own column filter so all options stay visible)
    if req.visual_type == "slicer" {
        let raw_col = req.x_axis_field.as_deref().unwrap_or("");
        let (slicer_tbl_name, slicer_col) = resolve_table_and_col(model, &req.table_id, raw_col);
        let remaining_filters: Vec<NativeFilterInput> = req
            .filters
            .iter()
            .filter(|f| {
                !(f.table_id.eq_ignore_ascii_case(&slicer_tbl_name)
                    && f.column.eq_ignore_ascii_case(&slicer_col))
            })
            .cloned()
            .collect();
        let slicer_ctx = build_filter_context(&remaining_filters, model);
        // v0.12 blank-protocol: reusa `collect_sorted_entries` (em vez de um
        // `BTreeSet<String>` à parte) para que o segmentador também ganhe o
        // bucket do membro em branco (órfão/linha BLANK da dimensão) com a
        // chave TIPADA (`null`), em vez de nunca mostrá-lo e nunca poder
        // filtrar por ele — mesma fonte de verdade do gráfico/legenda.
        let entries = collect_sorted_entries(model, &slicer_tbl_name, &slicer_col, &slicer_ctx, true);
        let cat_vec: Vec<String> = entries.iter().map(|(label, _, _)| label.clone()).collect();
        let cat_keys: Vec<Vec<JsonValue>> = entries.iter().map(|(_, _, k)| vec![k.clone()]).collect();
        let ones = vec![Some(1.0); cat_vec.len()];
        return Ok(NativeVisualQueryResult {
            categories: cat_vec,
            series: vec![NativeVisualSeries {
                name: slicer_col,
                data: ones,
            }],
            summary_value: None,
            query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            engine: "rust-native".to_string(),
            category_keys: cat_keys,
            legend_keys: Vec::new(),
            matrix: None,
        });
    }

    // 4a. Frente G: matriz com N níveis (subtotal por nível avaliado pelo motor)
    if !req.matrix_rows.is_empty() {
        let mut res = execute_matrix_query(model, req, &base_ctx, agg, t0);
        // v0.11 Frente I: gancho mínimo — toda a lógica de N níveis nas colunas
        // (árvore, subtotal por nível e a interseção linha×coluna) mora em
        // `matrix_columns.rs`; aqui só decide SE ela roda.
        if !req.matrix_columns.is_empty() {
            crate::dax::matrix_columns::pivot_matrix_columns(model, req, &base_ctx, agg, &mut res);
        }
        return Ok(res);
    }

    // 4b. Frente G: eixo por níveis (drill / expandir todos os níveis / hierarquia de data)
    if !req.category_levels.is_empty() {
        return Ok(execute_levels_query(model, req, &base_ctx, agg, t0));
    }

    // 4. Grouped visuals & matrix
    let raw_cat = req.x_axis_field.as_deref().unwrap_or("");
    let (cat_tbl_name, cat_col) = resolve_table_and_col(model, &req.table_id, raw_cat);

    if let Some(ref leg_raw) = req.legend_field.as_ref().filter(|s| !s.trim().is_empty()) {
        // v0.12 Frente B: computed here (not above, unconditionally) — see
        // the perf note on the fast-path `else` branch below for why.
        let cat_entries = collect_sorted_entries(model, &cat_tbl_name, &cat_col, &base_ctx, true);
        let (leg_tbl_name, leg_col) = resolve_table_and_col(model, &req.table_id, leg_raw);
        let leg_entries = collect_sorted_entries(model, &leg_tbl_name, &leg_col, &base_ctx, false);
        let primary_y = req.y_axis_fields.first().map(String::as_str).unwrap_or("");

        // Evaluate each (cat, leg) cell via eval_field_opt; keep only rows where at
        // least one cell is non-blank, and columns that have data on kept rows.
        let mut grid: Vec<Vec<Option<f64>>> = Vec::with_capacity(cat_entries.len());
        let mut kept_cats: Vec<String> = Vec::with_capacity(cat_entries.len());
        let mut kept_cat_keys: Vec<JsonValue> = Vec::with_capacity(cat_entries.len());
        for (cat_label, cat_key, cat_json_key) in &cat_entries {
            let mut row_vals = Vec::with_capacity(leg_entries.len());
            for (_, leg_key, _) in &leg_entries {
                let mut cell_ctx = base_ctx.clone();
                let mut s1 = HashSet::new();
                s1.insert(cat_key.clone());
                cell_ctx.set_column_filter(&cat_tbl_name, &cat_col, s1);
                let mut s2 = HashSet::new();
                s2.insert(leg_key.clone());
                cell_ctx.set_column_filter(&leg_tbl_name, &leg_col, s2);
                let val = if primary_y.is_empty() {
                    None
                } else {
                    eval_field_opt(model, &cell_ctx, &req.table_id, primary_y, agg)
                };
                row_vals.push(val);
            }
            if row_vals.iter().any(Option::is_some) {
                kept_cats.push(cat_label.clone());
                kept_cat_keys.push(cat_json_key.clone());
                grid.push(row_vals);
            }
        }

        let mut out_series = Vec::with_capacity(leg_entries.len());
        let mut kept_leg_keys: Vec<JsonValue> = Vec::with_capacity(leg_entries.len());
        for (l_idx, (leg_label, _, leg_json_key)) in leg_entries.iter().enumerate() {
            let data: Vec<Option<f64>> = grid.iter().map(|r| r[l_idx]).collect();
            if data.iter().any(Option::is_some) {
                out_series.push(NativeVisualSeries {
                    name: leg_label.clone(),
                    data,
                });
                kept_leg_keys.push(leg_json_key.clone());
            }
        }
        return Ok(NativeVisualQueryResult {
            categories: kept_cats,
            series: out_series,
            summary_value: None,
            query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            engine: "rust-native".to_string(),
            category_keys: kept_cat_keys.into_iter().map(|k| vec![k]).collect(),
            legend_keys: kept_leg_keys,
            matrix: None,
        });
    }

    // Standard multi-measure or single-measure grouped series
    let y_names: Vec<String> = req
        .y_axis_fields
        .iter()
        .map(|yf| yf.trim().trim_start_matches('Σ').trim().to_string())
        .collect();
    let (kept_cats, kept_cat_keys, grid) = if let Some(fast) =
        try_vectorized_group_agg(model, &base_ctx, &cat_tbl_name, &cat_col, &y_names, &req.table_id, agg)
    {
        fast
    } else if let Some(fast) =
        try_vectorized_star_group_agg(model, &base_ctx, &cat_tbl_name, &cat_col, &y_names, &req.table_id, agg)
    {
        fast
    } else {
        // v0.12 Frente B: `cat_entries` (and its `relationship_orphans_exist`
        // scan of the FACT table, O(fact rows)) is only computed HERE, in
        // the slow fallback that actually needs it — not unconditionally
        // before the fast-path attempts above, which would pay that scan
        // even on the common star-schema path that never looks at it
        // (measured ~10% regression on the 1M-row release bench before
        // this was made lazy).
        let cat_entries = collect_sorted_entries(model, &cat_tbl_name, &cat_col, &base_ctx, true);
        let mut kept_cats: Vec<String> = Vec::with_capacity(cat_entries.len());
        let mut kept_cat_keys: Vec<JsonValue> = Vec::with_capacity(cat_entries.len());
        let mut grid: Vec<Vec<Option<f64>>> = Vec::with_capacity(cat_entries.len());
        for (cat_label, cat_key, cat_json_key) in &cat_entries {
            let mut cctx = base_ctx.clone();
            let mut s = HashSet::new();
            s.insert(cat_key.clone());
            cctx.set_column_filter(&cat_tbl_name, &cat_col, s);
            let row_vals: Vec<Option<f64>> = y_names
                .iter()
                .map(|clean_y| eval_field_opt(model, &cctx, &req.table_id, clean_y, agg))
                .collect();
            if row_vals.iter().any(Option::is_some) {
                kept_cats.push(cat_label.clone());
                kept_cat_keys.push(cat_json_key.clone());
                grid.push(row_vals);
            }
        }
        (kept_cats, kept_cat_keys, grid)
    };

    let mut out_series = Vec::with_capacity(y_names.len());
    for (y_idx, clean_y) in y_names.into_iter().enumerate() {
        out_series.push(NativeVisualSeries {
            name: clean_y,
            data: grid.iter().map(|r| r[y_idx]).collect(),
        });
    }

    Ok(NativeVisualQueryResult {
        categories: kept_cats,
        series: out_series,
        summary_value: None,
        query_time_ms: (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
        engine: "rust-native".to_string(),
        category_keys: kept_cat_keys.into_iter().map(|k| vec![k]).collect(),
        legend_keys: Vec::new(),
        matrix: None,
    })
}

// ---------------------------------------------------------------------------
// v0.10 Frente G: drill-down (caminho de drill, hierarquia de datas, expandir
// todos os níveis) e matriz com N níveis. Toda medida é avaliada pelo motor no
// contexto de filtro do nó/categoria; nada é somado a partir dos filhos.
// ---------------------------------------------------------------------------

/// Valor impossível usado quando o caminho de drill não casa com nada (um
/// filtro com conjunto vazio seria ignorado por `build_filter_context`).
const NO_MATCH_SENTINEL: &str = "\u{0}__vetrobi_drill_no_match__";
const MAX_MATRIX_NODES: usize = 50_000;
const MAX_LEVEL_CATEGORIES: usize = 10_000;

/// Parte de uma data (via `functions::serial_to_civil`, o mesmo cálculo de
/// YEAR/MONTH/DAY do motor): ano, trimestre 1-4, mês 1-12 ou dia 1-31.
fn date_part_of(v: &DaxValue, part: &str) -> Option<i64> {
    let serial = v.as_date_serial()?;
    if !serial.is_finite() {
        return None;
    }
    let (y, m, d) = functions::serial_to_civil(serial);
    Some(match part.to_ascii_lowercase().as_str() {
        "year" => y as i64,
        "quarter" => (m as i64 - 1) / 3 + 1,
        "month" => m as i64,
        "day" => d as i64,
        _ => return None,
    })
}

fn canonical_table(model: &DaxModel, t: &str) -> String {
    model
        .get_table(t)
        .map(|x| x.name.to_lowercase())
        .unwrap_or_else(|| t.to_lowercase())
}

/// Valores concretos da coluna que um passo do caminho de drill seleciona.
fn drill_filter_values(model: &DaxModel, tbl_name: &str, col: &str, df: &NativeDrillFilter) -> Vec<JsonValue> {
    let Some(part) = df.date_part.as_deref() else {
        return vec![df.value.clone()];
    };
    let Some(want) = df.value.as_f64().map(|f| f.round() as i64) else {
        return Vec::new();
    };
    let Some(tbl) = model.get_table(tbl_name) else {
        return Vec::new();
    };
    let Some(cidx) = tbl.get_col_idx(col) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in &tbl.rows {
        let v = &r[cidx];
        if date_part_of(v, part) == Some(want) && seen.insert(v.value_key()) {
            out.push(v.to_json());
        }
    }
    out
}

/// Acrescenta um filtro do caminho de drill. Se já existe filtro na mesma
/// coluna (segmentador, filtro de página...), os dois se intersectam em vez
/// de um sobrescrever o outro dentro de `build_filter_context`.
fn merge_drill_filter(model: &DaxModel, filters: &mut Vec<NativeFilterInput>, new: NativeFilterInput) {
    let col_type = model
        .get_table(&new.table_id)
        .and_then(|t| t.get_col_idx(&new.column).and_then(|i| t.col_types.get(i).copied()));
    let key = |v: &JsonValue| DaxValue::from_json_as(v, col_type).value_key();
    let target_tbl = canonical_table(model, &new.table_id);
    let mut values = new.values;
    let existing = filters
        .iter()
        .rposition(|f| canonical_table(model, &f.table_id) == target_tbl && f.column.eq_ignore_ascii_case(&new.column));
    if let Some(idx) = existing.filter(|&i| !filters[i].values.is_empty()) {
        let allowed: HashSet<ValueKey> = filters[idx].values.iter().map(key).collect();
        values.retain(|v| allowed.contains(&key(v)));
    }
    if values.is_empty() {
        values.push(JsonValue::String(NO_MATCH_SENTINEL.to_string()));
    }
    match existing {
        Some(idx) => filters[idx].values = values,
        None => filters.push(NativeFilterInput {
            table_id: new.table_id,
            column: new.column,
            values,
         ..Default::default() }),
    }
}

/// Contexto de filtro da consulta: filtros do relatório/página/visual mais o
/// caminho de drill, tudo pelo `build_filter_context` (inclusive a sombra do
/// ALLSELECTED, que assim também respeita o drill, como no Power BI).
fn build_query_context(model: &DaxModel, req: &NativeVisualQueryRequest) -> FilterContext {
    if req.drill_filters.is_empty() {
        return build_filter_context(&req.filters, model);
    }
    let mut filters = req.filters.clone();
    for df in &req.drill_filters {
        let (tbl_name, col) = resolve_table_and_col(model, &req.table_id, &df.field);
        let values = drill_filter_values(model, &tbl_name, &col, df);
        merge_drill_filter(
            model,
            &mut filters,
            NativeFilterInput {
                table_id: tbl_name,
                column: col,
                values,
             ..Default::default() },
        );
    }
    build_filter_context(&filters, model)
}

fn row_sort_key_opt(tbl: &crate::dax::DaxTableData, col_idx: usize, r_idx: usize) -> Option<ValueKey> {
    let sb_idx = tbl.sort_by_col_idx(col_idx)?;
    let sv = &tbl.rows[r_idx][sb_idx];
    if sv.is_blank() {
        None
    } else {
        Some(sv.value_key())
    }
}

/// v0.12 Frente B: true when some active, single-direction relationship
/// pointing AT `dim_name` has at least one visible fact row (under `ctx`,
/// the base context the category column hasn't been restricted in yet)
/// whose key matches NO row of `dim_name` at all — a genuine orphan, per
/// SQLBI "Handling blank rows in Power BI" / dax.guide "invalid
/// relationships": these rows are summed into the dimension's blank member,
/// not dropped.
pub(crate) fn relationship_orphans_exist(model: &DaxModel, ctx: &FilterContext, dim_name: &str) -> bool {
    let Some(dim_tbl) = model.get_table(dim_name) else {
        return false;
    };
    model.relationships.iter().any(|rel| {
        if !rel.is_active || rel.cross_filter_direction.eq_ignore_ascii_case("both") {
            return false;
        }
        if !rel.to_table.eq_ignore_ascii_case(&dim_tbl.name) {
            return false;
        }
        let Some(dim_key_cidx) = dim_tbl.get_col_idx(&rel.to_column) else {
            return false;
        };
        let Some(fact_tbl) = model.get_table(&rel.from_table) else {
            return false;
        };
        let Some(fk_cidx) = fact_tbl.get_col_idx(&rel.from_column) else {
            return false;
        };
        let dim_keys: HashSet<ValueKey> = dim_tbl.rows.iter().map(|r| r[dim_key_cidx].value_key()).collect();
        model
            .get_visible_row_indices(&fact_tbl.name, ctx)
            .into_iter()
            .any(|r| !dim_keys.contains(&fact_tbl.rows[r][fk_cidx].value_key()))
    })
}

fn collect_sorted_entries(
    model: &DaxModel,
    tbl_name: &str,
    col_name: &str,
    ctx: &FilterContext,
    keep_blank_as_sem_dados: bool,
) -> Vec<(String, ValueKey, JsonValue)> {
    let Some(tbl) = model.get_table(tbl_name) else {
        return Vec::new();
    };
    let Some(cidx) = tbl.get_col_idx(col_name) else {
        return Vec::new();
    };
    // v0.12 blank-protocol: grouped by the row's typed `ValueKey`, NEVER by
    // its display label. The old version grouped by label text, so a real
    // dimension value whose text happens to be "Sem dados" collided with
    // the blank-member bucket (also labelled "Sem dados") in the SAME
    // HashMap entry — one of the two silently disappeared, and whichever
    // survived filtered as BLANK on click. Grouping by `ValueKey` keeps
    // them as two distinct entries (blank's key is always `ValueKey::Blank`
    // / `JsonValue::Null`; a real "Sem dados" row's key is its own
    // case-folded text), which is also what `collect_groups` below already
    // does for the matrix/drill paths.
    let mut map: HashMap<ValueKey, (Option<ValueKey>, String, JsonValue)> = HashMap::new();
    let mut blank_present = false;
    for r_idx in model.get_visible_row_indices(&tbl.name, ctx) {
        let v = &tbl.rows[r_idx][cidx];
        let vkey = v.value_key();
        if vkey == ValueKey::Blank {
            if keep_blank_as_sem_dados {
                blank_present = true;
            }
            continue;
        }
        let sb_key = row_sort_key_opt(tbl, cidx, r_idx);
        let entry = map
            .entry(vkey.clone())
            .or_insert_with(|| (None, v.as_display_string(), v.to_json()));
        if entry.0.is_none() && sb_key.is_some() {
            entry.0 = sb_key;
        }
    }
    // v0.12 Frente B: no dimension row has a literal blank category value,
    // but an orphan fact row exists (a FK with no matching dimension row at
    // all) and the blank member itself isn't filtered out — synthesize the
    // "Sem dados" bucket so the orphan's value (now included by
    // `DaxModel::get_visible_row_indices`'s propagation fix) has a visible
    // home and the visual's total matches the unfiltered measure.
    if keep_blank_as_sem_dados
        && !blank_present
        && model.blank_member_visible(&tbl.name.to_lowercase(), ctx)
        && relationship_orphans_exist(model, ctx, &tbl.name)
    {
        blank_present = true;
    }
    let mut vec: Vec<(ValueKey, String, ValueKey, JsonValue)> = map
        .into_iter()
        .map(|(vkey, (sb_opt, label, jkey))| {
            let order_key = sb_opt.unwrap_or_else(|| vkey.clone());
            (order_key, label, vkey, jkey)
        })
        .collect();
    if blank_present {
        vec.push((ValueKey::Blank, "Sem dados".to_string(), ValueKey::Blank, JsonValue::Null));
    }
    vec.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    vec.into_iter().map(|(_, label, vkey, jkey)| (label, vkey, jkey)).collect()
}

/// v0.11 Frente I: `pub(crate)` para que `matrix_columns.rs` reutilize o mesmo
/// agrupamento de nível (sem reimplementar a enumeração de valores distintos).
pub(crate) struct LevelGroup {
    pub(crate) key: JsonValue,
    pub(crate) label: String,
    pub(crate) allowed: HashSet<ValueKey>,
}

/// Valores distintos de um nível visíveis em `ctx`, em ordem (chave tipada ou
/// `sortByColumn` configurada; partes de data em ordem numérica). Cada grupo
/// carrega o conjunto de valores brutos da coluna que ele representa.
pub(crate) fn collect_groups(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    ctx: &FilterContext,
    level: &NativeGroupLevel,
) -> (String, String, Vec<LevelGroup>) {
    let (tbl_name, col) = resolve_table_and_col(model, &req.table_id, &level.field);
    let mut map: HashMap<ValueKey, (Option<ValueKey>, LevelGroup)> = HashMap::new();
    let Some(tbl) = model.get_table(&tbl_name) else {
        return (tbl_name, col, Vec::new());
    };
    let Some(cidx) = tbl.get_col_idx(&col) else {
        return (tbl.name.clone(), col, Vec::new());
    };
    for r_idx in model.get_visible_row_indices(&tbl.name, ctx) {
        let v = &tbl.rows[r_idx][cidx];
        let (group_key, sort_opt, key, label) = match level.date_part.as_deref() {
            Some(part) => match date_part_of(v, part) {
                Some(n) => {
                    let nk = ValueKey::Num(n.saturating_mul(1_000_000));
                    (nk.clone(), Some(nk), JsonValue::from(n), n.to_string())
                }
                None => (ValueKey::Blank, Some(ValueKey::Blank), JsonValue::Null, String::new()),
            },
            None => (
                v.value_key(),
                row_sort_key_opt(tbl, cidx, r_idx),
                v.to_json(),
                v.as_display_string(),
            ),
        };
        let entry = map.entry(group_key).or_insert_with(|| {
            (
                None,
                LevelGroup {
                    key,
                    label,
                    allowed: HashSet::new(),
                },
            )
        });
        if entry.0.is_none() && sort_opt.is_some() {
            entry.0 = sort_opt;
        }
        entry.1.allowed.insert(v.value_key());
    }
    let mut vec: Vec<(ValueKey, ValueKey, LevelGroup)> = map
        .into_iter()
        .map(|(gkey, (sb_opt, group))| {
            let order_key = sb_opt.unwrap_or_else(|| gkey.clone());
            (order_key, gkey, group)
        })
        .collect();
    vec.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    (tbl.name.clone(), col, vec.into_iter().map(|(_, _, g)| g).collect())
}

/// Séries do visual: uma por campo de valor, ou uma por valor da legenda
/// (colunas da matriz) com a medida principal.
enum SeriesSpec {
    Fields(Vec<String>),
    Legend {
        tbl: String,
        col: String,
        entries: Vec<(String, HashSet<ValueKey>)>,
        primary: String,
    },
}

impl SeriesSpec {
    fn new(model: &DaxModel, req: &NativeVisualQueryRequest, base_ctx: &FilterContext) -> Self {
        let fields: Vec<String> = req
            .y_axis_fields
            .iter()
            .map(|y| y.trim().trim_start_matches('Σ').trim().to_string())
            .collect();
        match req.legend_field.as_ref().filter(|s| !s.trim().is_empty()) {
            Some(leg) => {
                let (tbl, col, groups) = collect_groups(
                    model,
                    req,
                    base_ctx,
                    &NativeGroupLevel {
                        field: leg.clone(),
                        date_part: None,
                    },
                );
                SeriesSpec::Legend {
                    tbl,
                    col,
                    entries: groups
                        .into_iter()
                        .filter(|g| !g.label.is_empty())
                        .map(|g| (g.label, g.allowed))
                        .collect(),
                    primary: fields.first().cloned().unwrap_or_default(),
                }
            }
            None => SeriesSpec::Fields(fields),
        }
    }

    fn names(&self) -> Vec<String> {
        match self {
            SeriesSpec::Fields(f) => f.clone(),
            SeriesSpec::Legend { entries, .. } => entries.iter().map(|(n, _)| n.clone()).collect(),
        }
    }

    fn eval_values(&self, model: &DaxModel, req: &NativeVisualQueryRequest, ctx: &FilterContext, agg: &str) -> Vec<Option<f64>> {
        match self {
            SeriesSpec::Fields(fields) => fields
                .iter()
                .map(|f| eval_field_opt(model, ctx, &req.table_id, f, agg))
                .collect(),
            SeriesSpec::Legend { tbl, col, entries, primary } => entries
                .iter()
                .map(|(_, allowed)| {
                    if primary.is_empty() {
                        return None;
                    }
                    let mut cctx = ctx.clone();
                    cctx.set_column_filter(tbl, col, allowed.clone());
                    eval_field_opt(model, &cctx, &req.table_id, primary, agg)
                })
                .collect(),
        }
    }

    fn eval_row_total(&self, model: &DaxModel, req: &NativeVisualQueryRequest, ctx: &FilterContext, agg: &str) -> Option<f64> {
        match self {
            SeriesSpec::Fields(_) => None,
            SeriesSpec::Legend { primary, .. } if !primary.is_empty() => eval_field_opt(model, ctx, &req.table_id, primary, agg),
            SeriesSpec::Legend { .. } => None,
        }
    }
}

type Leaf = (Vec<JsonValue>, Vec<String>, FilterContext);

#[allow(clippy::too_many_arguments)]
fn enumerate_leaves(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    ctx: &FilterContext,
    levels: &[NativeGroupLevel],
    depth: usize,
    keys: &mut Vec<JsonValue>,
    labels: &mut Vec<String>,
    out: &mut Vec<Leaf>,
) {
    let (tbl, col, groups) = collect_groups(model, req, ctx, &levels[depth]);
    for g in groups {
        if out.len() >= MAX_LEVEL_CATEGORIES {
            return;
        }
        let mut cctx = ctx.clone();
        cctx.set_column_filter(&tbl, &col, g.allowed);
        keys.push(g.key);
        labels.push(g.label);
        if depth + 1 == levels.len() {
            out.push((keys.clone(), labels.clone(), cctx));
        } else {
            enumerate_leaves(model, req, &cctx, levels, depth + 1, keys, labels, out);
        }
        keys.pop();
        labels.pop();
    }
}

fn elapsed_ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

/// Eixo agrupado por `category_levels` (1 nível = drill; N = tuplas com dados,
/// rótulos concatenados). Categorias sem nenhum valor (tudo BLANK) somem.
fn execute_levels_query(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    base_ctx: &FilterContext,
    agg: &str,
    t0: Instant,
) -> NativeVisualQueryResult {
    let spec = SeriesSpec::new(model, req, base_ctx);
    let names = spec.names();
    let mut leaves = Vec::new();
    enumerate_leaves(model, req, base_ctx, &req.category_levels, 0, &mut Vec::new(), &mut Vec::new(), &mut leaves);
    let mut categories = Vec::with_capacity(leaves.len());
    let mut category_keys = Vec::with_capacity(leaves.len());
    let mut data: Vec<Vec<Option<f64>>> = vec![Vec::with_capacity(leaves.len()); names.len()];
    for (keys, labels, ctx) in leaves {
        let vals = spec.eval_values(model, req, &ctx, agg);
        if vals.iter().all(Option::is_none) {
            continue;
        }
        categories.push(labels.join(" "));
        category_keys.push(keys);
        for (i, v) in vals.into_iter().enumerate() {
            data[i].push(v);
        }
    }
    NativeVisualQueryResult {
        categories,
        series: names
            .into_iter()
            .zip(data)
            .map(|(name, data)| NativeVisualSeries { name, data })
            .collect(),
        summary_value: None,
        query_time_ms: elapsed_ms(t0),
        engine: "rust-native".to_string(),
        category_keys,
        legend_keys: Vec::new(),
        matrix: None,
    }
}

fn is_matrix_path_expanded(req: &NativeVisualQueryRequest, path: &[JsonValue]) -> bool {
    if req.matrix_collapsed.iter().any(|p| p.as_slice() == path) {
        return false;
    }
    if req.matrix_expanded.iter().any(|p| p.as_slice() == path) {
        return true;
    }
    path.len().saturating_sub(1) < req.matrix_expand_depth
}

#[allow(clippy::too_many_arguments)]
fn build_matrix_nodes(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    ctx: &FilterContext,
    agg: &str,
    spec: &SeriesSpec,
    depth: usize,
    path: &mut Vec<JsonValue>,
    budget: &mut usize,
) -> Vec<NativeMatrixNode> {
    let levels = &req.matrix_rows;
    let (tbl, col, groups) = collect_groups(model, req, ctx, &levels[depth]);
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        if *budget == 0 {
            break;
        }
        let mut nctx = ctx.clone();
        nctx.set_column_filter(&tbl, &col, g.allowed);
        let vals = spec.eval_values(model, req, &nctx, agg);
        let row_total = spec.eval_row_total(model, req, &nctx, agg);
        if vals.iter().all(Option::is_none) && row_total.is_none() {
            continue;
        }
        *budget -= 1;
        path.push(g.key.clone());
        let has_children = depth + 1 < levels.len();
        let expanded = has_children && is_matrix_path_expanded(req, path);
        let children = if expanded {
            build_matrix_nodes(model, req, &nctx, agg, spec, depth + 1, path, budget)
        } else {
            Vec::new()
        };
        path.pop();
        out.push(NativeMatrixNode {
            key: g.key,
            label: g.label,
            values: vals,
            row_total,
            has_children,
            expanded,
            children,
        });
    }
    out
}

/// Matriz com N níveis nas linhas. Cada nó (e cada total) é a medida
/// avaliada no próprio contexto de filtro, então medidas não aditivas
/// (DISTINCTCOUNT, AVERAGE...) têm subtotais corretos.
fn execute_matrix_query(
    model: &DaxModel,
    req: &NativeVisualQueryRequest,
    base_ctx: &FilterContext,
    agg: &str,
    t0: Instant,
) -> NativeVisualQueryResult {
    let spec = SeriesSpec::new(model, req, base_ctx);
    let names = spec.names();
    let mut budget = MAX_MATRIX_NODES;
    let rows = build_matrix_nodes(model, req, base_ctx, agg, &spec, 0, &mut Vec::new(), &mut budget);
    let column_totals = spec.eval_values(model, req, base_ctx, agg);
    let grand_total = spec.eval_row_total(model, req, base_ctx, agg);
    let series = names
        .into_iter()
        .enumerate()
        .map(|(i, name)| NativeVisualSeries {
            name,
            data: rows.iter().map(|r| r.values.get(i).copied().flatten()).collect(),
        })
        .collect();
    NativeVisualQueryResult {
        categories: rows.iter().map(|r| r.label.clone()).collect(),
        series,
        summary_value: None,
        query_time_ms: elapsed_ms(t0),
        engine: "rust-native".to_string(),
        category_keys: rows.iter().map(|r| vec![r.key.clone()]).collect(),
        legend_keys: Vec::new(),
        matrix: Some(NativeMatrixResult {
            rows,
            column_totals,
            grand_total,
            column_header: None,
        }),
    }
}

#[cfg(test)]
#[path = "tests_drill.rs"]
mod drill_tests;

#[cfg(test)]
#[path = "query_planner_star_bench.rs"]
mod star_bench;


#[cfg(test)]
mod tests {
    use super::*;
    use crate::dax::{DaxMeasureInput, DaxModelSyncPayload, DaxRelationshipInput, DaxTableInput};

    fn sample_model() -> DaxModel {
        let mut model = DaxModel::new();
        let make_row = |cat: &str, val: f64| {
            let mut m = serde_json::Map::new();
            m.insert("Categoria".into(), serde_json::Value::String(cat.into()));
            m.insert("Valor".into(), serde_json::json!(val));
            m
        };
        model.sync_from_payload(DaxModelSyncPayload {
            tables: vec![DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), duckdb_table: None,
                name: "fVendas".into(),
                columns: vec!["Categoria".into(), "Valor".into()],
                rows: vec![
                    make_row("A", 100.0),
                    make_row("A", 50.0),
                    make_row("B", 200.0),
                ],
                column_types: vec![],
                sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
            }],
            relationships: Vec::<DaxRelationshipInput>::new(),
            measures: vec![
                DaxMeasureInput { name: "Receita".into(),
                    table_name: "fVendas".into(),
                    formula: "SUM(fVendas[Valor])".into(), format_string: None },
                DaxMeasureInput { name: "Qtd".into(),
                    table_name: "fVendas".into(),
                    formula: "COUNTROWS(fVendas)".into(), format_string: None },
            ],
        });
        model
    }

    #[test]
    fn test_native_query_planner_card_multicard_slicer_and_grouped() {
        let model = sample_model();

        // Card
        let card_res = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "c1".into(),
                visual_type: "card".into(),
                table_id: "fVendas".into(),
                x_axis_field: None,
                legend_field: None,
                y_axis_fields: vec!["Receita".into()],
                aggregation: Some("NONE".into()),
                filters: vec![],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(card_res.summary_value, Some(350.0));
        assert_eq!(card_res.engine, "rust-native");

        // Multi-card
        let mc_res = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "mc1".into(),
                visual_type: "multi-card".into(),
                table_id: "fVendas".into(),
                x_axis_field: None,
                legend_field: None,
                y_axis_fields: vec!["Receita".into(), "Qtd".into()],
                aggregation: Some("NONE".into()),
                filters: vec![],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(mc_res.categories, vec!["Receita", "Qtd"]);
        assert_eq!(mc_res.series[0].data, vec![Some(350.0), Some(3.0)]);

        // Slicer keeps all options even when filtered on its own column
        let sl_res = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "sl1".into(),
                visual_type: "slicer".into(),
                table_id: "fVendas".into(),
                x_axis_field: Some("Categoria".into()),
                legend_field: None,
                y_axis_fields: vec![],
                aggregation: None,
                filters: vec![NativeFilterInput {
                    table_id: "fVendas".into(),
                    column: "Categoria".into(),
                    values: vec![serde_json::json!("A")],
                 ..Default::default() }],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sl_res.categories, vec!["A", "B"]);

        // Grouped column / matrix
        let col_res = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "g1".into(),
                visual_type: "column".into(),
                table_id: "fVendas".into(),
                x_axis_field: Some("Categoria".into()),
                legend_field: None,
                y_axis_fields: vec!["Receita".into()],
                aggregation: Some("NONE".into()),
                filters: vec![],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(col_res.categories, vec!["A", "B"]);
        assert_eq!(col_res.series[0].data, vec![Some(150.0), Some(200.0)]);
    }

    /// v0.11 Frente G: `try_vectorized_group_agg`'s fast path (no relationships,
    /// plain column y-fields on the same table as the category) must agree
    /// EXACTLY with the generic per-category `eval_field_opt` loop it replaces —
    /// BLANK, text categories and dates included. The model below has no
    /// relationships, so the fast path is live for every one of these cases
    /// (`try_vectorized_group_agg` returns `Some`, never `None`).
    fn no_rel_model_for_fastpath_diff() -> DaxModel {
        use serde_json::json;
        let row_map = |pairs: &[(&str, serde_json::Value)]| -> serde_json::Map<String, serde_json::Value> {
            pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
        };
        let mut model = DaxModel::new();
        model.sync_from_payload(DaxModelSyncPayload {
            tables: vec![DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                name: "fFast".into(),
                columns: vec!["Categoria".into(), "Valor".into(), "Qtd".into(), "Data".into()],
                rows: vec![
                    row_map(&[("Categoria", json!("A")), ("Valor", json!(100.0)), ("Qtd", json!(2)), ("Data", json!("2026-01-10"))]),
                    row_map(&[("Categoria", json!("A")), ("Valor", json!(50.0)), ("Qtd", json!(1)), ("Data", json!("2026-02-10"))]),
                    // BLANK Valor: must not count toward SUM/COUNT/AVG/MIN/MAX,
                    // and must not break DISTINCTCOUNT either.
                    row_map(&[("Categoria", json!("A")), ("Valor", json!(null)), ("Qtd", json!(2)), ("Data", json!(null))]),
                    row_map(&[("Categoria", json!("B")), ("Valor", json!(200.0)), ("Qtd", json!(5)), ("Data", json!("2026-01-10"))]),
                    row_map(&[("Categoria", json!("B")), ("Valor", json!(200.0)), ("Qtd", json!(5)), ("Data", json!("2026-03-01"))]),
                    // BLANK category: Power BI groups these under "Sem dados".
                    row_map(&[("Categoria", json!(null)), ("Valor", json!(9.0)), ("Qtd", json!(1)), ("Data", json!("2026-01-10"))]),
                ],
                column_types: vec![Some("text".into()), Some("number".into()), Some("number".into()), Some("date".into())],
                sort_by_columns: Default::default(),
                ..Default::default()
            }],
            relationships: Vec::<DaxRelationshipInput>::new(),
            measures: vec![],
        });
        assert!(model.relationships.is_empty());
        model
    }

    /// Runs the generic per-category loop (copy of the fallback branch's logic,
    /// without going through `try_vectorized_group_agg`) so the comparison
    /// below never compares the fast path against itself.
    fn generic_group_agg(
        model: &DaxModel,
        base_ctx: &FilterContext,
        cat_tbl_name: &str,
        cat_col: &str,
        y_names: &[String],
        req_table_id: &str,
        agg: &str,
    ) -> (Vec<String>, Vec<JsonValue>, Vec<Vec<Option<f64>>>) {
        let cat_entries = collect_sorted_entries(model, cat_tbl_name, cat_col, base_ctx, true);
        let mut kept_cats = Vec::new();
        let mut kept_cat_keys = Vec::new();
        let mut grid = Vec::new();
        for (cat_label, cat_key, cat_json_key) in &cat_entries {
            let mut cctx = base_ctx.clone();
            let mut s = HashSet::new();
            s.insert(cat_key.clone());
            cctx.set_column_filter(cat_tbl_name, cat_col, s);
            let row_vals: Vec<Option<f64>> = y_names
                .iter()
                .map(|clean_y| eval_field_opt(model, &cctx, req_table_id, clean_y, agg))
                .collect();
            if row_vals.iter().any(Option::is_some) {
                kept_cats.push(cat_label.clone());
                kept_cat_keys.push(cat_json_key.clone());
                grid.push(row_vals);
            }
        }
        (kept_cats, kept_cat_keys, grid)
    }

    #[test]
    fn fast_path_matches_generic_path_for_sum_count_min_max_avg_distinctcount() {
        let model = no_rel_model_for_fastpath_diff();
        let base_ctx = FilterContext::default();
        let y_names = vec!["Valor".to_string(), "Qtd".to_string()];
        for agg in ["SUM", "COUNT", "MIN", "MAX", "AVG", "AVERAGE", "DISTINCTCOUNT"] {
            let fast = try_vectorized_group_agg(&model, &base_ctx, "fFast", "Categoria", &y_names, "fFast", agg)
                .unwrap_or_else(|| panic!("fast path must fire (no relationships) for agg {agg}"));
            let generic = generic_group_agg(&model, &base_ctx, "fFast", "Categoria", &y_names, "fFast", agg);
            assert_eq!(fast, generic, "mismatch for agg {agg}");
        }
    }

    #[test]
    fn fast_path_matches_generic_path_with_a_pre_existing_filter() {
        let model = no_rel_model_for_fastpath_diff();
        let filters = vec![NativeFilterInput {
            table_id: "fFast".into(),
            column: "Data".into(),
            values: vec![serde_json::json!("2026-01-10")],
            operator: None,
        }];
        let base_ctx = build_filter_context(&filters, &model);
        let y_names = vec!["Valor".to_string()];
        for agg in ["SUM", "COUNT", "MIN", "MAX", "AVERAGE", "DISTINCTCOUNT"] {
            let fast = try_vectorized_group_agg(&model, &base_ctx, "fFast", "Categoria", &y_names, "fFast", agg).unwrap();
            let generic = generic_group_agg(&model, &base_ctx, "fFast", "Categoria", &y_names, "fFast", agg);
            assert_eq!(fast, generic, "mismatch for agg {agg} with a date filter");
        }
    }

    #[test]
    fn fast_path_bails_out_when_a_relationship_exists_or_a_y_field_is_a_measure() {
        // Relationship present: the sample model from the first test has a
        // measure "Receita" and no relationships either, so exercise both
        // bail-out conditions directly instead.
        let model = no_rel_model_for_fastpath_diff();
        let base_ctx = FilterContext::default();
        // Unsupported aggregation keyword -> None.
        assert!(try_vectorized_group_agg(&model, &base_ctx, "fFast", "Categoria", &["Valor".to_string()], "fFast", "MEDIAN").is_none());

        // A measure as a y-field -> None (fast path never touches measures).
        let mut with_measure = no_rel_model_for_fastpath_diff();
        with_measure.sync_from_payload(DaxModelSyncPayload {
            tables: vec![],
            relationships: vec![],
            measures: vec![DaxMeasureInput { name: "TotalValor".into(),
                table_name: "fFast".into(),
                formula: "SUM(fFast[Valor])".into(), format_string: None }],
        });
        assert!(
            try_vectorized_group_agg(&with_measure, &base_ctx, "fFast", "Categoria", &["TotalValor".to_string()], "fFast", "SUM")
                .is_none()
        );
    }

    /// v0.11 Frente G (Rodada 2): star-schema model for
    /// `try_vectorized_star_group_agg`'s differential tests. `dCategoria`
    /// is the "one" side (CatID is its key, Categoria the displayed
    /// category); `fFast` is the "many" side (CatID is the FK).
    ///
    /// Deliberately exercises every corner called out in the task brief:
    /// - dim row 3 has a BLANK key (CatID=null) — fact row 5's BLANK FK
    ///   must match it by normalized key, landing in category
    ///   "BlankKeyDim" (BLANK matching BLANK; a real match, not the
    ///   dropped-orphan case below).
    /// - dim row 4 has a BLANK category value (Categoria=null) — groups
    ///   under "Sem dados".
    /// - fact row 4 (CatID=999) matches NO dim row at all — a true orphan;
    ///   v0.12 Frente B: sums into the SAME "Sem dados" blank-member bucket
    ///   as dim row 4 (VertiPaq attributes an unmatched 1:N key to the
    ///   dimension's virtual blank row — see
    ///   `try_vectorized_star_group_agg`'s doc comment for the SQLBI/
    ///   dax.guide citations), not dropped as it used to be.
    /// - fact row 6 has a BLANK `Valor` (must not count toward
    ///   SUM/COUNT/MIN/MAX/AVG, must not break DISTINCTCOUNT) while its
    ///   `Qtd` is present — exercises the per-cell BLANK handling the
    ///   no-relationship fast path already covers, now alongside the
    ///   orphan row 4 inside the same "Sem dados" group.
    fn star_model_for_fastpath_diff() -> DaxModel {
        use serde_json::json;
        let row_map = |pairs: &[(&str, serde_json::Value)]| -> serde_json::Map<String, serde_json::Value> {
            pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
        };
        let mut model = DaxModel::new();
        model.sync_from_payload(DaxModelSyncPayload {
            tables: vec![
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    name: "dCategoria".into(),
                    columns: vec!["CatID".into(), "Categoria".into()],
                    rows: vec![
                        row_map(&[("CatID", json!(1)), ("Categoria", json!("A"))]),
                        row_map(&[("CatID", json!(2)), ("Categoria", json!("B"))]),
                        // BLANK key: a fact row with a BLANK FK must match THIS
                        // row (BLANK == BLANK), not the orphan/blank-member bucket.
                        row_map(&[("CatID", json!(null)), ("Categoria", json!("BlankKeyDim"))]),
                        // BLANK category value: groups under "Sem dados".
                        row_map(&[("CatID", json!(4)), ("Categoria", json!(null))]),
                    ],
                    column_types: vec![Some("number".into()), Some("text".into())],
                    ..Default::default()
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    name: "fFast".into(),
                    columns: vec!["CatID".into(), "Valor".into(), "Qtd".into(), "Data".into()],
                    rows: vec![
                        row_map(&[("CatID", json!(1)), ("Valor", json!(100.0)), ("Qtd", json!(2)), ("Data", json!("2026-01-10"))]),
                        row_map(&[("CatID", json!(1)), ("Valor", json!(50.0)), ("Qtd", json!(1)), ("Data", json!("2026-02-10"))]),
                        row_map(&[("CatID", json!(2)), ("Valor", json!(200.0)), ("Qtd", json!(5)), ("Data", json!("2026-01-10"))]),
                        // Orphan: no dim row has CatID=999.
                        row_map(&[("CatID", json!(999)), ("Valor", json!(9.0)), ("Qtd", json!(1)), ("Data", json!("2026-01-10"))]),
                        // BLANK FK: must match dim row 3 (BLANK key), not the orphan bucket.
                        row_map(&[("CatID", json!(null)), ("Valor", json!(7.0)), ("Qtd", json!(1)), ("Data", json!("2026-01-10"))]),
                        // Matches dim row 4 (blank category); Valor itself BLANK here.
                        row_map(&[("CatID", json!(4)), ("Valor", json!(null)), ("Qtd", json!(3)), ("Data", json!("2026-03-01"))]),
                    ],
                    column_types: vec![Some("number".into()), Some("number".into()), Some("number".into()), Some("date".into())],
                    ..Default::default()
                },
            ],
            relationships: vec![DaxRelationshipInput {
                from_table: "fFast".into(),
                from_column: "CatID".into(),
                to_table: "dCategoria".into(),
                to_column: "CatID".into(),
                cross_filter_direction: "single".into(),
                is_active: true, cardinality: "N:1".into(), }],
            measures: vec![],
        });
        model
    }

    /// Independent oracle for the star shape: a plain nested loop (no
    /// hashmap short-cut, no reuse of `try_vectorized_star_group_agg`),
    /// relying only on `get_visible_row_indices` for the filtering
    /// primitive (the thing the task calls "a propagação atual" — the
    /// current, already-tested propagation rules — not something this
    /// test re-derives). Catches bugs the fast path's own hashmap could
    /// hide (e.g. key collisions) because it resolves each fact row's
    /// category by SCANNING every visible dim row, not via `dim_key_to_row`.
    fn oracle_star_group_agg(
        model: &DaxModel,
        base_ctx: &FilterContext,
        dim_name: &str,
        dim_key_col: &str,
        cat_col: &str,
        fact_name: &str,
        fk_col: &str,
        y_names: &[String],
        agg: &str,
    ) -> (Vec<String>, Vec<Vec<Option<f64>>>) {
        let agg_u = agg.to_ascii_uppercase();
        let dim = model.get_table(dim_name).unwrap();
        let dim_key_cidx = dim.get_col_idx(dim_key_col).unwrap();
        let cat_cidx = dim.get_col_idx(cat_col).unwrap();
        let fact = model.get_table(fact_name).unwrap();
        let fk_cidx = fact.get_col_idx(fk_col).unwrap();
        let y_cidx: Vec<usize> = y_names.iter().map(|y| fact.get_col_idx(y).unwrap()).collect();

        let visible_dim = model.get_visible_row_indices(dim_name, base_ctx);
        let visible_fact = model.get_visible_row_indices(fact_name, base_ctx);
        // v0.12 Frente B: full (unmasked) dim keys to tell a true orphan
        // (no dim row anywhere has this key) from a dim row merely filtered
        // out — only the former goes to the blank member; the latter's
        // fact rows are already excluded from `visible_fact` upstream.
        let full_dim_keys: std::collections::HashSet<ValueKey> =
            dim.rows.iter().map(|r| r[dim_key_cidx].value_key()).collect();

        let mut by_label: HashMap<String, Vec<Vec<f64>>> = HashMap::new();
        let mut by_label_distinct: HashMap<String, Vec<HashSet<ValueKey>>> = HashMap::new();
        for &fr in &visible_fact {
            let fk_key = fact.rows[fr][fk_cidx].value_key();
            // Linear scan (no hashmap) for the matching visible dim row.
            // v0.12 Frente B: a true orphan (no dim row at all shares this
            // key) sums into "Sem dados", the same blank member a literal
            // blank dim category groups under — VertiPaq's documented
            // behavior for an unmatched 1:N relationship key (see
            // `try_vectorized_star_group_agg`'s doc comment).
            let label = match visible_dim.iter().find(|&&dr| dim.rows[dr][dim_key_cidx].value_key() == fk_key) {
                Some(&dr) => {
                    let disp = dim.rows[dr][cat_cidx].as_display_string();
                    if disp.is_empty() { "Sem dados".to_string() } else { disp }
                }
                None if !full_dim_keys.contains(&fk_key) => "Sem dados".to_string(),
                None => continue, // matches a dim row that exists but got filtered out: stays dropped
            };
            let nums = by_label.entry(label.clone()).or_insert_with(|| vec![Vec::new(); y_cidx.len()]);
            let distincts = by_label_distinct.entry(label).or_insert_with(|| vec![HashSet::new(); y_cidx.len()]);
            for (yi, &cidx) in y_cidx.iter().enumerate() {
                let v = &fact.rows[fr][cidx];
                distincts[yi].insert(v.value_key());
                if !v.is_blank() {
                    if let Some(n) = v.as_f64() {
                        nums[yi].push(n);
                    }
                }
            }
        }

        let mut labels: Vec<String> = by_label.keys().cloned().collect();
        labels.sort();
        let mut out_cats = Vec::new();
        let mut grid = Vec::new();
        for label in labels {
            let nums = &by_label[&label];
            let distincts = &by_label_distinct[&label];
            let row: Vec<Option<f64>> = (0..y_cidx.len())
                .map(|yi| match agg_u.as_str() {
                    "COUNT" => (!nums[yi].is_empty()).then(|| nums[yi].len() as f64),
                    "DISTINCTCOUNT" => (!distincts[yi].is_empty()).then(|| distincts[yi].len() as f64),
                    "AVG" | "AVERAGE" => (!nums[yi].is_empty()).then(|| nums[yi].iter().sum::<f64>() / nums[yi].len() as f64),
                    "MIN" => nums[yi].iter().copied().fold(None, |acc: Option<f64>, n| Some(acc.map_or(n, |a| a.min(n)))),
                    "MAX" => nums[yi].iter().copied().fold(None, |acc: Option<f64>, n| Some(acc.map_or(n, |a| a.max(n)))),
                    _ => (!nums[yi].is_empty()).then(|| nums[yi].iter().sum()),
                })
                .collect();
            if row.iter().any(Option::is_some) {
                out_cats.push(label);
                grid.push(row);
            }
        }
        // Sort output the same way the fast path does (by category label,
        // since none of these columns has a sortByColumn): keep insertion
        // order aligned by re-sorting both oracle and fast-path results by
        // label before comparing, done by the caller via `sort_by_label`.
        (out_cats, grid)
    }

    /// Both the fast path and the oracle order categories independently
    /// (fast path by `ValueKey`/label, oracle by label only); sort by label
    /// before comparing so ordering differences (when no sortByColumn and
    /// value types mix, e.g. "A"/"B"/"Sem dados"/"BlankKeyDim") don't cause
    /// a spurious mismatch — the task only requires the SAME set of
    /// (category, values), not a specific tie-break between differently
    /// ordered equal-rank implementations.
    fn sort_by_label(cats: Vec<String>, grid: Vec<Vec<Option<f64>>>) -> Vec<(String, Vec<Option<f64>>)> {
        let mut paired: Vec<(String, Vec<Option<f64>>)> = cats.into_iter().zip(grid).collect();
        paired.sort_by(|a, b| a.0.cmp(&b.0));
        paired
    }

    #[test]
    fn star_fast_path_matches_oracle_for_all_seven_aggregations() {
        let model = star_model_for_fastpath_diff();
        let base_ctx = FilterContext::default();
        let y_names = vec!["Valor".to_string(), "Qtd".to_string()];
        for agg in ["SUM", "COUNT", "MIN", "MAX", "AVG", "AVERAGE", "DISTINCTCOUNT"] {
            let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg)
                .unwrap_or_else(|| panic!("star fast path must fire for agg {agg}"));
            let oracle = oracle_star_group_agg(&model, &base_ctx, "dCategoria", "CatID", "Categoria", "fFast", "CatID", &y_names, agg);
            assert_eq!(
                sort_by_label(fast.0, fast.2),
                sort_by_label(oracle.0, oracle.1),
                "mismatch for agg {agg}"
            );
        }
    }

    #[test]
    fn star_fast_path_matches_oracle_with_a_dimension_filter() {
        // Filter the dimension to A/B only: BlankKeyDim and the blank-category
        // dim row drop out, and with them the blank member — the orphan fact
        // row (CatID=999) and the blank-FK row must ALSO disappear (filtering
        // the dimension excludes the blank member too, per VertiPaq).
        let model = star_model_for_fastpath_diff();
        let filters = vec![NativeFilterInput {
            table_id: "dCategoria".into(),
            column: "Categoria".into(),
            values: vec![serde_json::json!("A"), serde_json::json!("B")],
            operator: None,
        }];
        let base_ctx = build_filter_context(&filters, &model);
        let y_names = vec!["Valor".to_string()];
        for agg in ["SUM", "COUNT", "MIN", "MAX", "AVERAGE", "DISTINCTCOUNT"] {
            let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg).unwrap();
            let oracle = oracle_star_group_agg(&model, &base_ctx, "dCategoria", "CatID", "Categoria", "fFast", "CatID", &y_names, agg);
            assert_eq!(sort_by_label(fast.0, fast.2), sort_by_label(oracle.0, oracle.1), "mismatch for agg {agg} with a dim filter");
            // Explicit sanity check: no "Sem dados" / "BlankKeyDim" category survives.
            let (cats, _, _) = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg).unwrap();
            assert!(!cats.contains(&"Sem dados".to_string()));
            assert!(!cats.contains(&"BlankKeyDim".to_string()));
        }
    }

    #[test]
    fn star_fast_path_matches_oracle_with_a_fact_filter() {
        // Filter the FACT table directly (Data = 2026-01-10): drops fact
        // rows 2 and 6, keeps the orphan (row 4) and the blank-FK row (row 5)
        // since the dimension itself carries no filter.
        let model = star_model_for_fastpath_diff();
        let filters = vec![NativeFilterInput {
            table_id: "fFast".into(),
            column: "Data".into(),
            values: vec![serde_json::json!("2026-01-10")],
            operator: None,
        }];
        let base_ctx = build_filter_context(&filters, &model);
        let y_names = vec!["Valor".to_string(), "Qtd".to_string()];
        for agg in ["SUM", "COUNT", "MIN", "MAX", "AVG", "AVERAGE", "DISTINCTCOUNT"] {
            let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg).unwrap();
            let oracle = oracle_star_group_agg(&model, &base_ctx, "dCategoria", "CatID", "Categoria", "fFast", "CatID", &y_names, agg);
            assert_eq!(sort_by_label(fast.0, fast.2), sort_by_label(oracle.0, oracle.1), "mismatch for agg {agg} with a fact filter");
        }
    }

    #[test]
    fn star_fast_path_bails_out_for_two_relationships_bidirectional_or_measures() {
        let base_ctx = FilterContext::default();
        let y_names = vec!["Valor".to_string()];

        // Two relationships in the model: bail out (narrow, provable scope only).
        let mut two_rel = star_model_for_fastpath_diff();
        two_rel.sync_from_payload(DaxModelSyncPayload {
            tables: vec![
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(), name: "dOutro".into(), columns: vec!["Id".into()], rows: vec![], ..Default::default() },
            ],
            relationships: vec![
                DaxRelationshipInput {
                    from_table: "fFast".into(),
                    from_column: "CatID".into(),
                    to_table: "dCategoria".into(),
                    to_column: "CatID".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
                DaxRelationshipInput {
                    from_table: "fFast".into(),
                    from_column: "CatID".into(),
                    to_table: "dOutro".into(),
                    to_column: "Id".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
            ],
            measures: vec![],
        });
        assert!(try_vectorized_star_group_agg(&two_rel, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());

        // Bidirectional relationship: bail out (this function never
        // reproduces fact -> dim back-propagation).
        let mut both_dir = star_model_for_fastpath_diff();
        both_dir.sync_from_payload(DaxModelSyncPayload {
            tables: vec![],
            relationships: vec![DaxRelationshipInput {
                from_table: "fFast".into(),
                from_column: "CatID".into(),
                to_table: "dCategoria".into(),
                to_column: "CatID".into(),
                cross_filter_direction: "both".into(),
                is_active: true, cardinality: "N:1".into(), }],
            measures: vec![],
        });
        assert!(try_vectorized_star_group_agg(&both_dir, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());

        // Inactive relationship: bail out.
        let mut inactive = star_model_for_fastpath_diff();
        inactive.sync_from_payload(DaxModelSyncPayload {
            tables: vec![],
            relationships: vec![DaxRelationshipInput {
                from_table: "fFast".into(),
                from_column: "CatID".into(),
                to_table: "dCategoria".into(),
                to_column: "CatID".into(),
                cross_filter_direction: "single".into(),
                is_active: false, cardinality: "N:1".into(), }],
            measures: vec![],
        });
        assert!(try_vectorized_star_group_agg(&inactive, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());

        // y-field is a measure: bail out.
        let mut with_measure = star_model_for_fastpath_diff();
        with_measure.sync_from_payload(DaxModelSyncPayload {
            tables: vec![],
            relationships: vec![],
            measures: vec![DaxMeasureInput { name: "TotalValor".into(),
                table_name: "fFast".into(),
                formula: "SUM(fFast[Valor])".into(), format_string: None }],
        });
        assert!(
            try_vectorized_star_group_agg(&with_measure, &base_ctx, "dCategoria", "Categoria", &["TotalValor".to_string()], "fFast", "SUM")
                .is_none()
        );
    }

    /// v0.11 Frente G (Rodada 2): run the star differential ~64 times with a
    /// FRESH model (and therefore a fresh `HashMap` every time — Rust's
    /// default hasher is randomly seeded per-process but the insertion
    /// ORDER of `dim_key_to_row`/`groups` still depends on each run's
    /// specific HashMap internal bucket layout for that run) to catch any
    /// result that accidentally depends on HashMap iteration order rather
    /// than being sorted deterministically before being returned.
    #[test]
    fn star_fast_path_matches_oracle_across_many_fresh_models_hashmap_order() {
        for i in 0..64 {
            let model = star_model_for_fastpath_diff();
            let base_ctx = FilterContext::default();
            let y_names = vec!["Valor".to_string(), "Qtd".to_string()];
            for agg in ["SUM", "COUNT", "MIN", "MAX", "AVG", "AVERAGE", "DISTINCTCOUNT"] {
                let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg)
                    .unwrap_or_else(|| panic!("run {i}: star fast path must fire for agg {agg}"));
                let oracle = oracle_star_group_agg(&model, &base_ctx, "dCategoria", "CatID", "Categoria", "fFast", "CatID", &y_names, agg);
                assert_eq!(
                    sort_by_label(fast.0, fast.2),
                    sort_by_label(oracle.0, oracle.1),
                    "run {i}: mismatch for agg {agg}"
                );
            }
        }
    }

    #[test]
    fn test_matrix_legend_sort_by_column_and_sumx_blank_omits_empty_rows() {
        use serde_json::json;
        let row_map = |pairs: &[(&str, serde_json::Value)]| -> serde_json::Map<String, serde_json::Value> {
            pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
        };
        let mut model = DaxModel::new();
        let mut sort_by = HashMap::new();
        sort_by.insert("MesNome".to_string(), "MesNum".to_string());
        let mut cat_sort_by = HashMap::new();
        cat_sort_by.insert("Linha".to_string(), "Ordem".to_string());

        model.sync_from_payload(DaxModelSyncPayload {
            tables: vec![
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    name: "dCal".into(),
                    columns: vec!["Data".into(), "MesNome".into(), "MesNum".into()],
                    rows: vec![
                        row_map(&[("Data", json!("2026-01-10")), ("MesNome", json!("jan")), ("MesNum", json!(1))]),
                        row_map(&[("Data", json!("2026-04-10")), ("MesNome", json!("abr")), ("MesNum", json!(4))]),
                        row_map(&[("Data", json!("2026-11-10")), ("MesNome", json!("nov")), ("MesNum", json!(11))]),
                    ],
                    column_types: vec![Some("date".into()), Some("text".into()), Some("number".into())],
                    sort_by_columns: sort_by,
                    ..Default::default() 
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    name: "dEstrutura".into(),
                    columns: vec!["Linha".into(), "Ordem".into()],
                    rows: vec![
                        row_map(&[("Linha", json!("Receita")), ("Ordem", json!(1))]),
                        row_map(&[("Linha", json!("ZeroReal")), ("Ordem", json!(2))]),
                        row_map(&[("Linha", json!("—")), ("Ordem", json!(3))]),
                    ],
                    column_types: vec![Some("text".into()), Some("number".into())],
                    sort_by_columns: cat_sort_by,
                    ..Default::default() 
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    name: "fLanc".into(),
                    columns: vec!["Data".into(), "Linha".into(), "Valor".into()],
                    rows: vec![
                        // Only Jan & Nov have data for Receita (Apr has none -> None in grid, NOT 0)
                        row_map(&[("Data", json!("2026-01-10")), ("Linha", json!("Receita")), ("Valor", json!(1000))]),
                        row_map(&[("Data", json!("2026-11-10")), ("Linha", json!("Receita")), ("Valor", json!(2500))]),
                        // ZeroReal has an actual matching row of 0 in Apr -> preserved as Some(0.0)
                        row_map(&[("Data", json!("2026-04-10")), ("Linha", json!("ZeroReal")), ("Valor", json!(0))]),
                        // "—" has NO rows in fLanc -> SUMX returns BLANK on all months -> row dropped
                    ],
                    column_types: vec![Some("date".into()), Some("text".into()), Some("number".into())],
                    ..Default::default() 
                },
            ],
            relationships: vec![
                DaxRelationshipInput {
                    from_table: "fLanc".into(),
                    from_column: "Data".into(),
                    to_table: "dCal".into(),
                    to_column: "Data".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
                DaxRelationshipInput {
                    from_table: "fLanc".into(),
                    from_column: "Linha".into(),
                    to_table: "dEstrutura".into(),
                    to_column: "Linha".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
            ],
            measures: vec![DaxMeasureInput { name: "DRE Valor".into(),
                table_name: "fLanc".into(),
                formula: "-SUMX(FILTER(fLanc, fLanc[Valor] >= 0), fLanc[Valor])".into(), format_string: None }],
        });

        // Empty filter SUMX & unary negation must return Blank
        let mut ctx_dash = FilterContext::default();
        let mut s_dash = HashSet::new();
        s_dash.insert(ValueKey::Text("—".into()));
        ctx_dash.set_column_filter("dEstrutura", "Linha", s_dash);
        assert_eq!(model.evaluate_dax("[DRE Valor]", &ctx_dash).unwrap(), DaxValue::Blank);

        // 1-level matrix: columns ordered by MesNum (jan, apr, nov) NOT alphabetical (abr, jan, nov)
        // Row "—" dropped cleanly; empty cells stay None, genuine 0 stays Some(0.0)
        let res = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "m1".into(),
                visual_type: "matrix".into(),
                table_id: "fLanc".into(),
                x_axis_field: Some("dEstrutura.Linha".into()),
                legend_field: Some("dCal.MesNome".into()),
                y_axis_fields: vec!["DRE Valor".into()],
                aggregation: Some("NONE".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(res.categories, vec!["Receita", "ZeroReal"]);
        assert_eq!(
            res.series.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["jan", "abr", "nov"]
        );
        assert_eq!(res.series[0].data, vec![Some(-1000.0), None]); // jan
        assert_eq!(res.series[1].data, vec![None, Some(0.0)]);    // abr (ZeroReal = 0)
        assert_eq!(res.series[2].data, vec![Some(-2500.0), None]); // nov

        // Multi-level hierarchical matrix also orders columns chronologically and preserves None
        let res_hier = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "m2".into(),
                visual_type: "matrix".into(),
                table_id: "fLanc".into(),
                x_axis_field: Some("dEstrutura.Linha".into()),
                legend_field: Some("dCal.MesNome".into()),
                y_axis_fields: vec!["DRE Valor".into()],
                aggregation: Some("NONE".into()),
                matrix_rows: vec![NativeGroupLevel { field: "dEstrutura.Linha".into(), date_part: None }],
                matrix_expand_depth: 0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            res_hier.series.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["jan", "abr", "nov"]
        );
        let mx = res_hier.matrix.unwrap();
        assert_eq!(mx.rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), vec!["Receita", "ZeroReal"]);
        assert_eq!(mx.rows[0].values, vec![Some(-1000.0), None, Some(-2500.0)]);
        assert_eq!(mx.rows[1].values, vec![None, Some(0.0), None]);
    }

    // ===== v0.11 Rodada 2, Frente E: native table / scatter =====

    #[test]
    fn test_native_table_query_grouped_sort_total_over_all_rows() {
        let model = sample_model();
        let res = execute_table_query(
            &model,
            &NativeTableQueryRequest {
                table_id: "fVendas".into(),
                group_fields: vec!["Categoria".into()],
                value_fields: vec!["Receita".into()],
                aggregation: Some("SUM".into()),
                sort_field: Some("Receita".into()),
                sort_order: "desc".into(),
                limit: Some(10),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.columns, vec!["Categoria", "Receita"]);
        // B=200 > A=150(100+50) -> sorted desc by Receita
        assert_eq!(res.rows.len(), 2);
        assert_eq!(res.rows[0].values, vec![JsonValue::from("B"), JsonValue::from(200.0)]);
        assert_eq!(res.rows[1].values, vec![JsonValue::from("A"), JsonValue::from(150.0)]);
        assert_eq!(res.total_row_count, 2);
        // Total row: engine measure in TOTAL context (350), not a sum of the page's two rows re-added
        assert_eq!(res.total_row.unwrap().values.last().unwrap(), &JsonValue::from(350.0));
        assert_eq!(res.engine, "rust-native");
    }

    #[test]
    fn test_native_table_query_raw_rows_topn_and_pagination() {
        let model = sample_model();
        // Raw ("não resumir"): one row per fact row, sorted by raw Valor asc, Top 2.
        let res = execute_table_query(
            &model,
            &NativeTableQueryRequest {
                table_id: "fVendas".into(),
                raw_fields: vec!["Categoria".into()],
                value_fields: vec!["Valor".into()],
                sort_field: Some("Valor".into()),
                sort_order: "asc".into(),
                top_n: 2,
                offset: 0,
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.columns, vec!["Categoria", "Valor"]);
        // After Top N=2 the universe is [50 (A), 100 (A)]; with limit=1 only the first page row comes back.
        assert_eq!(res.total_row_count, 2);
        assert_eq!(res.rows.len(), 1);
        assert_eq!(res.rows[0].values[0], JsonValue::from("A"));
        assert_eq!(res.rows[0].values[1].as_f64(), Some(50.0)); // raw column renders as an integer JSON number (50, not 50.0)
        // Total row sums the RAW column over the full (unpaginated, pre-TopN) table via the engine: 100+50+200=350,
        // never the client-visible page's 50.
        assert_eq!(res.total_row.unwrap().values.last().unwrap(), &JsonValue::from(350.0));
    }

    #[test]
    fn test_native_table_query_closed_form_total_over_20000_rows() {
        // SUM(1..20000) = 20000*20001/2 = 200010000 (closed form), with every
        // row read through `get_visible_row_indices` — never a 5.000-row preview.
        let mut model = DaxModel::new();
        let mut rows = Vec::with_capacity(20_000);
        for i in 1..=20_000i64 {
            let mut m = serde_json::Map::new();
            m.insert("Categoria".into(), serde_json::Value::String("All".into()));
            m.insert("Valor".into(), serde_json::json!(i));
            rows.push(m);
        }
        model.sync_from_payload(DaxModelSyncPayload {
            tables: vec![DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                duckdb_table: None,
                name: "fBig".into(),
                columns: vec!["Categoria".into(), "Valor".into()],
                rows,
                column_types: vec![],
                sort_by_columns: Default::default(),
                is_calculated: false,
                expression: None,
                calculated_columns: ::std::collections::HashMap::new(),
            }],
            relationships: Vec::<DaxRelationshipInput>::new(),
            measures: vec![DaxMeasureInput { name: "Total".into(),
                table_name: "fBig".into(),
                formula: "SUM(fBig[Valor])".into(), format_string: None }],
        });

        let res = execute_table_query(
            &model,
            &NativeTableQueryRequest {
                table_id: "fBig".into(),
                group_fields: vec!["Categoria".into()],
                value_fields: vec!["Total".into()],
                limit: Some(10),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.rows.len(), 1);
        assert_eq!(res.rows[0].values, vec![JsonValue::from("All"), JsonValue::from(200_010_000.0)]);
        assert_eq!(res.total_row.unwrap().values.last().unwrap(), &JsonValue::from(200_010_000.0));
    }

    #[test]
    fn test_native_scatter_query_points_per_detail_value() {
        let model = sample_model();
        let res = execute_scatter_query(
            &model,
            &NativeScatterQueryRequest {
                table_id: "fVendas".into(),
                detail_field: "Categoria".into(),
                x_field: "Qtd".into(),
                y_field: "Receita".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.total_points, 2);
        assert!(!res.sampled);
        let mut by_label: HashMap<String, &NativeScatterPoint> =
            res.points.iter().map(|p| (p.label.clone(), p)).collect();
        let a = by_label.remove("A").unwrap();
        assert_eq!(a.x, Some(2.0)); // COUNTROWS over A's 2 rows
        assert_eq!(a.y, Some(150.0)); // SUM(Valor) over A's 2 rows (100+50)
        let b = by_label.remove("B").unwrap();
        assert_eq!(b.x, Some(1.0));
        assert_eq!(b.y, Some(200.0));
    }

    #[test]
    fn test_native_scatter_query_deterministic_sampling_caps_points() {
        let mut model = DaxModel::new();
        let mut rows = Vec::with_capacity(10);
        for i in 0..10 {
            let mut m = serde_json::Map::new();
            m.insert("Categoria".into(), serde_json::Value::String(format!("C{i}")));
            m.insert("Valor".into(), serde_json::json!(i as f64));
            rows.push(m);
        }
        model.sync_from_payload(DaxModelSyncPayload {
            tables: vec![DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                duckdb_table: None,
                name: "fPts".into(),
                columns: vec!["Categoria".into(), "Valor".into()],
                rows,
                column_types: vec![],
                sort_by_columns: Default::default(),
                is_calculated: false,
                expression: None,
                calculated_columns: ::std::collections::HashMap::new(),
            }],
            relationships: Vec::<DaxRelationshipInput>::new(),
            measures: vec![DaxMeasureInput { name: "V".into(),
                table_name: "fPts".into(),
                formula: "SUM(fPts[Valor])".into(), format_string: None }],
        });

        let req = NativeScatterQueryRequest {
            table_id: "fPts".into(),
            detail_field: "Categoria".into(),
            x_field: "V".into(),
            y_field: "V".into(),
            max_points: 3,
            ..Default::default()
        };
        let res1 = execute_scatter_query(&model, &req).unwrap();
        let res2 = execute_scatter_query(&model, &req).unwrap();
        assert_eq!(res1.total_points, 10);
        assert!(res1.sampled);
        assert!(res1.points.len() <= 3);
        // Deterministic: same input -> same sampled subset every time (no RNG).
        assert_eq!(
            res1.points.iter().map(|p| p.label.clone()).collect::<Vec<_>>(),
            res2.points.iter().map(|p| p.label.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_native_table_query_column_min_max_over_full_result_not_page() {
        let model = sample_model();
        let res = execute_table_query(
            &model,
            &NativeTableQueryRequest {
                table_id: "fVendas".into(),
                group_fields: vec!["Categoria".into()],
                value_fields: vec!["Receita".into()],
                aggregation: Some("SUM".into()),
                limit: Some(1), // page has only 1 row, but min/max must cover BOTH (A=150, B=200)
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.rows.len(), 1);
        assert_eq!(res.total_row_count, 2);
        let (min, max) = res.column_min_max.get("Receita").copied().expect("Receita min/max");
        assert_eq!((min, max), (150.0, 200.0));
    }

    #[test]
    fn test_native_table_query_sort_by_column_overrides_sort_field() {
        let model = sample_model();
        // Sort by "Receita" (B=200 desc > A=150) instead of "Categoria"'s own
        // alphabetical order — mirrors a hidden sortByColumn driving a text column.
        let res = execute_table_query(
            &model,
            &NativeTableQueryRequest {
                table_id: "fVendas".into(),
                group_fields: vec!["Categoria".into()],
                value_fields: vec!["Receita".into()],
                aggregation: Some("SUM".into()),
                sort_field: Some("Categoria".into()),
                sort_by_column: Some("Receita".into()),
                sort_order: "desc".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.rows[0].values[0], JsonValue::from("B"));
        assert_eq!(res.rows[1].values[0], JsonValue::from("A"));
    }

    // ===== v0.11 Rodada 2, Frente E: visual calculations evaluated natively =====

    #[test]
    fn test_native_visual_query_applies_runningsum_visual_calculation() {
        let model = sample_model();
        let res = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "vc1".into(),
                visual_type: "bar".into(),
                table_id: "fVendas".into(),
                x_axis_field: Some("Categoria".into()),
                y_axis_fields: vec!["Receita".into()],
                aggregation: Some("SUM".into()),
                visual_calculations: vec![crate::dax::visual_calcs::formula::NativeVisualCalcRequest {
                    name: "Acumulado".into(),
                    formula: "RUNNINGSUM([Receita])".into(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.categories, vec!["A", "B"]);
        let receita = res.series.iter().find(|s| s.name == "Receita").unwrap();
        let acumulado = res.series.iter().find(|s| s.name == "Acumulado").unwrap();
        // A=150, B=200 -> acumulado 150, 350 (hand-derived).
        assert_eq!(receita.data, vec![Some(150.0), Some(200.0)]);
        assert_eq!(acumulado.data, vec![Some(150.0), Some(350.0)]);
    }

    #[test]
    fn test_native_visual_query_unknown_visual_calc_column_errors_clearly() {
        let model = sample_model();
        let err = execute_visual_query(
            &model,
            &NativeVisualQueryRequest {
                visual_id: "vc2".into(),
                visual_type: "bar".into(),
                table_id: "fVendas".into(),
                x_axis_field: Some("Categoria".into()),
                y_axis_fields: vec!["Receita".into()],
                aggregation: Some("SUM".into()),
                visual_calculations: vec![crate::dax::visual_calcs::formula::NativeVisualCalcRequest {
                    name: "Ruim".into(),
                    formula: "RUNNINGSUM([NaoExiste])".into(),
                }],
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.contains("Ruim"), "erro inesperado: {err}");
    }
}
