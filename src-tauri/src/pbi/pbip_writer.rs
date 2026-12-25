use crate::pbi::pbip::operator_to_comparison_kind;
use crate::pbi::pbir_preserve;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportColumnPayload {
    pub name: String,
    pub data_type: String,
    pub format_string: Option<String>,
    pub sort_by_column: Option<String>,
    pub is_hidden: Option<bool>,
    pub is_calculated: Option<bool>,
    pub expression: Option<String>,
    /// Fix (v0.14 lossless .pbip export): exact TMDL `dataType:` token
    /// (`int64`, `decimal`, …) when known — see `PbiColumnMeta::exact_data_type`.
    #[serde(default)]
    pub exact_data_type: Option<String>,
    #[serde(default)]
    pub lineage_tag: Option<String>,
    #[serde(default)]
    pub source_column: Option<String>,
    #[serde(default)]
    pub summarize_by: Option<String>,
    #[serde(default)]
    pub annotations: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportMeasurePayload {
    pub name: String,
    pub table_name: String,
    pub formula: String,
    pub format_string: Option<String>,
    pub display_folder: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub lineage_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFilterPayload {
    pub table: String,
    pub column: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportTablePayload {
    pub name: String,
    pub columns: Vec<ExportColumnPayload>,
    pub is_hidden: Option<bool>,
    #[serde(default)]
    pub m_script: Option<String>,
    /// True for a calculated table (TMDL `partition ... = calculated`):
    /// writes `calculated_expression` as the partition's DAX source instead
    /// of an `m`-mode partition. See `dax::calculated` / `pbi::tmdl` (import
    /// side) for the matching round-trip.
    #[serde(default)]
    pub is_calculated: Option<bool>,
    #[serde(default)]
    pub calculated_expression: Option<String>,
    /// v0.12 Frente A2: TMDL `calculationGroup` block, when this table is a
    /// calculation group dimension (round-trips with `pbi::tmdl::parse_table_tmdl`).
    #[serde(default)]
    pub calculation_group: Option<ExportCalcGroupPayload>,
    /// Fix (v0.14 lossless .pbip export): `lineageTag:` of the table.
    #[serde(default)]
    pub lineage_tag: Option<String>,
    /// Fix (v0.14 lossless .pbip export): original `<Nome>.tmdl` text, as
    /// imported (see `PbiTableMeta::raw_tmdl`). When present, the writer
    /// patches it in place instead of regenerating the file from scratch.
    #[serde(default)]
    pub raw_tmdl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportCalcItemPayload {
    pub name: String,
    pub expression: String,
    #[serde(default)]
    pub ordinal: i32,
    #[serde(default)]
    pub format_string_expression: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportCalcGroupPayload {
    #[serde(default)]
    pub precedence: i32,
    pub items: Vec<ExportCalcItemPayload>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRelationshipPayload {
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub cross_filter_direction: String,
    pub is_active: bool,
    /// Bug #2 (v0.12-D): a cardinalidade ("1:N", "N:1", "1:1", "N:N") não
    /// era enviada pelo frontend nem gravada no TMDL — o escritor sempre
    /// deixava o Power BI assumir o padrão (muitos-para-um), corrompendo
    /// em silêncio qualquer relacionamento "um-para-muitos"/"um-para-um"/
    /// "muitos-para-muitos" criado no app. `None`/ausente = "N:1"
    /// (compatível com payloads antigos, mesmo comportamento de antes).
    #[serde(default)]
    pub cardinality: Option<String>,
    /// Fix (v0.14 lossless .pbip export): `lineageTag:` of the relationship.
    #[serde(default)]
    pub lineage_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportVisualPayload {
    pub id: String,
    pub visual_type: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub table_id: String,
    pub x_axis_field: Option<String>,
    pub legend_field: Option<String>,
    pub y_axis_fields: Vec<String>,
    #[serde(default)]
    pub card_columns: Option<u32>,
    #[serde(default)]
    pub slicer_mode: Option<String>,
    #[serde(default)]
    pub text_content: Option<String>,
    #[serde(default)]
    pub action_type: Option<String>,
    #[serde(default)]
    pub action_target: Option<String>,
    #[serde(default)]
    pub show_title: Option<bool>,
    #[serde(default)]
    pub background_color: Option<String>,
    #[serde(default)]
    pub border_color: Option<String>,
    #[serde(default)]
    pub filters: Vec<ExportFilterPayload>,
    /// VetroBI `dataConfig.sortField` (column or measure name, optionally "Tabela.Coluna").
    #[serde(default)]
    pub sort_field: Option<String>,
    /// VetroBI `dataConfig.sortOrder` ("asc" | "desc").
    #[serde(default)]
    pub sort_order: Option<String>,
    /// v0.10 Frente H: formatação condicional (gradiente/regras/barras/ícones),
    /// gravada em `objects.values` do visual.json (ver `build_pbir_cond_format_objects`).
    #[serde(default)]
    pub cond_formats: Vec<ExportCondFormatPayload>,
    /// v0.10 Frente H (round-trip do segmentador, Bloco C da Frente de Segmentadores):
    /// modo 'between', gravado no self-filter (`objects.general.properties.filter`).
    #[serde(default)]
    pub slicer_between_start: Option<String>,
    #[serde(default)]
    pub slicer_between_end: Option<String>,
    /// Modo 'relative-date', gravado no mesmo self-filter como `DateSpan`.
    #[serde(default)]
    pub slicer_relative_anchor: Option<String>,
    #[serde(default)]
    pub slicer_relative_count: Option<f64>,
    #[serde(default)]
    pub slicer_relative_unit: Option<String>,
    #[serde(default)]
    pub slicer_relative_include_today: Option<bool>,
    /// Caixa de busca do segmentador (`objects.searchBox[0].properties.show`).
    #[serde(default)]
    pub slicer_show_search: Option<bool>,
    /// v0.10 Rodada 2 (seams H↔G): hierarquia de drill de um gráfico (níveis
    /// abaixo de `x_axis_field`), exportada como projeções extras em Category.
    #[serde(default)]
    pub drill_fields: Vec<String>,
    /// v0.10 Rodada 2 (seams H↔G): campos das linhas de uma matriz hierárquica
    /// (N níveis). O 1º espelha `x_axis_field` (não duplicado na exportação).
    #[serde(default)]
    pub matrix_row_fields: Vec<String>,
    /// v0.11 Rodada 2 (Frente I): campos das COLUNAS de uma matriz hierárquica
    /// (N níveis). O 1º espelha `legend_field` (não duplicado na exportação,
    /// igual a `matrix_row_fields`/`x_axis_field`); vazio = só a legenda (1 nível).
    #[serde(default)]
    pub matrix_column_fields: Vec<String>,
    // --- v0.12 Rodada 4 (Frente H): subtotal/total liga-desliga por nível ---
    #[serde(default)]
    pub matrix_row_subtotals_enabled: Option<bool>,
    #[serde(default)]
    pub matrix_column_subtotals_enabled: Option<bool>,
    /// Indexado como `matrix_row_fields`/`matrix_column_fields` (sem duplicar
    /// o 1º nível de novo — mesmo tamanho da lista completa de níveis).
    #[serde(default)]
    pub matrix_row_subtotals_per_level: Vec<bool>,
    #[serde(default)]
    pub matrix_column_subtotals_per_level: Vec<bool>,
    /// `'first' | 'last'` (TS) -> `"Top" | "Bottom"` no PBIR.
    #[serde(default)]
    pub matrix_row_subtotals_position: Option<String>,
    #[serde(default)]
    pub matrix_subtotal_label: Option<String>,
    #[serde(default)]
    pub matrix_row_totals: Option<bool>,
    #[serde(default)]
    pub matrix_column_totals: Option<bool>,
    /// Fix (v0.14 lossless .pbip export, item 3): original `visual.json`
    /// object, as imported. See `PbiVisualMeta::raw_json`.
    #[serde(default)]
    pub raw_json: Option<serde_json::Value>,
    /// v0.15: texto original do `visual.json` (`PbiVisualMeta::raw_text`).
    #[serde(default)]
    pub raw_text: Option<String>,
    /// v0.15: como este visual saiu da importação. Só o que difere daqui é
    /// reescrito sobre `raw_text`; sem diferença, o arquivo volta byte a byte.
    #[serde(default)]
    pub baseline: Option<Box<ExportVisualPayload>>,
    /// v0.15: `visualType` original de um visual `"unsupported"`.
    #[serde(default)]
    pub pbi_visual_type: Option<String>,
    /// v0.15: campos por papel de um visual `.pbix` não suportado.
    #[serde(default)]
    pub projections: Vec<crate::pbi::PbiRoleProjections>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportCondFormatStopPayload {
    pub kind: String,
    #[serde(default)]
    pub value: Option<f64>,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportCondFormatRulePayload {
    pub operator: String,
    pub value: f64,
    #[serde(default)]
    pub value2: Option<f64>,
    #[serde(default)]
    pub color: String,
}

/// Espelha `ConditionalFormat` de `src/types/bi.ts`, achatado para o que o
/// PBIR consegue representar: `icons: { set, rules }` entra como
/// `iconSet` + `rules`, `dataBar: { positiveColor, negativeColor }` entra
/// como `dataBarPositive`/`dataBarNegative`. `basedOn` (cor calculada a
/// partir de outro campo) e regras com operador `"between"` não têm
/// representação direta em `Conditional.Cases` do PBIR (um único
/// `ComparisonKind`) — são ignorados na exportação com um aviso no
/// relatório da Frente H, não travam o resto da gravação.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportCondFormatPayload {
    pub id: String,
    pub target: String,
    pub apply_to: String,
    pub mode: String,
    #[serde(default)]
    pub apply_to_totals: Option<bool>,
    #[serde(default)]
    pub rules: Vec<ExportCondFormatRulePayload>,
    #[serde(default)]
    pub gradient_min: Option<ExportCondFormatStopPayload>,
    #[serde(default)]
    pub gradient_mid: Option<ExportCondFormatStopPayload>,
    #[serde(default)]
    pub gradient_max: Option<ExportCondFormatStopPayload>,
    #[serde(default)]
    pub data_bar_positive: Option<String>,
    #[serde(default)]
    pub data_bar_negative: Option<String>,
    #[serde(default)]
    pub icon_set: Option<String>,
}

/// Indicador (bookmark) no formato esperado pelo PBIR
/// (`definition/bookmarks/<name>.bookmark.json` + `bookmarks.json`).
/// Espelha só a interface `Bookmark` do contrato (V010.md, bloco E) — não
/// depende do código da Frente E (`feat/v0.10-bookmarks`), que está em
/// andamento em paralelo.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportBookmarkPayload {
    pub id: String,
    pub name: String,
    pub active_page_id: String,
    #[serde(default)]
    pub filters: Vec<ExportFilterPayload>,
    #[serde(default)]
    pub order: Option<i64>,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub capture_data: Option<bool>,
    #[serde(default)]
    pub capture_display: Option<bool>,
    #[serde(default)]
    pub capture_current_page: Option<bool>,
    /// Visuais afetados; vazio/ausente = `'all'` (todos).
    #[serde(default)]
    pub scope: Vec<String>,
    /// `visualState`/`slicerSelections` do contrato: passados como JSON cru
    /// para dentro de `explorationState.objects.merge.vetroBiState` (não é
    /// um objeto nativo do PBIR — ver `write_bookmarks`), porque mapear cada
    /// um para o `objects`/`filters` real de cada visual exigiria conhecer o
    /// tipo de cada visual-alvo; a VetroBI relê essa extensão (e `prismBiState`
    /// legado) no próprio round-trip, mas o Power BI Desktop ignoraria esse bloco.
    #[serde(default)]
    pub visual_state: Option<serde_json::Value>,
    #[serde(default)]
    pub slicer_selections: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPagePayload {
    pub id: String,
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub visuals: Vec<ExportVisualPayload>,
    #[serde(default)]
    pub filters: Vec<ExportFilterPayload>,
    /// Fix (v0.14 lossless .pbip export, item 3): original `page.json`
    /// object. See `PbiVisualMeta::raw_json`.
    #[serde(default)]
    pub raw_json: Option<serde_json::Value>,
    /// v0.15: texto original do `page.json` e a página como foi importada.
    #[serde(default)]
    pub raw_text: Option<String>,
    #[serde(default)]
    pub baseline: Option<Box<ExportPagePayload>>,
    /// v0.15: ids dos visuais que vieram da importação. Um id daqui que não
    /// está mais em `visuals` foi excluído pelo usuário.
    #[serde(default)]
    pub imported_visual_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExportPbipPayload {
    pub project_name: String,
    pub tables: Vec<ExportTablePayload>,
    pub relationships: Vec<ExportRelationshipPayload>,
    pub measures: Vec<ExportMeasurePayload>,
    pub pages: Vec<ExportPagePayload>,
    #[serde(default)]
    pub theme_name: Option<String>,
    #[serde(default)]
    pub theme_palette: Option<Vec<String>>,
    /// v0.10 Frente H: indicadores (Bookmarks), gravados em
    /// `definition/bookmarks/*.bookmark.json` + `bookmarks.json`.
    #[serde(default)]
    pub bookmarks: Vec<ExportBookmarkPayload>,
    /// v0.12 Frente A2 (RLS): `definition/roles/*.tmdl` (standard TMDL).
    #[serde(default)]
    pub roles: Vec<ExportRolePayload>,
    /// v0.13 Frente B: UDF library, round-trip with `definition/functions.tmdl`.
    #[serde(default)]
    pub functions: Vec<ExportFunctionPayload>,
    /// Fix (v0.14 lossless .pbip export): see `PbiProjectSummary::model_tmdl_raw`.
    #[serde(default)]
    pub model_tmdl_raw: Option<String>,
    /// Fix (v0.14 lossless .pbip export): see `PbiProjectSummary::relationships_tmdl_raw`.
    #[serde(default)]
    pub relationships_tmdl_raw: Option<String>,
    /// Fix (v0.14 lossless .pbip export, item 1): see `PbiProjectSummary::database_tmdl_raw`/`expressions_tmdl_raw`/`cultures_raw`.
    #[serde(default)]
    pub database_tmdl_raw: Option<String>,
    #[serde(default)]
    pub expressions_tmdl_raw: Option<String>,
    #[serde(default)]
    pub cultures_raw: Vec<(String, String)>,
    /// Fix (v0.14 lossless .pbip export, item 1): see `PbiProjectSummary::hidden_tables_raw`.
    #[serde(default)]
    pub hidden_tables_raw: Vec<(String, String)>,
    /// v0.15: o `.pbip` de origem. Exportando para OUTRA pasta, a pasta
    /// `.Report` de lá é a base (imagens, visuais personalizados, `report.json`,
    /// grupos de visuais e o que mais o VetroBI não modela).
    #[serde(default)]
    pub source_pbip_path: Option<String>,
}

/// v0.13 Frente B: one UDF library entry for `.pbip` export
/// (`definition/functions.tmdl`). `params`/`body` are the same raw text the
/// sync payload carries (`dax::DaxUdfInput`) — written verbatim, parsed
/// back the same way on import (`tmdl::parse_functions_tmdl`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFunctionPayload {
    pub name: String,
    pub params: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRoleTablePermissionPayload {
    pub table: String,
    pub filter_expression: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRolePayload {
    pub name: String,
    #[serde(default)]
    pub model_permission: String,
    pub table_permissions: Vec<ExportRoleTablePermissionPayload>,
}

/// Fix (v0.14 lossless .pbip export, item 3): navigates `original` through
/// `path` (e.g. `&["visual", "objects"]`) and returns a CLONE of whatever
/// object sits there, or an empty map. Used as the merge base for PBIR
/// JSON so unknown properties Power BI Desktop wrote (and VetroBI never
/// parsed into its own structs) survive a round-trip untouched.
fn json_object_at(original: Option<&serde_json::Value>, path: &[&str]) -> serde_json::Map<String, serde_json::Value> {
    let mut cur = original;
    for p in path {
        cur = cur.and_then(|v| v.get(p));
    }
    cur.and_then(|v| v.as_object()).cloned().unwrap_or_default()
}

pub fn save_pbip_project(target_dir: &Path, payload: &ExportPbipPayload) -> Result<String, String> {
    let safe_project = sanitize_fs_name(&payload.project_name);
    let root = target_dir;
    fs::create_dir_all(root).map_err(|e| format!("Falha ao criar pasta '{}': {}", root.display(), e))?;

    let report_folder_name = format!("{}.Report", safe_project);
    let model_folder_name = format!("{}.SemanticModel", safe_project);

    // 1. Write <Project>.pbip
    let pbip_path = root.join(format!("{}.pbip", safe_project));
    let pbip_json = json!({
        "$schema": "https://developer.microsoft.com/json-schemas/fabric/pbip/pbipProperties/1.0.0/schema.json",
        "version": "1.0",
        "artifacts": [
            { "report": { "path": report_folder_name } },
            { "semanticModel": { "path": model_folder_name } }
        ],
        "settings": { "enableAutoRecovery": true }
    });
    // v0.15: um `.pbip` que já existe tem as configurações do usuário.
    if !pbip_path.is_file() {
        fs::write(&pbip_path, serde_json::to_string_pretty(&pbip_json).unwrap())
            .map_err(|e| format!("Erro ao gravar .pbip: {}", e))?;
    }

    // 2. Write SemanticModel (TMDL)
    let sem_dir = root.join(&model_folder_name);
    let def_dir = sem_dir.join("definition");
    let tables_dir = def_dir.join("tables");
    fs::create_dir_all(&tables_dir).map_err(|e| format!("Erro ao criar pasta tables: {}", e))?;
    if let Some(src) = payload.source_pbip_path.as_deref() {
        pbir_preserve::copy_source_model(Path::new(src), &sem_dir)?;
    }

    if !sem_dir.join("definition.pbism").is_file() {
        fs::write(
            sem_dir.join("definition.pbism"),
            serde_json::to_string_pretty(&json!({ "version": "4.0" })).unwrap(),
        )
        .map_err(|e| format!("Erro ao gravar definition.pbism: {}", e))?;
    }

    // Fix (v0.14 lossless .pbip export): keep model.tmdl verbatim when we
    // have it (it used to be regenerated as a near-empty 2-line file,
    // dropping culture/version/annotations — see `tmdl_patch` module docs).
    // Item 2: when the payload itself carries no `modelTmdlRaw` (a
    // project imported before this fix), fall back to whatever is
    // ALREADY on disk at the export target — the first export after
    // upgrading still has to preserve it, not just the second one.
    let model_file = def_dir.join("model.tmdl");
    let model_text = payload
        .model_tmdl_raw
        .clone()
        .or_else(|| fs::read_to_string(&model_file).ok())
        .unwrap_or_else(|| "model Model\n\tculture: pt-BR\n\tdefaultPowerBIDataSourceVersion: powerBI_V3\n".to_string());
    fs::write(&model_file, model_text).map_err(|e| format!("Erro ao gravar model.tmdl: {}", e))?;

    // Fix (v0.14 lossless .pbip export, item 1): database.tmdl/expressions.tmdl/
    // cultures/*.tmdl were never written AT ALL before this fix — they just
    // vanished from the exported project. Same on-disk fallback as model.tmdl.
    let database_file = def_dir.join("database.tmdl");
    let database_text = payload.database_tmdl_raw.clone().or_else(|| fs::read_to_string(&database_file).ok());
    if let Some(text) = database_text {
        fs::write(&database_file, text).map_err(|e| format!("Erro ao gravar database.tmdl: {}", e))?;
    }
    let expressions_file = def_dir.join("expressions.tmdl");
    let expressions_text = payload.expressions_tmdl_raw.clone().or_else(|| fs::read_to_string(&expressions_file).ok());
    if let Some(text) = expressions_text {
        fs::write(&expressions_file, text).map_err(|e| format!("Erro ao gravar expressions.tmdl: {}", e))?;
    }
    let cultures_dir = def_dir.join("cultures");
    if !payload.cultures_raw.is_empty() {
        fs::create_dir_all(&cultures_dir).map_err(|e| format!("Erro ao criar pasta cultures: {}", e))?;
        for (name, content) in &payload.cultures_raw {
            fs::write(cultures_dir.join(name), content).map_err(|e| format!("Erro ao gravar '{}': {}", name, e))?;
        }
    }
    // Payload with no cultures (pre-fix project, nothing imported) leaves
    // whatever is already on disk at `cultures_dir` untouched.

    for tbl in &payload.tables {
        // Fix (v0.14 lossless .pbip export): patch the original TMDL text
        // in place when we have it, instead of regenerating from scratch
        // (see `tmdl_patch` module docs for why and what this fixes).
        // Item 2: when the payload has no `rawTmdl` (project imported
        // before this fix), fall back to the file ALREADY on disk at the
        // export target, if any — so the FIRST export after upgrading
        // still preserves sourceColumn/lineageTag/etc., not just the
        // second one (which would then have `rawTmdl` from re-opening).
        let tfile = tables_dir.join(format!("{}.tmdl", sanitize_fs_name(&tbl.name)));
        let raw_candidate = tbl
            .raw_tmdl
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| fs::read_to_string(&tfile).ok());
        if let Some(raw) = raw_candidate {
            let table_measures: Vec<ExportMeasurePayload> = payload
                .measures
                .iter()
                .filter(|m| m.table_name.eq_ignore_ascii_case(&tbl.name))
                .cloned()
                .collect();
            if let Some(text) = crate::pbi::tmdl_patch::render_table_patched(tbl, &table_measures, &raw) {
                fs::write(&tfile, text).map_err(|e| format!("Erro ao gravar '{}': {}", tfile.display(), e))?;
                continue;
            }
        }

        let mut tmdl = String::new();
        tmdl.push_str(&format!("table {}\n", quote_tmdl_ident(&tbl.name)));
        if tbl.is_hidden.unwrap_or(false) {
            tmdl.push_str("\tisHidden\n");
        }
        // v0.12 Frente A2: TMDL `calculationGroup` block (grupo de cálculo),
        // round-trips with `pbi::tmdl::parse_table_tmdl`'s `calculationGroup`
        // parsing.
        if let Some(cg) = &tbl.calculation_group {
            tmdl.push_str("\tcalculationGroup\n");
            tmdl.push_str(&format!("\t\tprecedence: {}\n", cg.precedence));
            tmdl.push('\n');
        }
        tmdl.push('\n');

        // Measures belonging to this table
        for m in payload
            .measures
            .iter()
            .filter(|m| m.table_name.eq_ignore_ascii_case(&tbl.name))
        {
            tmdl.push_str(&format!("\tmeasure {} =\n\t\t\t```\n", quote_tmdl_ident(&m.name)));
            for line in m.formula.lines() {
                tmdl.push_str(&format!("\t\t\t{}\n", line));
            }
            tmdl.push_str("\t\t\t```\n");
            if let Some(fs_str) = &m.format_string {
                tmdl.push_str(&format!("\t\tformatString: {}\n", fs_str));
            }
            if let Some(df) = &m.display_folder {
                tmdl.push_str(&format!("\t\tdisplayFolder: {}\n", df));
            }
            tmdl.push('\n');
        }

        // v0.12 Frente A2: calculation items belonging to this calc group table.
        if let Some(cg) = &tbl.calculation_group {
            let mut items: Vec<&ExportCalcItemPayload> = cg.items.iter().collect();
            items.sort_by_key(|it| it.ordinal);
            for it in items {
                tmdl.push_str(&format!("\tcalculationItem {} =\n\t\t\t```\n", quote_tmdl_ident(&it.name)));
                for line in it.expression.lines() {
                    tmdl.push_str(&format!("\t\t\t{}\n", line));
                }
                tmdl.push_str("\t\t\t```\n");
                tmdl.push_str(&format!("\t\tordinal: {}\n", it.ordinal));
                if let Some(fsd) = &it.format_string_expression {
                    tmdl.push_str("\t\tformatStringDefinition =\n\t\t\t\t```\n");
                    for line in fsd.lines() {
                        tmdl.push_str(&format!("\t\t\t\t{}\n", line));
                    }
                    tmdl.push_str("\t\t\t\t```\n");
                }
                tmdl.push('\n');
            }
        }

        // Columns
        for col in &tbl.columns {
            if col.is_calculated.unwrap_or(false) {
                if let Some(expr) = &col.expression {
                    tmdl.push_str(&format!("\tcolumn {} = {}\n", quote_tmdl_ident(&col.name), expr));
                } else {
                    tmdl.push_str(&format!("\tcolumn {}\n", quote_tmdl_ident(&col.name)));
                }
            } else {
                tmdl.push_str(&format!("\tcolumn {}\n", quote_tmdl_ident(&col.name)));
            }
            tmdl.push_str(&format!("\t\tdataType: {}\n", map_bi_type_to_tmdl(&col.data_type)));
            if let Some(fs_str) = &col.format_string {
                tmdl.push_str(&format!("\t\tformatString: {}\n", fs_str));
            }
            if let Some(sbc) = &col.sort_by_column {
                tmdl.push_str(&format!("\t\tsortByColumn: {}\n", quote_tmdl_ident(sbc)));
            }
            if col.is_hidden.unwrap_or(false) {
                tmdl.push_str("\t\tisHidden\n");
            }
            tmdl.push('\n');
        }

        if tbl.is_calculated.unwrap_or(false) {
            // TMDL calculated partition (round-trips with `pbi::tmdl::parse_table_tmdl`,
            // which sets `is_calculated_table = true` on `source_type.eq_ignore_ascii_case("calculated")`).
            let expr = tbl.calculated_expression.as_deref().unwrap_or("");
            tmdl.push_str(&format!("\tpartition {} = calculated\n\t\tmode: import\n\t\tsource =\n", quote_tmdl_ident(&tbl.name)));
            tmdl.push_str("\t\t\t```\n");
            for line in expr.lines() {
                tmdl.push_str(&format!("\t\t\t{}\n", line));
            }
            tmdl.push_str("\t\t\t```\n");
            tmdl.push('\n');
        } else if let Some(m_code) = tbl.m_script.as_deref().filter(|s| !s.trim().is_empty()) {
            tmdl.push_str(&format!("\tpartition {} = m\n\t\tmode: import\n\t\tsource =\n", quote_tmdl_ident(&tbl.name)));
            for line in m_code.lines() {
                tmdl.push_str(&format!("\t\t\t\t{}\n", line));
            }
            tmdl.push('\n');
        }

        let tfile = tables_dir.join(format!("{}.tmdl", sanitize_fs_name(&tbl.name)));
        fs::write(&tfile, tmdl).map_err(|e| format!("Erro ao gravar '{}': {}", tfile.display(), e))?;
    }

    // Fix (v0.14 lossless .pbip export, item 1): Power BI's own hidden
    // auto-date tables (`DateTableTemplate_*`/`LocalDateTable_*`) never
    // appear in `payload.tables` (VetroBI's model doesn't show them), so
    // without this they'd simply vanish from the exported project —
    // written back verbatim here (see `PbiProjectSummary::hidden_tables_raw`).
    for (file_name, content) in &payload.hidden_tables_raw {
        let hfile = tables_dir.join(file_name);
        fs::write(&hfile, content).map_err(|e| format!("Erro ao gravar '{}': {}", hfile.display(), e))?;
    }

    // v0.12 Frente A2 (RLS): `definition/roles/<Nome>.tmdl` (standard TMDL,
    // round-trips with `pbi::tmdl::parse_role_tmdl`).
    if !payload.roles.is_empty() {
        let roles_dir = def_dir.join("roles");
        fs::create_dir_all(&roles_dir).map_err(|e| format!("Erro ao criar pasta roles: {}", e))?;
        for role in &payload.roles {
            let mut role_tmdl = String::new();
            role_tmdl.push_str(&format!("role {}\n", quote_tmdl_ident(&role.name)));
            let perm = if role.model_permission.is_empty() { "read" } else { &role.model_permission };
            role_tmdl.push_str(&format!("\tmodelPermission: {}\n", perm));
            role_tmdl.push('\n');
            for p in &role.table_permissions {
                role_tmdl.push_str(&format!(
                    "\ttablePermission {} = {}\n",
                    quote_tmdl_ident(&p.table),
                    p.filter_expression
                ));
            }
            let rfile = roles_dir.join(format!("{}.tmdl", sanitize_fs_name(&role.name)));
            fs::write(&rfile, role_tmdl).map_err(|e| format!("Erro ao gravar '{}': {}", rfile.display(), e))?;
        }
    }

    // v0.13 Frente B: UDF library (`definition/functions.tmdl`).
    if !payload.functions.is_empty() {
        let mut fn_tmdl = String::new();
        for f in &payload.functions {
            fn_tmdl.push_str(&format!(
                "function {} = ({}) =>\n",
                quote_tmdl_ident(&f.name),
                f.params.trim().trim_start_matches('(').trim_end_matches(')')
            ));
            for line in f.body.lines() {
                fn_tmdl.push('\t');
                fn_tmdl.push_str(line);
                fn_tmdl.push('\n');
            }
            fn_tmdl.push('\n');
        }
        fs::write(def_dir.join("functions.tmdl"), fn_tmdl)
            .map_err(|e| format!("Erro ao gravar functions.tmdl: {}", e))?;
    }

    // Relationships
    if !payload.relationships.is_empty() {
        // Fix (v0.14 lossless .pbip export): patch relationships.tmdl in
        // place so editing ONE relationship doesn't rewrite every
        // relationship's lineageTag. Item 2: fall back to the file
        // already on disk when the payload carries no raw text (project
        // imported before this fix, exporting on top of an existing
        // .pbip folder).
        let rels_file = def_dir.join("relationships.tmdl");
        let rels_raw = payload
            .relationships_tmdl_raw
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| fs::read_to_string(&rels_file).ok());
        let patched = rels_raw
            .as_deref()
            .and_then(|raw| crate::pbi::tmdl_patch::render_relationships_patched(&payload.relationships, raw));
        let rel_tmdl = if let Some(text) = patched {
            text
        } else {
            let mut rel_tmdl = String::new();
        for (idx, rel) in payload.relationships.iter().enumerate() {
            rel_tmdl.push_str(&format!("relationship rel_{}\n", idx + 1));
            rel_tmdl.push_str(&format!(
                "\tfromColumn: {}.{}\n",
                quote_tmdl_ident(&rel.from_table),
                quote_tmdl_ident(&rel.from_column)
            ));
            rel_tmdl.push_str(&format!(
                "\ttoColumn: {}.{}\n",
                quote_tmdl_ident(&rel.to_table),
                quote_tmdl_ident(&rel.to_column)
            ));
            // Bug #2 (v0.12-D): cardinalidade real do relacionamento.
            // "N:1" é o default do TMDL (não precisa de linha extra); os
            // outros três precisam de `fromCardinality`/`toCardinality`
            // explícitos, senão o Power BI assume muitos-para-um mesmo
            // quando o usuário criou um-para-muitos, um-para-um ou
            // muitos-para-muitos no VetroBI.
            match rel.cardinality.as_deref().unwrap_or("N:1") {
                "1:N" => {
                    rel_tmdl.push_str("\tfromCardinality: one\n");
                    rel_tmdl.push_str("\ttoCardinality: many\n");
                }
                "1:1" => {
                    rel_tmdl.push_str("\tfromCardinality: one\n");
                    rel_tmdl.push_str("\ttoCardinality: one\n");
                }
                "N:N" => {
                    rel_tmdl.push_str("\tfromCardinality: many\n");
                    rel_tmdl.push_str("\ttoCardinality: many\n");
                }
                _ => {
                    // "N:1" (default do TMDL: fromCardinality=many, toCardinality=one).
                }
            }
            if rel.cross_filter_direction.eq_ignore_ascii_case("both") {
                rel_tmdl.push_str("\tcrossFilteringBehavior: bothDirections\n");
            }
            if !rel.is_active {
                rel_tmdl.push_str("\tisActive: false\n");
            }
            rel_tmdl.push('\n');
        }
            rel_tmdl
        };
        fs::write(def_dir.join("relationships.tmdl"), rel_tmdl)
            .map_err(|e| format!("Erro ao gravar relationships.tmdl: {}", e))?;
    }

    // 3. Write Report (PBIR)
    let rep_dir = root.join(&report_folder_name);
    let rep_def_dir = rep_dir.join("definition");
    let pages_dir = rep_def_dir.join("pages");
    if let Some(src) = payload.source_pbip_path.as_deref() {
        pbir_preserve::copy_source_report(Path::new(src), &rep_dir, payload)?;
    }
    fs::create_dir_all(&pages_dir).map_err(|e| format!("Erro ao criar pasta pages: {}", e))?;

    pbir_preserve::write_definition_pbir(&rep_dir, &model_folder_name)?;

    // v0.15: `report.json` guarda visuais personalizados, recursos (imagens),
    // filtros e configurações do relatório. Se já existe, não é nosso.
    let report_file = rep_def_dir.join("report.json");
    if let Some(palette) = payload.theme_palette.as_ref().filter(|p| !p.is_empty() && !report_file.is_file()) {
        let res_dir = rep_dir.join("StaticResources").join("RegisteredResources");
        fs::create_dir_all(&res_dir).map_err(|e| format!("Erro ao criar StaticResources: {}", e))?;
        let theme_json = json!({
            "name": payload.theme_name.clone().unwrap_or_else(|| "VetroTheme".to_string()),
            "dataColors": palette,
        });
        fs::write(
            res_dir.join("VetroTheme.json"),
            serde_json::to_string_pretty(&theme_json).unwrap(),
        )
        .map_err(|e| format!("Erro ao gravar VetroTheme.json: {}", e))?;

        let report_json = json!({
            "themeCollection": {
                "customTheme": {
                    "name": "VetroTheme.json",
                    "type": "RegisteredResources"
                }
            }
        });
        fs::write(&report_file, serde_json::to_string_pretty(&report_json).unwrap())
            .map_err(|e| format!("Erro ao gravar report.json: {}", e))?;
    }

    let page_ids: Vec<String> = payload
        .pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let fallback = format!("page_{}", i + 1);
            sanitize_fs_name(if p.id.is_empty() { &fallback } else { &p.id })
        })
        .collect();

    pbir_preserve::write_pages_json(&pages_dir, &page_ids)?;

    let page_folders = pbir_preserve::folders_by_name(&pages_dir, "page.json");
    for (p_idx, page) in payload.pages.iter().enumerate() {
        let pid = &page_ids[p_idx];
        let pdir = pbir_preserve::folder_for(&pages_dir, &page_folders, &page.id, pid);
        let vdir_root = pdir.join("visuals");
        fs::create_dir_all(&vdir_root).map_err(|e| format!("Erro ao criar visuals dir: {}", e))?;

        pbir_preserve::write_page_json(&pdir.join("page.json"), page, pid)?;

        let visual_folders = pbir_preserve::folders_by_name(&vdir_root, "visual.json");
        for id in &page.imported_visual_ids {
            if !page.visuals.iter().any(|v| v.id == *id) {
                if let Some(dir) = visual_folders.get(id) {
                    fs::remove_dir_all(dir).map_err(|e| format!("Erro ao excluir visual '{}': {}", id, e))?;
                }
            }
        }

        for (v_idx, vis) in page.visuals.iter().enumerate() {
            let fallback_vid = format!("vis_{}", v_idx + 1);
            // Um visual importado mantém o `name` original.
            let vid = if vis.raw_text.is_some() {
                vis.id.clone()
            } else {
                sanitize_fs_name(if vis.id.is_empty() { &fallback_vid } else { &vis.id })
            };
            let safe = sanitize_fs_name(&vid);
            let vdir = pbir_preserve::folder_for(&vdir_root, &visual_folders, &vid, &safe);
            fs::create_dir_all(&vdir).map_err(|e| format!("Erro ao criar visual dir: {}", e))?;
            pbir_preserve::write_visual_json(&vdir.join("visual.json"), vis, payload, &vid)?;
        }
    }

    write_bookmarks(&rep_def_dir, &payload.bookmarks)?;

    Ok(pbip_path.to_string_lossy().to_string())
}

pub(crate) fn build_filter_config(filters: &[ExportFilterPayload]) -> serde_json::Value {
    let filter_items: Vec<serde_json::Value> = filters
        .iter()
        .map(|f| {
            let escaped_vals: Vec<serde_json::Value> = f
                .values
                .iter()
                .map(|v| {
                    let esc = v.replace('\'', "''");
                    json!([{ "Literal": { "Value": format!("'{}'", esc) } }])
                })
                .collect();
            json!({
                "field": {
                    "Column": {
                        "Expression": { "SourceRef": { "Entity": f.table } },
                        "Property": f.column
                    }
                },
                "type": "Categorical",
                "filter": {
                    "Where": [{
                        "Condition": {
                            "In": {
                                "Values": escaped_vals
                            }
                        }
                    }]
                }
            })
        })
        .collect();
    json!({ "filters": filter_items })
}

pub(crate) fn quote_tmdl_ident(name: &str) -> String {
    if name.chars().all(|c| c.is_alphanumeric() || c == '_') && !name.is_empty() {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn sanitize_fs_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let t = cleaned.trim();
    if t.is_empty() { "VetroProject".to_string() } else { t.to_string() }
}

pub(crate) fn map_bi_type_to_tmdl(dt: &str) -> &'static str {
    match dt.to_lowercase().as_str() {
        "number" => "double",
        "currency" => "decimal",
        "percentage" => "double",
        "boolean" => "boolean",
        "date" => "dateTime",
        _ => "string",
    }
}

/// Maps VetroBI `sortField`/`sortOrder` to PBIR `query.sortDefinition`
/// (`{ sort: [{ field: { Column|Measure: {...} }, direction }], isDefaultSort }`).
/// A slicer (or any visual) with only `sortOrder` sorts by its category field.
/// O `visual.json` que o VetroBI gera para `vis`, sobre `merge_base` (o
/// original, quando há só ele como base).
pub(crate) fn build_visual_json(
    vis: &ExportVisualPayload,
    payload: &ExportPbipPayload,
    vid: &str,
    merge_base: Option<&serde_json::Value>,
) -> serde_json::Value {
            let pbi_vtype = if vis.visual_type == "slicer"
                && vis.slicer_mode.as_deref() == Some("tiles")
            {
                "advancedSlicerVisual".to_string()
            } else if vis.visual_type == "unsupported" {
                vis.pbi_visual_type.clone().unwrap_or_default()
            } else {
                map_vetro_to_pbi_visual_type(&vis.visual_type).map(str::to_string).unwrap_or_default()
            };
            let mut query_state = serde_json::Map::new();
            for role in &vis.projections {
                let projections: Vec<_> = role.query_refs.iter().map(|q| pbir_preserve::projection(q, &payload.measures)).collect();
                query_state.insert(role.role.clone(), json!({ "projections": projections }));
            }

            if let Some(cat) = &vis.x_axis_field {
                let qref = if cat.contains('.') {
                    cat.clone()
                } else {
                    format!("{}.{}", vis.table_id, cat)
                };
                let role = if vis.visual_type == "matrix" {
                    "Rows"
                } else if vis.visual_type == "slicer" {
                    "Values"
                } else {
                    "Category"
                };
                // v0.10 Rodada 2 (seams H↔G): a hierarquia completa (drillFields do
                // gráfico, ou matrixRowFields[1..] da matriz) vira projeções extras na
                // MESMA role — exatamente o formato que a importação da G lê de volta
                // (`drill_fields`/`matrixRowFields`, pbip.rs linhas ~372-380).
                let extra_fields: &[String] = if vis.visual_type == "matrix" {
                    if vis.matrix_row_fields.len() > 1 {
                        &vis.matrix_row_fields[1..]
                    } else {
                        &[]
                    }
                } else if role == "Category" {
                    &vis.drill_fields
                } else {
                    &[]
                };
                let mut projections = vec![pbir_preserve::projection(&qref, &payload.measures)];
                for f in extra_fields {
                    let fqref = if f.contains('.') {
                        f.clone()
                    } else {
                        format!("{}.{}", vis.table_id, f)
                    };
                    projections.push(pbir_preserve::projection(&fqref, &payload.measures));
                }
                query_state.insert(role.to_string(), json!({ "projections": projections }));
            }

            if let Some(leg) = &vis.legend_field {
                let qref = if leg.contains('.') {
                    leg.clone()
                } else {
                    format!("{}.{}", vis.table_id, leg)
                };
                let role = if vis.visual_type == "matrix" { "Columns" } else { "Series" };
                // v0.11 Rodada 2 (Frente I): paridade com o bloco de `Rows` acima —
                // `matrix_column_fields[1..]` (o 1º espelha `legend_field`) vira
                // projeções extras na MESMA role "Columns".
                let mut projections = vec![pbir_preserve::projection(&qref, &payload.measures)];
                if vis.visual_type == "matrix" {
                    for f in vis.matrix_column_fields.iter().skip(1) {
                        let fqref = if f.contains('.') { f.clone() } else { format!("{}.{}", vis.table_id, f) };
                        projections.push(pbir_preserve::projection(&fqref, &payload.measures));
                    }
                }
                query_state.insert(role.to_string(), json!({ "projections": projections }));
            }

            if !vis.y_axis_fields.is_empty() {
                let projs: Vec<_> = vis
                    .y_axis_fields
                    .iter()
                    .map(|f| {
                        let measure_tbl = payload
                            .measures
                            .iter()
                            .find(|m| m.name.eq_ignore_ascii_case(f))
                            .map(|m| m.table_name.as_str())
                            .unwrap_or(&vis.table_id);
                        pbir_preserve::projection(&format!("{}.{}", measure_tbl, f), &payload.measures)
                    })
                    .collect();
                let role = if vis.visual_type == "card" || vis.visual_type == "multi-card" {
                    "Data"
                } else if vis.visual_type == "matrix" || vis.visual_type == "table" {
                    "Values"
                } else {
                    "Y"
                };
                query_state.insert(role.to_string(), json!({ "projections": projs }));
            }

            let mut visual_inner = json_object_at(merge_base, &["visual"]);
            visual_inner.insert("visualType".into(), json!(pbi_vtype));
            if !query_state.is_empty() {
                let mut query_obj = serde_json::Map::new();
                query_obj.insert("queryState".into(), serde_json::Value::Object(query_state));
                if let Some(sort_def) = build_sort_definition(vis, &payload.measures) {
                    query_obj.insert("sortDefinition".into(), sort_def);
                }
                visual_inner.insert("query".into(), serde_json::Value::Object(query_obj));
            }

            let mut objects_map = json_object_at(merge_base, &["visual", "objects"]);
            if let Some(cc) = vis.card_columns.filter(|&c| c > 0) {
                objects_map.insert(
                    "layout".into(),
                    json!([{
                        "properties": {
                            "columnCount": { "expr": { "Literal": { "Value": format!("{}L", cc) } } }
                        }
                    }]),
                );
            }
            if vis.visual_type == "textbox" {
                let txt = vis.text_content.as_deref().unwrap_or(&vis.title);
                objects_map.insert(
                    "general".into(),
                    json!([{
                        "properties": {
                            "paragraphs": [{ "textRuns": [{ "value": txt }] }]
                        }
                    }]),
                );
            }
            if vis.visual_type == "slicer" {
                if let Some(general) = build_pbir_slicer_self_filter(vis, &payload.tables) {
                    objects_map.insert("general".into(), general);
                }
                if let Some(show_search) = vis.slicer_show_search {
                    objects_map.insert(
                        "searchBox".into(),
                        json!([{
                            "properties": {
                                "show": { "expr": { "Literal": { "Value": if show_search { "true" } else { "false" } } } }
                            }
                        }]),
                    );
                }
            }
            if !vis.cond_formats.is_empty() {
                if let Some(values_card) = build_pbir_cond_format_objects(&vis.cond_formats) {
                    objects_map.insert("values".into(), values_card);
                }
            }
            // v0.12 Rodada 4 (Frente H): subtotal/total liga-desliga por nível na matriz.
            if vis.visual_type == "matrix" {
                if let Some(subtotals) = build_pbir_matrix_subtotal_objects(vis) {
                    objects_map.insert("subTotals".into(), subtotals);
                }
                if let Some(totals) = build_pbir_matrix_total_objects(vis) {
                    objects_map.insert("total".into(), totals);
                }
            }
            if !objects_map.is_empty() {
                visual_inner.insert("objects".into(), serde_json::Value::Object(objects_map));
            }

            let mut container_objects = json_object_at(merge_base, &["visual", "visualContainerObjects"]);
            if !vis.title.trim().is_empty() {
                let escaped_title = vis.title.replace('\'', "''");
                container_objects.insert(
                    "title".into(),
                    json!([{
                        "properties": {
                            "show": { "expr": { "Literal": { "Value": if vis.show_title.unwrap_or(true) { "true" } else { "false" } } } },
                            "text": { "expr": { "Literal": { "Value": format!("'{}'", escaped_title) } } }
                        }
                    }]),
                );
            }
            if let Some(ref bg) = vis.background_color {
                container_objects.insert(
                    "background".into(),
                    json!([{
                        "properties": {
                            "show": { "expr": { "Literal": { "Value": "true" } } },
                            "color": { "solid": { "color": { "expr": { "Literal": { "Value": format!("'{}'", bg) } } } } }
                        }
                    }]),
                );
            }
            if let Some(ref border) = vis.border_color {
                container_objects.insert(
                    "border".into(),
                    json!([{
                        "properties": {
                            "show": { "expr": { "Literal": { "Value": "true" } } },
                            "color": { "solid": { "color": { "expr": { "Literal": { "Value": format!("'{}'", border) } } } } }
                        }
                    }]),
                );
            }
            if vis.visual_type == "action-button" {
                let act_lit = if vis.action_type.as_deref() == Some("page-navigation") {
                    "'PageNavigation'"
                } else {
                    "'Back'"
                };
                let mut link_props = serde_json::Map::new();
                link_props.insert("type".into(), json!({ "expr": { "Literal": { "Value": act_lit } } }));
                if let Some(ref target) = vis.action_target {
                    let esc_target = target.replace('\'', "''");
                    link_props.insert(
                        "navigationSection".into(),
                        json!({ "expr": { "Literal": { "Value": format!("'{}'", esc_target) } } }),
                    );
                }
                container_objects.insert(
                    "visualLink".into(),
                    json!([{ "properties": serde_json::Value::Object(link_props) }]),
                );
            }
            if !container_objects.is_empty() {
                visual_inner.insert("visualContainerObjects".into(), serde_json::Value::Object(container_objects));
            }

            let mut vjson_map = json_object_at(merge_base, &[]);
            vjson_map.insert("name".into(), json!(vid));
            vjson_map.insert("position".into(), json!({ "x": vis.x, "y": vis.y, "width": vis.w, "height": vis.h }));
            vjson_map.insert("visual".into(), serde_json::Value::Object(visual_inner));
            if !vis.filters.is_empty() {
                vjson_map.insert("filterConfig".into(), build_filter_config(&vis.filters));
            }

            serde_json::Value::Object(vjson_map)
}

fn build_sort_definition(
    vis: &ExportVisualPayload,
    measures: &[ExportMeasurePayload],
) -> Option<serde_json::Value> {
    let order = vis.sort_order.as_deref();
    let field = vis
        .sort_field
        .as_deref()
        .filter(|f| !f.trim().is_empty())
        .or_else(|| order.and(vis.x_axis_field.as_deref()))?;
    let bare = field.trim_start_matches("Σ ").trim();
    let field_expr = if let Some(m) = measures.iter().find(|m| m.name.eq_ignore_ascii_case(bare)) {
        json!({ "Measure": { "Expression": { "SourceRef": { "Entity": m.table_name } }, "Property": m.name } })
    } else {
        let (entity, prop) = match bare.split_once('.') {
            Some((t, c)) if !t.is_empty() && !c.is_empty() => (t.to_string(), c.to_string()),
            _ => (vis.table_id.clone(), bare.to_string()),
        };
        json!({ "Column": { "Expression": { "SourceRef": { "Entity": entity } }, "Property": prop } })
    };
    let direction = if order == Some("desc") { "Descending" } else { "Ascending" };
    Some(json!({
        "sort": [{ "field": field_expr, "direction": direction }],
        "isDefaultSort": false
    }))
}

/// `None` = tipo que o VetroBI não sabe nomear (`"unsupported"` sem o tipo
/// original): nunca inventa um gráfico de colunas no lugar.
pub(crate) fn map_vetro_to_pbi_visual_type(vt: &str) -> Option<&'static str> {
    Some(match vt {
        "column" => "clusteredColumnChart",
        "stacked-column" => "columnChart",
        "hundred-stacked-column" => "hundredPercentStackedColumnChart",
        "bar" => "clusteredBarChart",
        "stacked-bar" => "barChart",
        "hundred-stacked-bar" => "hundredPercentStackedBarChart",
        "ribbon" => "ribbonChart",
        "line" => "lineChart",
        "area" => "areaChart",
        "combo" => "lineClusteredColumnComboChart",
        "pie" => "pieChart",
        "donut" => "donutChart",
        "treemap" => "treemap",
        "waterfall" => "waterfallChart",
        "funnel" => "funnel",
        "scatter" => "scatterChart",
        "gauge" => "gauge",
        "card" | "multi-card" => "cardVisual",
        "kpi" => "kpi",
        "matrix" => "pivotTable",
        "table" => "tableEx",
        "slicer" => "slicer",
        "textbox" => "textbox",
        "action-button" => "actionButton",
        "shape" => "shape",
        "image" => "image",
        _ => return None,
    })
}

/// Nome literal de ícone PBIR (`Value.Literal.Value` de cada `Case`) para
/// uma regra de ícone, de forma que `icon_set_from_literal` (em `pbip.rs`)
/// consiga detectar o `set` de volta na importação. Não são nomes reais do
/// Power BI Desktop (ex.: `'SymbolMedium'`) — são só substrings
/// identificáveis (`Arrows`/`Traffic`/`Flags`), suficiente para o
/// round-trip da VetroBI; documentado como aproximação no relatório.
fn icon_literal_for_rule(set: &str, idx: usize) -> String {
    let label = match set {
        "traffic" => "Traffic",
        "flags" => "Flags",
        _ => "Arrows",
    };
    format!("'{}Icon{}'", label, idx)
}

/// Gravação de um único `ConditionalFormat` (achatado em `ExportCondFormatPayload`)
/// como uma entrada do card `objects.values` do PBIR, espelhando o formato
/// lido por `extract_pbir_conditional_formats`/`parse_pbir_*` em `pbip.rs`.
/// Formatos não representáveis (regras com operador `"between"`, cor
/// calculada via `basedOn`) são ignorados aqui — ver o aviso na doc de
/// `ExportCondFormatPayload`.
fn build_pbir_cond_format_entry(cf: &ExportCondFormatPayload) -> Option<serde_json::Value> {
    let prop_name = match cf.target.as_str() {
        "background" => "backColor",
        "fontColor" => "fontColor",
        "dataBar" => "dataBars",
        "icon" => "icon",
        _ => return None,
    };

    let prop_value = match cf.target.as_str() {
        "dataBar" => {
            let mut bars = serde_json::Map::new();
            if let Some(ref pos) = cf.data_bar_positive {
                bars.insert(
                    "positiveColor".into(),
                    json!({ "solid": { "color": { "expr": { "Literal": { "Value": format!("'{}'", pos) } } } } }),
                );
            }
            if let Some(ref neg) = cf.data_bar_negative {
                bars.insert(
                    "negativeColor".into(),
                    json!({ "solid": { "color": { "expr": { "Literal": { "Value": format!("'{}'", neg) } } } } }),
                );
            }
            if bars.is_empty() {
                return None;
            }
            serde_json::Value::Object(bars)
        }
        "icon" => {
            let set = cf.icon_set.as_deref().unwrap_or("arrows");
            let cases: Vec<serde_json::Value> = cf
                .rules
                .iter()
                .enumerate()
                .filter_map(|(idx, rule)| {
                    let kind = operator_to_comparison_kind(&rule.operator)?;
                    Some(json!({
                        "Condition": {
                            "Comparison": {
                                "ComparisonKind": kind,
                                "Left": { "Measure": { "Property": cf.apply_to } },
                                "Right": { "Literal": { "Value": format!("{}D", rule.value) } }
                            }
                        },
                        "Value": { "Literal": { "Value": icon_literal_for_rule(set, idx) } }
                    }))
                })
                .collect();
            if cases.is_empty() {
                return None;
            }
            json!({
                "kind": "Icon",
                "layout": { "expr": { "Literal": { "Value": "'IconOnly'" } } },
                "value": { "expr": { "Conditional": { "Cases": cases } } }
            })
        }
        _ if cf.mode == "gradient" => {
            let min = cf.gradient_min.as_ref()?;
            let max = cf.gradient_max.as_ref()?;
            let stop_json = |s: &ExportCondFormatStopPayload| {
                let mut node = json!({ "color": { "expr": { "Literal": { "Value": format!("'{}'", s.color) } } } });
                if let Some(v) = s.value {
                    node["value"] = json!({ "Literal": { "Value": format!("{}D", v) } });
                }
                node
            };
            let fill_rule = if let Some(mid) = &cf.gradient_mid {
                json!({ "linearGradient3": { "min": stop_json(min), "mid": stop_json(mid), "max": stop_json(max) } })
            } else {
                json!({ "linearGradient2": { "min": stop_json(min), "max": stop_json(max) } })
            };
            json!({ "solid": { "color": { "expr": { "FillRule": fill_rule } } } })
        }
        _ => {
            // mode == "rules": Conditional.Cases por ComparisonKind. Regras
            // com operador "between" não têm ComparisonKind único — são
            // puladas (ver doc de ExportCondFormatPayload).
            let cases: Vec<serde_json::Value> = cf
                .rules
                .iter()
                .filter_map(|rule| {
                    let kind = operator_to_comparison_kind(&rule.operator)?;
                    Some(json!({
                        "Condition": {
                            "Comparison": {
                                "ComparisonKind": kind,
                                "Left": { "Measure": { "Property": cf.apply_to } },
                                "Right": { "Literal": { "Value": format!("{}D", rule.value) } }
                            }
                        },
                        "Value": { "Literal": { "Value": format!("'{}'", rule.color) } }
                    }))
                })
                .collect();
            if cases.is_empty() {
                return None;
            }
            json!({ "solid": { "color": { "expr": { "Conditional": { "Cases": cases } } } } })
        }
    };

    Some(json!({
        "properties": { prop_name: prop_value },
        "selector": { "metadata": cf.apply_to }
    }))
}

/// v0.12 Rodada 4 (Frente H): `objects.subTotals` do `pivotTable` — entrada 0
/// com as propriedades gerais (`rowSubtotals`/`columnSubtotals`/
/// `rowSubtotalsPosition`/`rowSubtotalsLabel`), e uma entrada por nível
/// DESLIGADO (`levelSubtotalEnabled: false`, com `selector.metadata` = campo
/// qualificado) — níveis ligados (padrão) não geram entrada, mantendo o
/// arquivo pequeno. Esquema conferido contra `pbip::extract_pbir_matrix_subtotals`
/// (mesma fonte/doc) — ver o comentário lá para a referência oficial.
fn build_pbir_matrix_subtotal_objects(vis: &ExportVisualPayload) -> Option<serde_json::Value> {
    let mut general = serde_json::Map::new();
    if let Some(v) = vis.matrix_row_subtotals_enabled {
        general.insert("rowSubtotals".into(), json!({ "expr": { "Literal": { "Value": if v { "true" } else { "false" } } } }));
    }
    if let Some(v) = vis.matrix_column_subtotals_enabled {
        general.insert("columnSubtotals".into(), json!({ "expr": { "Literal": { "Value": if v { "true" } else { "false" } } } }));
    }
    if let Some(ref pos) = vis.matrix_row_subtotals_position {
        let pbi_pos = if pos.eq_ignore_ascii_case("first") { "Top" } else { "Bottom" };
        general.insert("rowSubtotalsPosition".into(), json!({ "expr": { "Literal": { "Value": format!("'{}'", pbi_pos) } } }));
    }
    if let Some(ref label) = vis.matrix_subtotal_label {
        if !label.trim().is_empty() {
            let esc = label.replace('\'', "''");
            general.insert("rowSubtotalsLabel".into(), json!({ "expr": { "Literal": { "Value": format!("'{}'", esc) } } }));
        }
    }

    let mut entries = Vec::new();
    if !general.is_empty() {
        entries.push(json!({ "properties": serde_json::Value::Object(general) }));
    }
    let qualify = |f: &str| if f.contains('.') { f.to_string() } else { format!("{}.{}", vis.table_id, f) };
    for (i, field) in vis.matrix_row_subtotals_per_level.iter().enumerate() {
        if *field {
            continue;
        }
        if let Some(name) = vis.matrix_row_fields.get(i) {
            entries.push(json!({
                "properties": { "levelSubtotalEnabled": { "expr": { "Literal": { "Value": "false" } } } },
                "selector": { "metadata": qualify(name) }
            }));
        }
    }
    for (i, field) in vis.matrix_column_subtotals_per_level.iter().enumerate() {
        if *field {
            continue;
        }
        if let Some(name) = vis.matrix_column_fields.get(i) {
            entries.push(json!({
                "properties": { "levelSubtotalEnabled": { "expr": { "Literal": { "Value": "false" } } } },
                "selector": { "metadata": qualify(name) }
            }));
        }
    }
    if entries.is_empty() {
        None
    } else {
        Some(serde_json::Value::Array(entries))
    }
}

/// `objects.total`: `rowTotals`/`columnTotals` (total geral, independente dos
/// subtotais por nível — ver docstring de `extract_pbir_matrix_totals`
/// quanto à procedência do nome). Só grava quando algum dos dois valores
/// vem definido (visual criado/editado nesta frente, ou migrado — ver
/// `migrateMatrixSubtotals` em `src/lib/migrations/drill.ts`).
fn build_pbir_matrix_total_objects(vis: &ExportVisualPayload) -> Option<serde_json::Value> {
    let mut props = serde_json::Map::new();
    // `rowTotals`/`columnTotals` are not confirmed in the official PBIR schema,
    // so they are only written when they differ from Power BI's default (on).
    // A matrix that keeps its grand totals exports byte-for-byte like before,
    // and Power BI never sees an unverified property on the common path.
    if vis.matrix_row_totals == Some(false) {
        props.insert("rowTotals".into(), json!({ "expr": { "Literal": { "Value": "false" } } }));
    }
    if vis.matrix_column_totals == Some(false) {
        props.insert("columnTotals".into(), json!({ "expr": { "Literal": { "Value": "false" } } }));
    }
    if props.is_empty() {
        None
    } else {
        Some(json!([{ "properties": serde_json::Value::Object(props) }]))
    }
}

/// Gravação de todos os `ConditionalFormat` do visual no card `objects.values`.
fn build_pbir_cond_format_objects(cond_formats: &[ExportCondFormatPayload]) -> Option<serde_json::Value> {
    let entries: Vec<serde_json::Value> = cond_formats.iter().filter_map(build_pbir_cond_format_entry).collect();
    if entries.is_empty() {
        None
    } else {
        Some(serde_json::Value::Array(entries))
    }
}

/// Self-filter do segmentador (`objects.general[0].properties.filter.filter`),
/// para os modos `'between'` e `'relative-date'` (ver
/// `extract_pbir_slicer_self_filter` em `pbip.rs`, que lê de volta).
fn build_pbir_slicer_self_filter(vis: &ExportVisualPayload, tables: &[ExportTablePayload]) -> Option<serde_json::Value> {
    let field = vis.x_axis_field.as_deref()?;
    let (entity, prop) = match field.split_once('.') {
        Some((t, c)) if tables.iter().any(|t2| t2.name.eq_ignore_ascii_case(t)) => (t.to_string(), c.to_string()),
        _ => (vis.table_id.clone(), field.to_string()),
    };
    let column_expr = json!({ "Column": { "Expression": { "SourceRef": { "Entity": entity } }, "Property": prop } });

    let condition = if let (Some(start), Some(end)) = (&vis.slicer_between_start, &vis.slicer_between_end) {
        json!({
            "Between": {
                "Expression": column_expr,
                "LowerBound": { "Literal": { "Value": start } },
                "UpperBound": { "Literal": { "Value": end } }
            }
        })
    } else if let (Some(anchor), Some(count), Some(unit)) =
        (&vis.slicer_relative_anchor, vis.slicer_relative_count, &vis.slicer_relative_unit)
    {
        json!({
            "DateSpan": {
                "Expression": column_expr,
                "anchor": anchor,
                "count": count,
                "unit": unit,
                "includeToday": vis.slicer_relative_include_today.unwrap_or(false)
            }
        })
    } else {
        return None;
    };

    Some(json!([{
        "properties": {
            "filter": {
                "filter": {
                    "Version": 2,
                    "From": [{ "Name": "s", "Entity": entity, "Type": 0 }],
                    "Where": [{ "Condition": condition }]
                }
            }
        }
    }]))
}

/// Grava `definition/bookmarks/<id>.bookmark.json` (schema `bookmark/1.4.0`)
/// e `bookmarks.json` (schema `bookmarksMetadata/1.0.0`). `explorationState`
/// cobre `activeSection` e os filtros de dados (`filters.byExpr`); o estado
/// por visual (`visualState`/`slicerSelections` do contrato) é passado como
/// extensão em `objects.merge.vetroBiState` — não é lido pelo Power BI
/// Desktop, só pela própria VetroBI no round-trip (e `read_bookmarks` também
/// aceita a chave legada `prismBiState`; ver doc de `ExportBookmarkPayload`).
fn write_bookmarks(rep_def_dir: &Path, bookmarks: &[ExportBookmarkPayload]) -> Result<(), String> {
    if bookmarks.is_empty() {
        return Ok(());
    }
    let bm_dir = rep_def_dir.join("bookmarks");
    fs::create_dir_all(&bm_dir).map_err(|e| format!("Erro ao criar pasta bookmarks: {}", e))?;

    for bm in bookmarks {
        let safe_name = sanitize_fs_name(&bm.id);
        let mut exploration_state = serde_json::Map::new();
        exploration_state.insert("version".into(), json!("1.3"));
        exploration_state.insert("activeSection".into(), json!(bm.active_page_id));
        if !bm.filters.is_empty() {
            exploration_state.insert(
                "filters".into(),
                json!({ "byExpr": build_filter_config(&bm.filters)["filters"].clone() }),
            );
        }
        if bm.visual_state.is_some() || bm.slicer_selections.is_some() {
            exploration_state.insert(
                "objects".into(),
                json!({
                    "merge": {
                        "vetroBiState": {
                            "visualState": bm.visual_state.clone().unwrap_or(serde_json::Value::Null),
                            "slicerSelections": bm.slicer_selections.clone().unwrap_or(serde_json::Value::Null)
                        }
                    }
                }),
            );
        }

        let bookmark_json = json!({
            "$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/bookmark/1.4.0/schema.json",
            "name": bm.id,
            "displayName": bm.name,
            "options": {
                "targetVisualNames": if bm.scope.is_empty() { json!([]) } else { json!(bm.scope) },
                "suppressData": !bm.capture_data.unwrap_or(true),
                "suppressDisplay": !bm.capture_display.unwrap_or(true),
                "suppressActiveSection": !bm.capture_current_page.unwrap_or(true),
                "applyOnlyToTargetVisuals": !bm.scope.is_empty()
            },
            "explorationState": exploration_state
        });
        fs::write(
            bm_dir.join(format!("{}.bookmark.json", safe_name)),
            serde_json::to_string_pretty(&bookmark_json).unwrap(),
        )
        .map_err(|e| format!("Erro ao gravar bookmark '{}': {}", bm.id, e))?;
    }

    // Agrupa por groupId preservando a ordem (`order`, quando presente).
    let mut ordered: Vec<&ExportBookmarkPayload> = bookmarks.iter().collect();
    ordered.sort_by_key(|b| b.order.unwrap_or(i64::MAX));
    let mut groups: std::collections::HashMap<String, Vec<serde_json::Value>> = std::collections::HashMap::new();
    let mut top_items: Vec<serde_json::Value> = Vec::new();
    for bm in &ordered {
        let item = json!({ "name": bm.id });
        match &bm.group_id {
            Some(g) => groups.entry(g.clone()).or_default().push(item),
            None => top_items.push(item),
        }
    }
    for (group_id, children) in groups {
        top_items.push(json!({ "name": group_id, "displayName": group_id, "children": children }));
    }

    let metadata_json = json!({
        "$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/bookmarksMetadata/1.0.0/schema.json",
        "items": top_items
    });
    fs::write(
        rep_def_dir.join("bookmarks.json"),
        serde_json::to_string_pretty(&metadata_json).unwrap(),
    )
    .map_err(|e| format!("Erro ao gravar bookmarks.json: {}", e))?;
    Ok(())
}

/// Lê de volta `definition/bookmarks/*.bookmark.json` + `bookmarks.json`
/// (usado pelo teste de round-trip; não faz parte de `open_pbip_project`
/// porque a Frente E ainda não decidiu como os bookmarks entram em
/// `PbiProjectSummary`).
pub fn read_bookmarks(rep_def_dir: &Path) -> Vec<ExportBookmarkPayload> {
    let bm_dir = rep_def_dir.join("bookmarks");
    let Ok(entries) = fs::read_dir(&bm_dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else { continue };
        let Ok(v): Result<serde_json::Value, _> = serde_json::from_str(&raw) else { continue };
        let id = v.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let name = v.get("displayName").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let active_page_id = v
            .get("explorationState")
            .and_then(|e| e.get("activeSection"))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let options = v.get("options");
        let capture_data = options.and_then(|o| o.get("suppressData")).and_then(|b| b.as_bool()).map(|b| !b);
        let capture_display = options.and_then(|o| o.get("suppressDisplay")).and_then(|b| b.as_bool()).map(|b| !b);
        let capture_current_page =
            options.and_then(|o| o.get("suppressActiveSection")).and_then(|b| b.as_bool()).map(|b| !b);
        let scope: Vec<String> = options
            .and_then(|o| o.get("targetVisualNames"))
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let vetro_state = v
            .get("explorationState")
            .and_then(|e| e.get("objects"))
            .and_then(|o| o.get("merge"))
            .and_then(|m| m.get("vetroBiState").or_else(|| m.get("prismBiState")));
        let visual_state = vetro_state.and_then(|p| p.get("visualState")).filter(|v| !v.is_null()).cloned();
        let slicer_selections = vetro_state.and_then(|p| p.get("slicerSelections")).filter(|v| !v.is_null()).cloned();

        out.push(ExportBookmarkPayload {
            id,
            name,
            active_page_id,
            filters: Vec::new(),
            order: None,
            group_id: None,
            capture_data,
            capture_display,
            capture_current_page,
            scope,
            visual_state,
            slicer_selections,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pbi::pbip::open_pbip_project;
    use tempfile::tempdir;

    /// Review item 1: round-trip of the WHOLE real Rhino `.pbip` project
    /// (read-only copy of `/home/luis/Documents/Power BI/Rhino/Rhino Bip.pbip`
    /// at `VETROBI_RHINO_ORIGINAL`/`Rhino Bip.pbip`). `#[ignore]` because it
    /// needs that machine-local path; run with:
    ///   VETROBI_RHINO_ORIGINAL=/home/luis/.hermes/cache/scratch/rhino_original \
    ///     cargo test --lib rhino_original_roundtrip -- --ignored --nocapture
    ///
    /// The export payload here mirrors EXACTLY what the frontend builds —
    /// see `src/lib/pbipExportPayload.ts::buildExportTables` (lines 17-37:
    /// table name/isHidden/mScript/columns/calculationGroup/lineageTag/
    /// rawTmdl, `mScript` falling back to `sourceConfig.mScript`, which
    /// `PowerBiImportModal.tsx` always sets to the partition's own raw M
    /// text — so mirrored here as `partitions.first().expression`) and
    /// `src/components/layout/Ribbon.tsx::handleExportPbip` (relationships
    /// map ~lines 356-365, measures map ~lines 372-380, and the top-level
    /// `modelTmdlRaw`/`relationshipsTmdlRaw` ~lines 464-467). Pages/visuals
    /// are intentionally left empty: this test's target (per the review) is
    /// "diferença zero" on the SemanticModel files only — the Report/PBIR
    /// round-trip has its own test below (item 3).
    #[test]
    #[ignore]
    fn rhino_original_roundtrip() {
        let root = std::env::var("VETROBI_RHINO_ORIGINAL")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| panic!(
                "defina VETROBI_RHINO_ORIGINAL apontando para a pasta com 'Rhino Bip.pbip' \
                 (cópia só-leitura de /home/luis/Documents/Power BI/Rhino/Rhino Bip.pbip)"
            ));
        let pbip_file = root.join("Rhino Bip.pbip");
        assert!(pbip_file.is_file(), "arquivo .pbip não encontrado em {}", pbip_file.display());

        let summary = open_pbip_project(&pbip_file, None).expect("open_pbip_project (Rhino real)");
        assert!(summary.tables.len() >= 5, "projeto Rhino deve ter pelo menos as 5 tabelas conhecidas");
        let medidas = summary.tables.iter().find(|t| t.name == "Medidas").expect("tabela Medidas");
        let formatstring_count = medidas.measures.iter().filter(|m| m.format_string.is_some()).count();
        assert!(formatstring_count >= 30, "Medidas.tmdl deveria ter várias dezenas de formatString (achou {formatstring_count})");

        // Mirrors src/lib/pbipExportPayload.ts::buildExportTables (lines 17-37).
        let tables: Vec<ExportTablePayload> = summary
            .tables
            .iter()
            .map(|t| ExportTablePayload {
                name: t.name.clone(),
                is_hidden: Some(t.is_hidden),
                // PowerBiImportModal.tsx always sets sourceConfig.mScript to
                // the partition's own raw text (Excel/calendar/calculated
                // branches all do `mScript: mPartition.expression`), and
                // Ribbon.tsx's `mByTable` is empty with no ETL edits.
                m_script: t.partitions.first().map(|p| p.expression.clone()),
                columns: t
                    .columns
                    .iter()
                    .map(|c| ExportColumnPayload {
                        name: c.name.clone(),
                        data_type: c.data_type.clone(),
                        format_string: c.format_string.clone(),
                        sort_by_column: c.sort_by_column.clone(),
                        is_hidden: Some(c.is_hidden),
                        is_calculated: Some(c.is_calculated),
                        expression: c.expression.clone(),
                        ..Default::default()
                    })
                    .collect(),
                // Ribbon.tsx's ExportPbipPayload['tables'] has no
                // isCalculated/calculatedExpression field at all today —
                // mirrored faithfully as None/None here too.
                is_calculated: None,
                calculated_expression: None,
                calculation_group: t.calculation_group.as_ref().map(|cg| ExportCalcGroupPayload {
                    precedence: cg.precedence,
                    items: cg
                        .items
                        .iter()
                        .map(|it| ExportCalcItemPayload {
                            name: it.name.clone(),
                            expression: it.expression.clone(),
                            ordinal: it.ordinal,
                            format_string_expression: it.format_string_expression.clone(),
                        })
                        .collect(),
                }),
                lineage_tag: t.lineage_tag.clone(),
                raw_tmdl: t.raw_tmdl.clone(),
            })
            .collect();

        let relationships: Vec<ExportRelationshipPayload> = summary
            .relationships
            .iter()
            .map(|r| ExportRelationshipPayload {
                from_table: r.from_table.clone(),
                from_column: r.from_column.clone(),
                to_table: r.to_table.clone(),
                to_column: r.to_column.clone(),
                cross_filter_direction: r.cross_filter_direction.clone(),
                is_active: r.is_active,
                cardinality: Some(r.cardinality.clone()),
                lineage_tag: r.lineage_tag.clone(),
            })
            .collect();

        let measures: Vec<ExportMeasurePayload> = summary
            .tables
            .iter()
            .flat_map(|t| t.measures.iter())
            .map(|m| ExportMeasurePayload {
                name: m.name.clone(),
                table_name: m.table_name.clone(),
                formula: m.expression.clone(),
                format_string: m.format_string.clone(),
                display_folder: m.display_folder.clone(),
                description: m.description.clone(),
                lineage_tag: m.lineage_tag.clone(),
            })
            .collect();

        let roles: Vec<ExportRolePayload> = summary
            .roles
            .iter()
            .map(|r| ExportRolePayload {
                name: r.name.clone(),
                model_permission: r.model_permission.clone(),
                table_permissions: r
                    .table_permissions
                    .iter()
                    .map(|p| ExportRoleTablePermissionPayload {
                        table: p.table.clone(),
                        filter_expression: p.filter_expression.clone(),
                    })
                    .collect(),
            })
            .collect();

        let functions: Vec<ExportFunctionPayload> = summary
            .functions
            .iter()
            .map(|f| ExportFunctionPayload { name: f.name.clone(), params: f.params.clone(), body: f.body.clone() })
            .collect();

        let export_payload = ExportPbipPayload {
            project_name: "Rhino Bip".into(),
            tables,
            relationships,
            measures,
            pages: vec![], // Report round-trip: item 3's own test (below).
            roles,
            functions,
            model_tmdl_raw: summary.model_tmdl_raw.clone(),
            relationships_tmdl_raw: summary.relationships_tmdl_raw.clone(),
            database_tmdl_raw: summary.database_tmdl_raw.clone(),
            expressions_tmdl_raw: summary.expressions_tmdl_raw.clone(),
            cultures_raw: summary.cultures_raw.clone(),
            hidden_tables_raw: summary.hidden_tables_raw.clone(),
            ..Default::default()
        };

        let out_dir = std::env::temp_dir().join(format!("vetrobi_rhino_roundtrip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out_dir);
        save_pbip_project(&out_dir, &export_payload).expect("save pbip (Rhino real)");

        let orig_sem = root.join("Rhino Bip.SemanticModel").join("definition");
        let out_sem = out_dir.join("Rhino Bip.SemanticModel").join("definition");

        let mut diffs: Vec<String> = Vec::new();
        let mut compare_file = |rel: &str| {
            let a = orig_sem.join(rel);
            let b = out_sem.join(rel);
            match (fs::read(&a), fs::read(&b)) {
                (Ok(x), Ok(y)) if x == y => {}
                (Ok(_), Ok(_)) => diffs.push(format!("{rel}: conteúdo difere")),
                (Ok(_), Err(e)) => diffs.push(format!("{rel}: faltando no export ({e})")),
                (Err(_), Ok(_)) => diffs.push(format!("{rel}: não existe no original (ok se novo)")),
                (Err(e1), Err(e2)) => diffs.push(format!("{rel}: ausente nos dois ({e1} / {e2})")),
            }
        };

        compare_file("model.tmdl");
        compare_file("relationships.tmdl");
        compare_file("database.tmdl");
        compare_file("expressions.tmdl");
        compare_file("cultures/en-US.tmdl");
        for t in &summary.tables {
            compare_file(&format!("tables/{}.tmdl", sanitize_fs_name(&t.name)));
        }
        for (file_name, _) in &summary.hidden_tables_raw {
            compare_file(&format!("tables/{file_name}"));
        }

        if !diffs.is_empty() {
            panic!("diferenças no round-trip do Rhino real:\n{}", diffs.join("\n"));
        }

        let _ = fs::remove_dir_all(&out_dir);
    }

    /// Bug REAL (v0.14 lossless .pbip export): regression test against a
    /// SANITIZED copy of a real Power BI Desktop export (`fLançamentos`
    /// from the Rhino sample project; personal path replaced with
    /// `C:\Dados\...`, no real data). Importing it unchanged and exporting
    /// again must not drop `sourceColumn`, `lineageTag`, `summarizeBy`, the
    /// exact `decimal` type, the `PBI_FormatHint` currency annotation, or
    /// rewrite the M partition's file path.
    #[test]
    fn test_real_fixture_noop_roundtrip_preserves_everything() {
        let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pbip_roundtrip/fLancamentos_sanitized.tmdl");
        let raw = fs::read_to_string(&fixture_path).expect("read sanitized fixture");
        assert!(raw.contains("\r\n"), "fixture must keep its original CRLF line endings");

        let imported = crate::pbi::tmdl::parse_table_tmdl(&raw).expect("parse sanitized fixture");

        // Mirrors exactly what the frontend sends back for an UNCHANGED
        // table: same name/columns/types, `raw_tmdl` carried through from
        // import (see `PbiTableMeta::raw_tmdl`).
        let payload = ExportTablePayload {
            name: imported.name.clone(),
            is_hidden: Some(imported.is_hidden),
            m_script: None, // unedited query: writer must use the ORIGINAL partition, not regenerate one.
            columns: imported
                .columns
                .iter()
                .map(|c| ExportColumnPayload {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    format_string: c.format_string.clone(),
                    sort_by_column: c.sort_by_column.clone(),
                    is_hidden: Some(c.is_hidden),
                    is_calculated: Some(c.is_calculated),
                    expression: c.expression.clone(),
                    ..Default::default()
                })
                .collect(),
            is_calculated: Some(imported.is_calculated),
            calculated_expression: None,
            calculation_group: None,
            lineage_tag: imported.lineage_tag.clone(),
            raw_tmdl: imported.raw_tmdl.clone(),
        };

        let dir = tempdir().unwrap();
        let export_payload = ExportPbipPayload {
            project_name: "RoundtripFixture".into(),
            tables: vec![payload],
            ..Default::default()
        };
        save_pbip_project(dir.path(), &export_payload).expect("save pbip");
        let out_path = dir
            .path()
            .join("RoundtripFixture.SemanticModel")
            .join("definition")
            .join("tables")
            .join("fLançamentos.tmdl");
        let out = fs::read_to_string(&out_path).expect("read exported tmdl");

        assert_eq!(out, raw, "no-op export of the real fixture must be byte-identical");
        assert!(out.contains(r"C:\Dados\Fluxo de Caixa Tab. Fato - Rhino.xlsx"), "M path must survive untouched");
        assert!(out.contains("sourceColumn: Valor"));
        assert!(out.contains("summarizeBy: sum"));
        assert!(out.contains("dataType: decimal"), "exact decimal type must not degrade to double");
        assert!(out.contains(r#"annotation PBI_FormatHint = {"currencyCulture":"pt-BR"}"#));
        assert!(out.contains("lineageTag: 2169bdbc-1f40-4fab-9e88-455e582ddb87"));
    }

    /// Review item 2: a project imported BEFORE this fix has no
    /// `rawTmdl` in its payload at all (the field didn't exist yet).
    /// Exporting ON TOP OF an existing `.pbip` folder (the normal re-export
    /// flow: same target folder as before) must still preserve
    /// sourceColumn/lineageTag/summarizeBy/exact types by falling back to
    /// whatever `.tmdl` is ALREADY ON DISK at the target — not just
    /// regenerate from scratch, which is what the bug did even on a
    /// "second" export before this on-disk fallback existed.
    #[test]
    fn test_export_without_raw_tmdl_falls_back_to_file_already_on_disk() {
        let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pbip_roundtrip/fLancamentos_sanitized.tmdl");
        let raw = fs::read_to_string(&fixture_path).expect("read sanitized fixture");

        let dir = tempdir().unwrap();
        let sem_dir = dir.path().join("Rhino Bip.SemanticModel");
        let tables_dir = sem_dir.join("definition").join("tables");
        fs::create_dir_all(&tables_dir).unwrap();
        // Simulates the ORIGINAL (or a previously-good) export already
        // sitting at the export target, as the real Rhino project would be.
        fs::write(tables_dir.join("fLançamentos.tmdl"), &raw).unwrap();

        let imported = crate::pbi::tmdl::parse_table_tmdl(&raw).expect("parse sanitized fixture");
        // Pre-fix payload: SAME shape as a project imported before this
        // version — no `rawTmdl`/`lineageTag` field populated at all.
        let payload = ExportTablePayload {
            name: imported.name.clone(),
            is_hidden: Some(imported.is_hidden),
            m_script: None,
            columns: imported
                .columns
                .iter()
                .map(|c| ExportColumnPayload {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    format_string: c.format_string.clone(),
                    sort_by_column: c.sort_by_column.clone(),
                    is_hidden: Some(c.is_hidden),
                    is_calculated: Some(c.is_calculated),
                    expression: c.expression.clone(),
                    ..Default::default()
                })
                .collect(),
            is_calculated: Some(imported.is_calculated),
            calculated_expression: None,
            calculation_group: None,
            lineage_tag: None, // <- pre-fix project: field never populated
            raw_tmdl: None,    // <- pre-fix project: field never populated
        };
        let export_payload = ExportPbipPayload {
            project_name: "Rhino Bip".into(),
            tables: vec![payload],
            ..Default::default()
        };

        save_pbip_project(dir.path(), &export_payload).expect("save pbip on top of existing folder");
        let out = fs::read_to_string(tables_dir.join("fLançamentos.tmdl")).expect("read exported tmdl");

        assert_eq!(out, raw, "export over an existing folder, with no payload.rawTmdl, must still match the on-disk original byte-for-byte");
        assert!(out.contains("sourceColumn: Valor"), "on-disk fallback must have been used, not a from-scratch regeneration");
        assert!(out.contains("summarizeBy: sum"));
        assert!(out.contains("dataType: decimal"));
        assert!(out.contains("lineageTag: 2169bdbc-1f40-4fab-9e88-455e582ddb87"));
    }

    /// Review item 2 (model.tmdl/relationships.tmdl side): same on-disk
    /// fallback when the TOP-LEVEL payload carries no `modelTmdlRaw`/
    /// `relationshipsTmdlRaw` either.
    #[test]
    fn test_export_without_model_or_relationships_raw_falls_back_to_disk() {
        let dir = tempdir().unwrap();
        let def_dir = dir.path().join("Proj.SemanticModel").join("definition");
        fs::create_dir_all(&def_dir).unwrap();
        let original_model = "model Model\r\n\tculture: pt-BR\r\n\tannotation CustomThing = 1\r\n";
        let original_rels = "relationship rel_abc\r\n\tfromColumn: fTab.ColA\r\n\ttoColumn: dTab.ColB\r\n\tlineageTag: keep-me\r\n\r\n";
        fs::write(def_dir.join("model.tmdl"), original_model).unwrap();
        fs::write(def_dir.join("relationships.tmdl"), original_rels).unwrap();

        let export_payload = ExportPbipPayload {
            project_name: "Proj".into(),
            relationships: vec![ExportRelationshipPayload {
                from_table: "fTab".into(),
                from_column: "ColA".into(),
                to_table: "dTab".into(),
                to_column: "ColB".into(),
                cross_filter_direction: "single".into(),
                is_active: true,
                cardinality: Some("N:1".into()),
                lineage_tag: None, // pre-fix payload: no lineageTag field either
            }],
            // model_tmdl_raw / relationships_tmdl_raw intentionally absent.
            ..Default::default()
        };
        save_pbip_project(dir.path(), &export_payload).expect("save pbip");

        let model_out = fs::read_to_string(def_dir.join("model.tmdl")).unwrap();
        let rels_out = fs::read_to_string(def_dir.join("relationships.tmdl")).unwrap();
        assert_eq!(model_out, original_model, "model.tmdl must fall back to the on-disk original");
        assert!(rels_out.contains("lineageTag: keep-me"), "relationships.tmdl must keep the on-disk lineageTag");
    }

    #[test]
    fn test_pbip_round_trip_calculated_table_partition() {
        // v0.11 Frente C: a calculated table (TMDL `partition ... = calculated`)
        // round-trips through export -> TMDL -> import.
        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Projeto Calculada".into(),
            tables: vec![ExportTablePayload { calculation_group: None, 
                name: "CalendarioCalc".into(),
                is_hidden: Some(false),
                m_script: None,
                columns: vec![ExportColumnPayload {
                    name: "Date".into(),
                    data_type: "date".into(),
                    ..Default::default()
                }],
                is_calculated: Some(true),
                calculated_expression: Some("CALENDAR(DATE(2024,1,1), DATE(2024,12,31))".into()),
                lineage_tag: None,
                raw_tmdl: None,
            }],
            relationships: vec![],
            measures: vec![],
            pages: vec![],
            theme_name: None,
            theme_palette: None,
            ..Default::default()
        };
        save_pbip_project(dir.path(), &payload).unwrap();
        let tmdl_path = dir
            .path()
            .join("Projeto Calculada.SemanticModel")
            .join("definition")
            .join("tables")
            .join("CalendarioCalc.tmdl");
        let content = fs::read_to_string(&tmdl_path).expect("tmdl de tabela calculada deve existir");
        assert!(content.contains("partition 'CalendarioCalc' = calculated") || content.contains("partition CalendarioCalc = calculated"));
        let parsed = crate::pbi::tmdl::parse_table_tmdl(&content).expect("tmdl de tabela calculada deve parsear");
        assert!(parsed.is_calculated, "tabela importada deve ficar marcada como calculada");
        assert_eq!(parsed.partitions.len(), 1);
        assert!(parsed.partitions[0].expression.contains("CALENDAR(DATE(2024,1,1), DATE(2024,12,31))"));
    }

    #[test]
    fn test_pbip_round_trip_save_and_reopen() {
        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Projeto RoundTrip".into(),
            tables: vec![ExportTablePayload { calculation_group: None, 
                name: "f_Vendas".into(),
                is_hidden: Some(false),
                m_script: Some("let\n    Fonte = Csv.Document(File.Contents(\"vendas.csv\"))\nin\n    Fonte".into()),
                columns: vec![
                    ExportColumnPayload {
                        name: "Categoria".into(),
                        data_type: "text".into(),
                        ..Default::default()
                    },
                    ExportColumnPayload {
                        name: "Valor".into(),
                        data_type: "currency".into(),
                        format_string: Some("\"R$\" #,0.00".into()),
                        ..Default::default()
                    },
                ],
                is_calculated: None,
                calculated_expression: None,
                lineage_tag: None,
                raw_tmdl: None,
            }],
            relationships: vec![],
            measures: vec![ExportMeasurePayload {
                name: "Total Vendas".into(),
                table_name: "f_Vendas".into(),
                formula: "SUM(f_Vendas[Valor])".into(),
                format_string: Some("\"R$\" #,0.00".into()),
                display_folder: Some("KPIs".into()),
                description: None,
                lineage_tag: None,
            }],
            pages: vec![ExportPagePayload {
                raw_text: None,
                baseline: None,
                imported_visual_ids: vec![],
                id: "pg_1".into(),
                name: "Resumo".into(),
                width: 1280.0,
                height: 720.0,
                filters: vec![ExportFilterPayload {
                    table: "f_Vendas".into(),
                    column: "Categoria".into(),
                    values: vec!["Eletronicos".into()],
                }],
                raw_json: None,
                visuals: vec![
                    ExportVisualPayload {
                        id: "vis_1".into(),
                        visual_type: "matrix".into(),
                        title: "Matriz de Categorias".into(),
                        x: 10.0,
                        y: 20.0,
                        w: 500.0,
                        h: 300.0,
                        table_id: "f_Vendas".into(),
                        x_axis_field: Some("Categoria".into()),
                        legend_field: None,
                        y_axis_fields: vec!["Total Vendas".into()],
                        card_columns: None,
                        slicer_mode: None,
                        text_content: None,
                        action_type: None,
                        action_target: None,
                        show_title: Some(true),
                        background_color: None,
                        border_color: None,
                        filters: vec![],
                        sort_field: Some("Total Vendas".into()),
                        sort_order: Some("desc".into()),
                        ..Default::default()
                    },
                    ExportVisualPayload {
                        id: "vis_slicer".into(),
                        visual_type: "slicer".into(),
                        title: "Filtro Categoria".into(),
                        x: 520.0,
                        y: 20.0,
                        w: 300.0,
                        h: 80.0,
                        table_id: "f_Vendas".into(),
                        x_axis_field: Some("Categoria".into()),
                        legend_field: None,
                        y_axis_fields: vec![],
                        card_columns: None,
                        slicer_mode: Some("tiles".into()),
                        text_content: None,
                        action_type: None,
                        action_target: None,
                        show_title: Some(false),
                        background_color: None,
                        border_color: None,
                        filters: vec![],
                        sort_field: None,
                        sort_order: Some("desc".into()),
                        ..Default::default()
                    },
                ],
            }],
            theme_name: Some("Tema VetroBI".into()),
            theme_palette: Some(vec!["#f59e0b".into(), "#3b82f6".into()]),
            ..Default::default()
        };

        let pbip_path = save_pbip_project(dir.path(), &payload).expect("save pbip");
        let reopened = open_pbip_project(Path::new(&pbip_path), None).expect("reopen pbip");

        assert_eq!(reopened.tables.len(), 1);
        assert_eq!(reopened.tables[0].measures.len(), 1);
        assert_eq!(reopened.tables[0].measures[0].name, "Total Vendas");
        assert_eq!(reopened.power_query_scripts.len(), 1);
        assert_eq!(reopened.pages.len(), 1);
        assert_eq!(reopened.pages[0].filters.len(), 1);
        assert_eq!(reopened.pages[0].filters[0].values, vec!["Eletronicos"]);
        assert_eq!(reopened.pages[0].visuals[0].visual_type, "matrix");
        assert_eq!(reopened.pages[0].visuals[0].title, "Matriz de Categorias");
        // Sort round-trips through PBIR query.sortDefinition.
        assert_eq!(reopened.pages[0].visuals[0].sort_field.as_deref(), Some("Total Vendas"));
        assert_eq!(reopened.pages[0].visuals[0].sort_order.as_deref(), Some("desc"));
        let slicer = reopened.pages[0].visuals.iter().find(|v| v.visual_type == "slicer").expect("slicer");
        assert_eq!(slicer.sort_field.as_deref(), Some("f_Vendas.Categoria"));
        assert_eq!(slicer.sort_order.as_deref(), Some("desc"));
        assert_eq!(reopened.pages[0].visuals[1].slicer_mode.as_deref(), Some("tiles"));
    }

    /// Frente H, item 3: round-trip completo — formatação condicional
    /// (gradiente, regras, barras, ícones), cor de fundo/borda, segmentador
    /// 'between'/'relative-date'/showSearch e indicadores (bookmarks).
    /// Importa a fixture, exporta, importa de novo e compara.
    #[test]
    fn test_pbip_round_trip_condfmt_slicer_and_bookmarks() {
        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Projeto CondFmt2".into(),
            tables: vec![ExportTablePayload { calculation_group: None, 
                name: "f_Vendas".into(),
                is_hidden: Some(false),
                m_script: None,
                columns: vec![
                    ExportColumnPayload { name: "Categoria".into(), data_type: "text".into(), ..Default::default() },
                    ExportColumnPayload { name: "Receita".into(), data_type: "currency".into(), ..Default::default() },
                ],
                is_calculated: None,
                calculated_expression: None,
                lineage_tag: None,
                raw_tmdl: None,
            }],
            relationships: vec![],
            measures: vec![],
            pages: vec![ExportPagePayload {
                raw_text: None,
                baseline: None,
                imported_visual_ids: vec![],
                id: "pg_1".into(),
                name: "Resumo".into(),
                width: 1280.0,
                height: 720.0,
                filters: vec![],
                raw_json: None,
                visuals: vec![
                    ExportVisualPayload {
                        id: "vis_table".into(),
                        visual_type: "table".into(),
                        title: "Tabela".into(),
                        w: 400.0,
                        h: 240.0,
                        table_id: "f_Vendas".into(),
                        x_axis_field: Some("Categoria".into()),
                        y_axis_fields: vec!["Receita".into()],
                        show_title: Some(true),
                        background_color: Some("#112233".into()),
                        border_color: Some("#445566".into()),
                        cond_formats: vec![
                            ExportCondFormatPayload {
                                id: "cf_grad".into(),
                                target: "background".into(),
                                apply_to: "Receita".into(),
                                mode: "gradient".into(),
                                apply_to_totals: Some(true),
                                rules: vec![],
                                gradient_min: Some(ExportCondFormatStopPayload { kind: "lowest".into(), value: None, color: "#FF0000".into() }),
                                gradient_mid: None,
                                gradient_max: Some(ExportCondFormatStopPayload { kind: "highest".into(), value: None, color: "#00FF00".into() }),
                                data_bar_positive: None,
                                data_bar_negative: None,
                                icon_set: None,
                            },
                            ExportCondFormatPayload {
                                id: "cf_icon".into(),
                                target: "icon".into(),
                                apply_to: "Receita".into(),
                                mode: "rules".into(),
                                apply_to_totals: None,
                                rules: vec![ExportCondFormatRulePayload { operator: ">".into(), value: 0.0, value2: None, color: String::new() }],
                                gradient_min: None,
                                gradient_mid: None,
                                gradient_max: None,
                                data_bar_positive: None,
                                data_bar_negative: None,
                                icon_set: Some("traffic".into()),
                            },
                        ],
                        ..Default::default()
                    },
                    ExportVisualPayload {
                        id: "vis_slicer".into(),
                        visual_type: "slicer".into(),
                        title: "Filtro".into(),
                        w: 240.0,
                        h: 80.0,
                        table_id: "f_Vendas".into(),
                        x_axis_field: Some("Receita".into()),
                        slicer_between_start: Some("100D".into()),
                        slicer_between_end: Some("500D".into()),
                        slicer_show_search: Some(true),
                        ..Default::default()
                    },
                ],
            }],
            bookmarks: vec![ExportBookmarkPayload {
                id: "bm1".into(),
                name: "Visão inicial".into(),
                active_page_id: "pg_1".into(),
                filters: vec![ExportFilterPayload {
                    table: "f_Vendas".into(),
                    column: "Categoria".into(),
                    values: vec!["Eletronicos".into()],
                }],
                order: Some(0),
                group_id: None,
                capture_data: Some(true),
                capture_display: Some(true),
                capture_current_page: Some(true),
                scope: vec![],
                visual_state: Some(serde_json::json!({ "vis_table": { "hidden": false } })),
                slicer_selections: None,
            }],
            ..Default::default()
        };

        let pbip_path = save_pbip_project(dir.path(), &payload).expect("save pbip");
        let reopened = open_pbip_project(Path::new(&pbip_path), None).expect("reopen pbip");
        let table_vis = reopened.pages[0].visuals.iter().find(|v| v.id == "vis_table").expect("vis_table");

        assert_eq!(table_vis.background_color.as_deref(), Some("#112233"));
        assert_eq!(table_vis.border_color.as_deref(), Some("#445566"));
        assert_eq!(table_vis.conditional_formats.len(), 2);
        let grad = table_vis.conditional_formats.iter().find(|c| c.target == "background").expect("gradiente");
        assert_eq!(grad.mode, "gradient");
        assert_eq!(grad.gradient_min.as_ref().unwrap().color, "#FF0000");
        assert_eq!(grad.gradient_max.as_ref().unwrap().color, "#00FF00");
        let icon = table_vis.conditional_formats.iter().find(|c| c.target == "icon").expect("icone");
        assert_eq!(icon.icon_set.as_deref(), Some("traffic"));
        assert_eq!(icon.rules.len(), 1);
        assert_eq!(icon.rules[0].operator, ">");

        let slicer_vis = reopened.pages[0].visuals.iter().find(|v| v.id == "vis_slicer").expect("vis_slicer");
        assert_eq!(slicer_vis.slicer_between_start.as_deref(), Some("100"));
        assert_eq!(slicer_vis.slicer_between_end.as_deref(), Some("500"));
        assert_eq!(slicer_vis.slicer_show_search, Some(true));

        // Bookmarks: lidos de volta via read_bookmarks (fora de open_pbip_project).
        let rep_def_dir = Path::new(&pbip_path)
            .parent()
            .unwrap()
            .join("Projeto CondFmt2.Report")
            .join("definition");
        let bookmarks = read_bookmarks(&rep_def_dir);
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(bookmarks[0].id, "bm1");
        assert_eq!(bookmarks[0].name, "Visão inicial");
        assert_eq!(bookmarks[0].active_page_id, "pg_1");
        assert_eq!(bookmarks[0].capture_data, Some(true));
        assert_eq!(
            bookmarks[0].visual_state,
            Some(serde_json::json!({ "vis_table": { "hidden": false } }))
        );

        // Segundo ciclo export -> import, para confirmar estabilidade do round-trip:
        // reconverte o que foi importado de volta em payload de exportação.
        let reexport_cond_formats: Vec<ExportCondFormatPayload> = table_vis
            .conditional_formats
            .iter()
            .enumerate()
            .map(|(idx, cf)| ExportCondFormatPayload {
                id: format!("re_{}", idx),
                target: cf.target.clone(),
                apply_to: cf.apply_to.clone(),
                mode: cf.mode.clone(),
                apply_to_totals: None,
                rules: cf
                    .rules
                    .iter()
                    .map(|r| ExportCondFormatRulePayload { operator: r.operator.clone(), value: r.value, value2: r.value2, color: r.color.clone() })
                    .collect(),
                gradient_min: cf.gradient_min.as_ref().map(|s| ExportCondFormatStopPayload { kind: s.kind.clone(), value: s.value, color: s.color.clone() }),
                gradient_mid: cf.gradient_mid.as_ref().map(|s| ExportCondFormatStopPayload { kind: s.kind.clone(), value: s.value, color: s.color.clone() }),
                gradient_max: cf.gradient_max.as_ref().map(|s| ExportCondFormatStopPayload { kind: s.kind.clone(), value: s.value, color: s.color.clone() }),
                data_bar_positive: cf.data_bar_positive.clone(),
                data_bar_negative: cf.data_bar_negative.clone(),
                icon_set: cf.icon_set.clone(),
            })
            .collect();
        let dir2 = tempdir().unwrap();
        let mut payload2 = payload.clone();
        payload2.pages[0].visuals[0].cond_formats = reexport_cond_formats;
        let pbip_path2 = save_pbip_project(dir2.path(), &payload2).expect("save pbip 2");
        let reopened2 = open_pbip_project(Path::new(&pbip_path2), None).expect("reopen pbip 2");
        let table_vis2 = reopened2.pages[0].visuals.iter().find(|v| v.id == "vis_table").expect("vis_table 2");
        assert_eq!(table_vis2.conditional_formats.len(), 2);
        let icon2 = table_vis2.conditional_formats.iter().find(|c| c.target == "icon").expect("icone 2");
        assert_eq!(icon2.icon_set.as_deref(), Some("traffic"));
    }

    #[test]
    fn test_build_sort_definition_maps_measure_and_column() {
        let measures = vec![ExportMeasurePayload {
            name: "Total Vendas".into(),
            table_name: "Medidas".into(),
            formula: "1".into(),
            format_string: None,
            display_folder: None,
            description: None,
            lineage_tag: None,
        }];
        let mut vis: ExportVisualPayload = serde_json::from_value(serde_json::json!({
            "id": "v", "visualType": "column", "title": "t", "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0,
            "tableId": "f_Vendas", "xAxisField": "Categoria", "legendField": null, "yAxisFields": ["Total Vendas"],
            "sortField": "Total Vendas", "sortOrder": "desc"
        }))
        .unwrap();
        let sd = build_sort_definition(&vis, &measures).unwrap();
        assert_eq!(sd["sort"][0]["direction"], "Descending");
        assert_eq!(sd["sort"][0]["field"]["Measure"]["Expression"]["SourceRef"]["Entity"], "Medidas");
        assert_eq!(sd["sort"][0]["field"]["Measure"]["Property"], "Total Vendas");
        assert_eq!(sd["isDefaultSort"], false);

        vis.sort_field = Some("d_Produto.Nome".into());
        vis.sort_order = Some("asc".into());
        let sd = build_sort_definition(&vis, &measures).unwrap();
        assert_eq!(sd["sort"][0]["direction"], "Ascending");
        assert_eq!(sd["sort"][0]["field"]["Column"]["Expression"]["SourceRef"]["Entity"], "d_Produto");
        assert_eq!(sd["sort"][0]["field"]["Column"]["Property"], "Nome");

        vis.sort_field = None;
        vis.sort_order = None;
        assert!(build_sort_definition(&vis, &measures).is_none());
    }

    /// v0.10 Rodada 2 (seams H↔G): a hierarquia completa (além do 1º campo) não
    /// pode se perder no round-trip .pbip — drillFields de um gráfico e
    /// matrixRowFields de uma matriz hierárquica viram várias projeções em
    /// Category/Rows, exatamente o formato que a importação da G lê de volta.
    #[test]
    fn test_pbip_round_trip_preserves_drill_hierarchy_beyond_first_field() {
        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Projeto Hierarquia".into(),
            tables: vec![ExportTablePayload { calculation_group: None, 
                name: "f_Vendas".into(),
                is_hidden: Some(false),
                m_script: None,
                columns: vec![
                    ExportColumnPayload {
                        name: "Regiao".into(),
                        data_type: "text".into(),
                        ..Default::default()
                    },
                    ExportColumnPayload {
                        name: "Valor".into(),
                        data_type: "number".into(),
                        ..Default::default()
                    },
                ],
                is_calculated: None,
                calculated_expression: None,
                lineage_tag: None,
                raw_tmdl: None,
            }],
            relationships: vec![],
            measures: vec![ExportMeasurePayload {
                name: "Total".into(),
                table_name: "f_Vendas".into(),
                formula: "SUM(f_Vendas[Valor])".into(),
                format_string: None,
                display_folder: None,
                description: None,
                lineage_tag: None,
            }],
            pages: vec![ExportPagePayload {
                raw_text: None,
                baseline: None,
                imported_visual_ids: vec![],
                id: "pg_1".into(),
                name: "Resumo".into(),
                width: 1280.0,
                height: 720.0,
                filters: vec![],
                raw_json: None,
                visuals: vec![
                    // Gráfico drillável: Categoria -> Produto -> SubProduto (3 níveis).
                    ExportVisualPayload {
                        id: "vis_chart".into(),
                        visual_type: "column".into(),
                        title: "Vendas".into(),
                        x: 0.0,
                        y: 0.0,
                        w: 400.0,
                        h: 300.0,
                        table_id: "f_Vendas".into(),
                        x_axis_field: Some("Regiao".into()),
                        legend_field: None,
                        y_axis_fields: vec!["Total".into()],
                        drill_fields: vec!["Produto".into(), "SubProduto".into()],
                        ..Default::default()
                    },
                    // Matriz hierárquica de 3 níveis (matrixRowFields[0] espelha xAxisField).
                    ExportVisualPayload {
                        id: "vis_matrix".into(),
                        visual_type: "matrix".into(),
                        title: "Matriz".into(),
                        x: 420.0,
                        y: 0.0,
                        w: 400.0,
                        h: 300.0,
                        table_id: "f_Vendas".into(),
                        x_axis_field: Some("Regiao".into()),
                        legend_field: Some("Ano".into()),
                        y_axis_fields: vec!["Total".into()],
                        matrix_row_fields: vec!["Regiao".into(), "Cidade".into(), "Loja".into()],
                        matrix_column_fields: vec!["Ano".into(), "Trimestre".into()],
                        ..Default::default()
                    },
                ],
            }],
            ..Default::default()
        };

        let pbip_path = save_pbip_project(dir.path(), &payload).expect("save pbip");
        let reopened = open_pbip_project(Path::new(&pbip_path), None).expect("reopen pbip");

        let chart = reopened.pages[0].visuals.iter().find(|v| v.id == "vis_chart").expect("chart");
        assert_eq!(chart.category_field.as_deref(), Some("f_Vendas.Regiao"));
        assert_eq!(chart.drill_fields, vec!["f_Vendas.Produto".to_string(), "f_Vendas.SubProduto".to_string()]);

        let matrix = reopened.pages[0].visuals.iter().find(|v| v.id == "vis_matrix").expect("matrix");
        assert_eq!(matrix.category_field.as_deref(), Some("f_Vendas.Regiao"));
        // Os níveis ALÉM do primeiro (Cidade, Loja) não podem se perder.
        assert_eq!(matrix.drill_fields, vec!["f_Vendas.Cidade".to_string(), "f_Vendas.Loja".to_string()]);
        // v0.11 Rodada 2 (Frente I): o mesmo round-trip para as COLUNAS da matriz.
        assert_eq!(matrix.legend_field.as_deref(), Some("f_Vendas.Ano"));
        assert_eq!(matrix.legend_drill_fields, vec!["f_Vendas.Trimestre".to_string()]);
    }

    #[test]
    fn read_bookmarks_accepts_legacy_prismbi_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rep_def_dir = dir.path().join("definition");
        let bm_dir = rep_def_dir.join("bookmarks");
        fs::create_dir_all(&bm_dir).unwrap();
        let bm_json = json!({
            "name": "bm_legacy",
            "displayName": "Legado",
            "explorationState": {
                "activeSection": "pg_1",
                "objects": {
                    "merge": {
                        "prismBiState": {
                            "visualState": { "v1": { "visible": false } },
                            "slicerSelections": { "s1": ["Sul"] }
                        }
                    }
                }
            }
        });
        fs::write(
            bm_dir.join("bm_legacy.bookmark.json"),
            serde_json::to_string_pretty(&bm_json).unwrap(),
        )
        .unwrap();
        let list = read_bookmarks(&rep_def_dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].visual_state, Some(json!({ "v1": { "visible": false } })));
        assert_eq!(list[0].slicer_selections, Some(json!({ "s1": ["Sul"] })));
    }

    #[test]
    fn test_pbip_round_trip_calculation_group_and_roles() {
        // v0.12 Frente A2: write calculationGroup/calculationItem + roles,
        // then re-parse with the import side (`pbi::tmdl`) to prove the
        // round-trip -- same pattern as `test_pbip_round_trip_save_and_reopen`.
        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Projeto CalcGroups".into(),
            tables: vec![ExportTablePayload {
                calculation_group: Some(ExportCalcGroupPayload {
                    precedence: 10,
                    items: vec![
                        ExportCalcItemPayload {
                            name: "YTD".into(),
                            expression: "CALCULATE(SELECTEDMEASURE(), DATESYTD('Date'[Date]))".into(),
                            ordinal: 1,
                            format_string_expression: Some("SELECTEDMEASUREFORMATSTRING()".into()),
                        },
                        ExportCalcItemPayload {
                            name: "Atual".into(),
                            expression: "SELECTEDMEASURE()".into(),
                            ordinal: 0,
                            format_string_expression: None,
                        },
                    ],
                }),
                name: "Time Intelligence".into(),
                is_hidden: Some(false),
                m_script: None,
                columns: vec![ExportColumnPayload {
                    name: "Name".into(),
                    data_type: "text".into(),
                    ..Default::default()
                }],
                is_calculated: None,
                calculated_expression: None,
                lineage_tag: None,
                raw_tmdl: None,
            }],
            relationships: vec![],
            measures: vec![],
            pages: vec![],
            theme_name: None,
            theme_palette: None,
            roles: vec![ExportRolePayload {
                name: "Curitiba".into(),
                model_permission: "read".into(),
                table_permissions: vec![ExportRoleTablePermissionPayload {
                    table: "d_Cliente".into(),
                    filter_expression: "[Cidade] = \"Curitiba\"".into(),
                }],
            }],
            ..Default::default()
        };
        save_pbip_project(dir.path(), &payload).unwrap();

        let sem_dir = dir.path().join("Projeto CalcGroups.SemanticModel");
        let tmdl_path = sem_dir.join("definition").join("tables").join("Time Intelligence.tmdl");
        let content = fs::read_to_string(&tmdl_path).expect("tmdl do grupo de cálculo deve existir");
        let parsed = crate::pbi::tmdl::parse_table_tmdl(&content).expect("tmdl deve parsear");
        let cg = parsed.calculation_group.expect("calculation group deve round-tripar");
        assert_eq!(cg.precedence, 10);
        assert_eq!(cg.items.len(), 2);
        // Writer sorts by ordinal, so "Atual" (ordinal 0) comes first.
        assert_eq!(cg.items[0].name, "Atual");
        assert_eq!(cg.items[1].name, "YTD");
        assert_eq!(cg.items[1].ordinal, 1);
        assert_eq!(cg.items[1].format_string_expression.as_deref(), Some("SELECTEDMEASUREFORMATSTRING()"));

        let role_path = sem_dir.join("definition").join("roles").join("Curitiba.tmdl");
        let role_content = fs::read_to_string(&role_path).expect("tmdl do papel deve existir");
        let role = crate::pbi::tmdl::parse_role_tmdl(&role_content).expect("tmdl de papel deve parsear");
        assert_eq!(role.name, "Curitiba");
        assert_eq!(role.table_permissions.len(), 1);
        assert_eq!(role.table_permissions[0].table, "d_Cliente");
        assert_eq!(role.table_permissions[0].filter_expression, "[Cidade] = \"Curitiba\"");
    }

    /// Bug #2 (v0.12-D): round-trip de ponta a ponta do que o Luis pediu
    /// para verificar — medida nova, relacionamento novo (com a
    /// cardinalidade certa, não o "N:1" padrão), etapa de Power Query nova
    /// (M de uma mescla/merge) e um visual na página, tudo via .pbip real
    /// (TMDL de tabela/partition/relationships + PBIR do report).
    #[test]
    fn test_pbip_round_trip_relationship_cardinality_merge_step_and_visual() {
        let dir = tempdir().unwrap();
        let merge_m = "let\n    Origem = Csv.Document(File.Contents(\"vendas.csv\")),\n    Mesclado = Table.NestedJoin(Origem, {\"ID_Cliente\"}, Clientes, {\"ID_Cliente\"}, \"Clientes\", JoinKind.LeftOuter),\n    Expandido = Table.ExpandTableColumn(Mesclado, \"Clientes\", {\"Nome\"}, {\"Clientes.Nome\"})\nin\n    Expandido";

        let payload = ExportPbipPayload {
            project_name: "Projeto Merge".into(),
            tables: vec![
                ExportTablePayload {
                    calculation_group: None,
                    name: "f_Vendas".into(),
                    is_hidden: Some(false),
                    m_script: Some(merge_m.into()),
                    columns: vec![
                        ExportColumnPayload { name: "ID_Cliente".into(), data_type: "text".into(), ..Default::default() },
                        ExportColumnPayload { name: "Valor".into(), data_type: "currency".into(), ..Default::default() },
                        ExportColumnPayload { name: "Clientes.Nome".into(), data_type: "text".into(), ..Default::default() },
                    ],
                    is_calculated: None,
                    calculated_expression: None,
                    lineage_tag: None,
                    raw_tmdl: None,
                },
                ExportTablePayload {
                    calculation_group: None,
                    name: "d_Cliente".into(),
                    is_hidden: Some(false),
                    m_script: None,
                    columns: vec![
                        ExportColumnPayload { name: "ID_Cliente".into(), data_type: "text".into(), ..Default::default() },
                        ExportColumnPayload { name: "Nome".into(), data_type: "text".into(), ..Default::default() },
                    ],
                    is_calculated: None,
                    calculated_expression: None,
                    lineage_tag: None,
                    raw_tmdl: None,
                },
            ],
            // Relacionamento novo: d_Cliente é o lado "1" (valores únicos
            // de ID_Cliente) e f_Vendas é o lado "N" — bug #2 cobre que
            // essa cardinalidade real ("1:N") precisa sobreviver ao
            // round-trip, não virar o "N:1" padrão do TMDL.
            relationships: vec![ExportRelationshipPayload {
                from_table: "d_Cliente".into(),
                from_column: "ID_Cliente".into(),
                to_table: "f_Vendas".into(),
                to_column: "ID_Cliente".into(),
                cross_filter_direction: "single".into(),
                is_active: true,
                cardinality: Some("1:N".into()),
                lineage_tag: None,
            }],
            measures: vec![ExportMeasurePayload {
                name: "Total Vendas".into(),
                table_name: "f_Vendas".into(),
                formula: "SUM(f_Vendas[Valor])".into(),
                format_string: None,
                display_folder: None,
                description: None,
                lineage_tag: None,
            }],
            pages: vec![ExportPagePayload {
                raw_text: None,
                baseline: None,
                imported_visual_ids: vec![],
                id: "pg_1".into(),
                name: "Resumo".into(),
                width: 1280.0,
                height: 720.0,
                filters: vec![],
                raw_json: None,
                visuals: vec![ExportVisualPayload {
                    id: "vis_1".into(),
                    visual_type: "card".into(),
                    title: "Total".into(),
                    x: 0.0,
                    y: 0.0,
                    w: 200.0,
                    h: 100.0,
                    table_id: "f_Vendas".into(),
                    y_axis_fields: vec!["Total Vendas".into()],
                    ..Default::default()
                }],
            }],
            ..Default::default()
        };

        let pbip_path = save_pbip_project(dir.path(), &payload).expect("save pbip");

        // TMDL da partition tem o M da mescla, não um #table estático.
        let sem_dir = dir.path().join("Projeto Merge.SemanticModel");
        let table_tmdl = fs::read_to_string(sem_dir.join("definition").join("tables").join("f_Vendas.tmdl"))
            .expect("tmdl da tabela deve existir");
        assert!(table_tmdl.contains("Table.NestedJoin"), "M da etapa de mesclagem deve estar na partition");
        assert!(table_tmdl.contains("Table.ExpandTableColumn"));

        // relationships.tmdl grava a cardinalidade real (1:N), não o
        // padrão N:1 que o Power BI assumiria se a linha não existisse.
        let rel_tmdl = fs::read_to_string(sem_dir.join("definition").join("relationships.tmdl"))
            .expect("relationships.tmdl deve existir");
        assert!(rel_tmdl.contains("fromCardinality: one"), "relationships.tmdl:\n{rel_tmdl}");
        assert!(rel_tmdl.contains("toCardinality: many"), "relationships.tmdl:\n{rel_tmdl}");

        // Reabre e confirma que tudo (tabelas, relacionamento com a
        // cardinalidade certa, medida, consulta M, visual) voltou.
        let reopened = open_pbip_project(Path::new(&pbip_path), None).expect("reopen pbip");
        assert_eq!(reopened.tables.len(), 2);
        assert_eq!(reopened.relationships.len(), 1);
        assert_eq!(reopened.relationships[0].from_table, "d_Cliente");
        assert_eq!(reopened.relationships[0].to_table, "f_Vendas");
        assert_eq!(reopened.relationships[0].cardinality, "1:N");
        assert!(reopened.relationships[0].is_active);
        assert_eq!(reopened.tables[0].measures.iter().chain(reopened.tables[1].measures.iter()).count(), 1);
        let pq = reopened.power_query_scripts.iter().find(|s| s.name == "f_Vendas").expect("script M da tabela mesclada");
        assert!(pq.script.contains("Table.NestedJoin"));
        assert_eq!(reopened.pages.len(), 1);
        assert_eq!(reopened.pages[0].visuals.len(), 1);
        assert_eq!(reopened.pages[0].visuals[0].visual_type, "card");
    }

    /// v0.12 Rodada 4 (Frente H): round-trip de `objects.subTotals`/`objects.total`
    /// — grava um nível de linha desligado, um nível de coluna desligado, posição
    /// "Top", rótulo customizado e os dois grand totals desligados; reabre e
    /// confere que tudo volta IGUAL (nomes PBIR: `rowSubtotals`/`columnSubtotals`/
    /// `rowSubtotalsPosition`/`rowSubtotalsLabel` em `subTotals`, `levelSubtotalEnabled`
    /// com `selector.metadata` por nível, `rowTotals`/`columnTotals` em `total`).
    #[test]
    fn test_pbip_round_trip_matrix_subtotals_and_totals() {
        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Projeto Matriz Subtotais".into(),
            tables: vec![ExportTablePayload {
                calculation_group: None,
                name: "fVendas".into(),
                is_hidden: Some(false),
                m_script: None,
                columns: vec![
                    ExportColumnPayload { name: "Regiao".into(), data_type: "text".into(), ..Default::default() },
                    ExportColumnPayload { name: "Cidade".into(), data_type: "text".into(), ..Default::default() },
                ],
                is_calculated: None,
                calculated_expression: None,
                lineage_tag: None,
                raw_tmdl: None,
            }],
            measures: vec![ExportMeasurePayload {
                name: "Total Vendas".into(),
                table_name: "fVendas".into(),
                formula: "SUM(fVendas[Valor])".into(),
                format_string: None,
                display_folder: None,
                description: None,
                lineage_tag: None,
            }],
            pages: vec![ExportPagePayload {
                raw_text: None,
                baseline: None,
                imported_visual_ids: vec![],
                id: "page1".into(),
                name: "Página 1".into(),
                width: 1280.0,
                height: 720.0,
                filters: vec![],
                raw_json: None,
                visuals: vec![ExportVisualPayload {
                    id: "mx1".into(),
                    visual_type: "matrix".into(),
                    title: "Matriz".into(),
                    x: 0.0,
                    y: 0.0,
                    w: 400.0,
                    h: 300.0,
                    table_id: "fVendas".into(),
                    x_axis_field: Some("Regiao".into()),
                    y_axis_fields: vec!["Total Vendas".into()],
                    matrix_row_fields: vec!["Regiao".into(), "Cidade".into()],
                    matrix_row_subtotals_enabled: Some(true),
                    matrix_column_subtotals_enabled: Some(false),
                    matrix_row_subtotals_per_level: vec![true, false],
                    matrix_row_subtotals_position: Some("first".into()),
                    matrix_subtotal_label: Some("Subtotal".into()),
                    matrix_row_totals: Some(true),
                    matrix_column_totals: Some(false),
                    ..Default::default()
                }],
            }],
            ..Default::default()
        };

        let pbip_path = save_pbip_project(dir.path(), &payload).expect("save pbip");
        let visual_json = fs::read_to_string(
            dir.path()
                .join("Projeto Matriz Subtotais.Report")
                .join("definition")
                .join("pages")
                .join("page1")
                .join("visuals")
                .join("mx1")
                .join("visual.json"),
        )
        .expect("visual.json deve existir");
        assert!(visual_json.contains("subTotals"), "visual.json:\n{visual_json}");
        assert!(visual_json.contains("levelSubtotalEnabled"));
        assert!(visual_json.contains("Cidade"), "nível desligado deve referenciar o campo certo");
        assert!(visual_json.contains("rowSubtotalsPosition"));
        assert!(visual_json.contains("Subtotal"), "rótulo customizado deve estar no arquivo");
        // Default (on) grand totals are not written; only the switched-off one is.
        assert!(!visual_json.contains("rowTotals"));
        assert!(visual_json.contains("columnTotals"));

        let reopened = open_pbip_project(Path::new(&pbip_path), None).expect("reopen pbip");
        let v = &reopened.pages[0].visuals[0];
        assert_eq!(v.matrix_row_subtotals_enabled, Some(true));
        assert_eq!(v.matrix_column_subtotals_enabled, Some(false));
        assert_eq!(v.matrix_row_subtotals_per_level, vec![true, false]);
        assert_eq!(v.matrix_row_subtotals_position.as_deref(), Some("Top"));
        assert_eq!(v.matrix_subtotal_label.as_deref(), Some("Subtotal"));
        // Grand total left on is not written, so it reads back as unset (= on).
        assert_eq!(v.matrix_row_totals, None);
        assert_eq!(v.matrix_column_totals, Some(false));
    }

    /// Review item 3: measure the PBIR (Report) side with a REAL page/visual
    /// from the Rhino project. `page.json` has a `displayArea.verticalAlignment`
    /// object VetroBI's `Page` type never models; `visual.json` (a card) has
    /// `objects.referenceLabelLayout`, which VetroBI's `Visual` type also
    /// never models. Both must survive an unchanged export because
    /// `save_pbip_project` merges onto `json_object_at(raw_json, ...)`
    /// instead of starting from an empty map (see `ExportPagePayload::raw_json`/
    /// `ExportVisualPayload::raw_json` and the `json_object_at` call sites).
    #[test]
    fn test_pbir_roundtrip_preserves_properties_vetrobi_does_not_model() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pbir_roundtrip");
        let page_raw: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(fixtures.join("page_with_display_area.json")).unwrap(),
        )
        .unwrap();
        let visual_raw: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(fixtures.join("visual_card_with_reference_label.json")).unwrap(),
        )
        .unwrap();
        assert!(page_raw["objects"]["displayArea"][0]["properties"]["verticalAlignment"].is_object());
        assert!(visual_raw["visual"]["objects"]["referenceLabelLayout"].is_array());

        let dir = tempdir().unwrap();
        let payload = ExportPbipPayload {
            project_name: "Proj PBIR".into(),
            pages: vec![ExportPagePayload {
                raw_text: None,
                baseline: None,
                imported_visual_ids: vec![],
                id: "4ab2561a78a4c796bbbf".into(),
                name: "DRE".into(),
                width: 1920.0,
                height: 3500.0,
                filters: vec![],
                raw_json: Some(page_raw.clone()),
                visuals: vec![ExportVisualPayload {
                    id: "0b73e0a4f5f2247b6f4e".into(),
                    visual_type: "card".into(),
                    title: String::new(),
                    table_id: "Medidas".into(),
                    y_axis_fields: vec!["Imposto Simples".into(), "Comissão".into()],
                    raw_json: Some(visual_raw.clone()),
                    ..Default::default()
                }],
            }],
            ..Default::default()
        };

        save_pbip_project(dir.path(), &payload).expect("save pbip");
        let page_out = fs::read_to_string(
            dir.path()
                .join("Proj PBIR.Report")
                .join("definition")
                .join("pages")
                .join("4ab2561a78a4c796bbbf")
                .join("page.json"),
        )
        .expect("page.json deve existir");
        let visual_out = fs::read_to_string(
            dir.path()
                .join("Proj PBIR.Report")
                .join("definition")
                .join("pages")
                .join("4ab2561a78a4c796bbbf")
                .join("visuals")
                .join("0b73e0a4f5f2247b6f4e")
                .join("visual.json"),
        )
        .expect("visual.json deve existir");

        let page_out_json: serde_json::Value = serde_json::from_str(&page_out).unwrap();
        let visual_out_json: serde_json::Value = serde_json::from_str(&visual_out).unwrap();

        assert!(
            page_out_json["objects"]["displayArea"][0]["properties"]["verticalAlignment"]["expr"]["Literal"]
                ["Value"]
                == "'Middle'",
            "page.json perdeu displayArea.verticalAlignment (propriedade que o VetroBI não modela):\n{page_out}"
        );
        assert!(
            visual_out_json["visual"]["objects"]["referenceLabelLayout"][0]["properties"]["position"]["expr"]
                ["Literal"]["Value"]
                == "'below'",
            "visual.json perdeu objects.referenceLabelLayout (propriedade que o VetroBI não modela):\n{visual_out}"
        );
        // Também confirma que os campos que o VetroBI SABE editar continuam corretos.
        assert_eq!(visual_out_json["visual"]["visualType"], "cardVisual");
    }
}
