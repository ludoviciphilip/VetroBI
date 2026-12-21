//! v0.13 Rodada 2, Frente D (docs/V013.md §D): exportação de visual
//! (CSV/XLSX dos dados agregados, PNG do visual) e PDF do relatório.
//!
//! Decisão de arquitetura: os dados que chegam a `export_visual_csv`/
//! `export_visual_xlsx` já vêm FILTRADOS e AGREGADOS do frontend — a
//! mesma consulta nativa que desenha o visual na tela (filtro de página,
//! de relatório, segmentadores, filtro cruzado e drill já resolvidos
//! pelo `VisualCard`/`useVisualDrill`, ver `queryVisualNative`/
//! `queryTableNative`). Este módulo não repete a lógica de filtro em
//! Rust: só grava o arquivo no formato pedido, com os TIPOS que o
//! frontend já conhece (uma medida numérica não pode virar texto no
//! xlsx, e uma data não pode virar um número puro). Isso evita duas
//! implementações divergentes do "visual mostra isso" (uma em Rust,
//! outra em TS) para o mesmo recurso.
//!
//! PNG chega como bytes já renderizados pelo frontend (ECharts
//! `getDataURL`/`renderToSVG` para gráficos; `html-to-image` para
//! visuais HTML — tabela, cartão, matriz) e só é persistido aqui
//! (`save_binary`), pelo mesmo motivo do `save_text_file` já existente:
//! `<a download>`/Blob URL não funcionam dentro do webview do Tauri.
//!
//! PDF: montado AQUI a partir de uma lista de PNGs (uma por página do
//! relatório, já renderizados em alta resolução pelo frontend) com a
//! crate `printpdf` (MIT, puro Rust). Essa escolha — "renderizar cada
//! página para imagem e montar o PDF no Rust", uma das duas abordagens
//! sugeridas no contrato — evita depender de um motor de render headless
//! externo (Chromium/wkhtmltopdf) que não está disponível de forma
//! confiável neste ambiente (WebKitGTK no Linux não tem um modo
//! `--headless` com DPI controlável como o Chromium), e mantém o PDF
//! disponível também na CLI SE um dia a GUI puder renderizar páginas
//! sem janela — ver `docs/CLI.md` para o porquê de hoje isso não valer
//! para `vetrobi export --pdf` (precisa da janela real para o ECharts
//! desenhar).

use printpdf::{
    ColorBits, ColorSpace, Image, ImageTransform, ImageXObject, Mm, PdfDocument, Px,
};
use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::path::Path;

fn ensure_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("falha ao criar '{}': {e}", parent.display()))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------
// CSV / XLSX dos dados do visual
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportColumn {
    pub name: String,
    /// "number" | "date" | "text" | "bool" — decide o tipo de célula no
    /// xlsx (RFC4180 em si não tem tipos, mas a ORDEM/ESCAPE do CSV usa
    /// o mesmo modelo de coluna).
    pub data_type: String,
    /// Formato de número do Excel (medida), ex. `"#,##0.00"` ou `"0.0%"`.
    /// Só usado quando `data_type == "number"`.
    #[serde(default)]
    pub num_format: Option<String>,
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn cell_to_text(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => String::new(),
        JsonValue::String(s) => s.clone(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// CSV dos dados AGREGADOS que o visual mostra (ver doc do módulo).
/// Separador `,`, aspas só quando necessário (RFC4180). Devolve o número
/// de linhas (sem contar o cabeçalho) gravadas.
pub fn export_visual_csv(
    columns: &[ExportColumn],
    rows: &[Vec<JsonValue>],
    output: &Path,
) -> Result<usize, String> {
    ensure_parent(output)?;
    let mut out = String::new();
    out.push_str(
        &columns
            .iter()
            .map(|c| csv_escape(&c.name))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push('\n');
    for row in rows {
        let line = row
            .iter()
            .map(|v| csv_escape(&cell_to_text(v)))
            .collect::<Vec<_>>()
            .join(",");
        out.push_str(&line);
        out.push('\n');
    }
    std::fs::write(output, out).map_err(|e| format!("falha ao gravar '{}': {e}", output.display()))?;
    Ok(rows.len())
}

/// XLSX com os tipos certos (número, data, texto) e o formato de número
/// da medida — ver doc do módulo para por que os tipos vêm do frontend
/// em vez de inferidos do JSON puro (igual no espírito ao `export_xlsx`
/// da CLI em `cli/export.rs`, frente C, mas com tipagem explícita).
pub fn export_visual_xlsx(
    columns: &[ExportColumn],
    rows: &[Vec<JsonValue>],
    output: &Path,
) -> Result<usize, String> {
    use rust_xlsxwriter::{Format, Workbook};

    ensure_parent(output)?;
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    let header_fmt = Format::new().set_bold();
    for (col_idx, col) in columns.iter().enumerate() {
        sheet
            .write_string_with_format(0, col_idx as u16, &col.name, &header_fmt)
            .map_err(|e| format!("falha ao escrever cabeçalho xlsx: {e}"))?;
    }
    write_data_rows(sheet, columns, rows, 1, None)?;
    workbook
        .save(output)
        .map_err(|e| format!("falha ao gravar '{}': {e}", output.display()))?;
    Ok(rows.len())
}

/// v0.14 Rodada 1, Frente I (docs/V014.md §I): extensão do contrato para a
/// exportação da MATRIZ hierárquica — cabeçalho de colunas multinível com
/// células MESCLADAS (igual à tela) e linhas de subtotal/total em NEGRITO.
/// Célula de cabeçalho a mesclar: coordenadas relativas às colunas de VALOR
/// (depois das `row_level_column_count` colunas de nível de linha, sempre
/// texto). Quando `header_cells` está vazio (matriz sem N níveis nas
/// colunas), o cabeçalho cai no caminho simples (uma linha, `column.name`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixHeaderCell {
    pub row_idx: u32,
    pub col_idx: u16,
    pub row_span: u32,
    pub col_span: u16,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixRowMeta {
    /// Profundidade do nível (0 = topo); -1 = linha de Total geral.
    pub level: i32,
    /// Subtotal/Total geral: negrito.
    pub bold: bool,
}

fn write_data_rows(
    sheet: &mut rust_xlsxwriter::Worksheet,
    columns: &[ExportColumn],
    rows: &[Vec<JsonValue>],
    start_row: u32,
    bold_rows: Option<&[bool]>,
) -> Result<(), String> {
    use rust_xlsxwriter::{ExcelDateTime, Format};

    let bold_fmt = Format::new().set_bold();
    let number_formats: Vec<Option<Format>> = columns
        .iter()
        .map(|c| c.num_format.as_ref().map(|f| Format::new().set_num_format(f.as_str())))
        .collect();
    let bold_number_formats: Vec<Option<Format>> = columns
        .iter()
        .map(|c| {
            let mut fmt = Format::new().set_bold();
            if let Some(nf) = c.num_format.as_ref() {
                fmt = fmt.set_num_format(nf.as_str());
            }
            Some(fmt)
        })
        .collect();
    let date_format = Format::new().set_num_format("yyyy-mm-dd");
    let datetime_format = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss");

    for (row_idx, row) in rows.iter().enumerate() {
        let cell_row = start_row + row_idx as u32;
        let is_bold = bold_rows.and_then(|b| b.get(row_idx)).copied().unwrap_or(false);
        for (col_idx, col) in columns.iter().enumerate() {
            let cell_col = col_idx as u16;
            let value = row.get(col_idx).cloned().unwrap_or(JsonValue::Null);
            match (col.data_type.as_str(), &value) {
                (_, JsonValue::Null) => {
                    if is_bold {
                        sheet
                            .write_blank(cell_row, cell_col, &bold_fmt)
                            .map_err(|e| format!("falha ao escrever célula em branco xlsx: {e}"))?;
                    }
                }
                ("number", JsonValue::Number(n)) => {
                    let v = n.as_f64().unwrap_or(0.0);
                    let fmt = if is_bold { &bold_number_formats[col_idx] } else { &number_formats[col_idx] };
                    let res = match fmt {
                        Some(f) => sheet.write_number_with_format(cell_row, cell_col, v, f),
                        None if is_bold => sheet.write_number_with_format(cell_row, cell_col, v, &bold_fmt),
                        None => sheet.write_number(cell_row, cell_col, v),
                    };
                    res.map_err(|e| format!("falha ao escrever número xlsx: {e}"))?;
                }
                ("date", JsonValue::String(s)) => {
                    let dfmt = if is_bold { &bold_fmt } else { &date_format };
                    let dtfmt = if is_bold { &bold_fmt } else { &datetime_format };
                    let wrote = if let Ok(dt) =
                        chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
                    {
                        ExcelDateTime::from_ymd(dt.date().year() as u16, dt.date().month() as u8, dt.date().day() as u8)
                            .ok()
                            .and_then(|edt| {
                                edt.and_hms(dt.time().hour() as u16, dt.time().minute() as u8, dt.time().second() as f64).ok()
                            })
                            .and_then(|edt| {
                                sheet.write_datetime_with_format(cell_row, cell_col, edt, dtfmt).ok()
                            })
                            .is_some()
                    } else if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                        ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)
                            .ok()
                            .and_then(|edt| {
                                sheet.write_datetime_with_format(cell_row, cell_col, edt, dfmt).ok()
                            })
                            .is_some()
                    } else {
                        false
                    };
                    if !wrote {
                        let res = if is_bold {
                            sheet.write_string_with_format(cell_row, cell_col, s, &bold_fmt)
                        } else {
                            sheet.write_string(cell_row, cell_col, s)
                        };
                        res.map_err(|e| format!("falha ao escrever texto xlsx: {e}"))?;
                    }
                }
                ("bool", JsonValue::Bool(b)) => {
                    sheet
                        .write_boolean(cell_row, cell_col, *b)
                        .map_err(|e| format!("falha ao escrever booleano xlsx: {e}"))?;
                }
                _ => {
                    let text = cell_to_text(&value);
                    let res = if is_bold {
                        sheet.write_string_with_format(cell_row, cell_col, &text, &bold_fmt)
                    } else {
                        sheet.write_string(cell_row, cell_col, &text)
                    };
                    res.map_err(|e| format!("falha ao escrever texto xlsx: {e}"))?;
                }
            }
        }
    }
    Ok(())
}

/// XLSX da MATRIZ hierárquica (v0.14 Rodada 1, Frente I): cabeçalho de
/// colunas multinível com células MESCLADAS (`header_cells`, coordenadas
/// relativas às colunas de valor) e linhas de subtotal/Total geral em
/// NEGRITO (`row_meta[].bold`) — mesma estrutura que `HierarchicalMatrix`
/// desenha na tela (`buildMatrixGrid`/`buildExportFromMatrix` no frontend).
///
/// Agrupamento do Excel (outline) por nível de linha, cotado no contrato
/// (`docs/V014.md` §I.2), NÃO foi implementado: o `rust_xlsxwriter` 0.80
/// não expõe uma API de outline/agrupamento de linha (checado no código-
/// fonte da crate) — ver relatório da rodada.
pub fn export_matrix_xlsx(
    columns: &[ExportColumn],
    rows: &[Vec<JsonValue>],
    header_cells: &[MatrixHeaderCell],
    header_row_count: u32,
    row_meta: &[MatrixRowMeta],
    row_level_column_count: u16,
    output: &Path,
) -> Result<usize, String> {
    use rust_xlsxwriter::{Format, Workbook};

    ensure_parent(output)?;
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    let header_fmt = Format::new().set_bold();

    // Colunas de NÍVEL de linha: cabeçalho mesclado verticalmente até o fundo
    // do cabeçalho (igual a um nível recolhido na matriz da tela).
    for col_idx in 0..row_level_column_count {
        let name = &columns[col_idx as usize].name;
        if header_row_count > 1 {
            sheet
                .merge_range(0, col_idx, header_row_count - 1, col_idx, name, &header_fmt)
                .map_err(|e| format!("falha ao mesclar cabeçalho de nível xlsx: {e}"))?;
        } else {
            sheet
                .write_string_with_format(0, col_idx, name, &header_fmt)
                .map_err(|e| format!("falha ao escrever cabeçalho de nível xlsx: {e}"))?;
        }
    }

    if header_cells.is_empty() {
        // Sem N níveis nas colunas: cabeçalho simples, uma linha.
        for col_idx in row_level_column_count..columns.len() as u16 {
            sheet
                .write_string_with_format(0, col_idx, &columns[col_idx as usize].name, &header_fmt)
                .map_err(|e| format!("falha ao escrever cabeçalho xlsx: {e}"))?;
        }
    } else {
        for cell in header_cells {
            let first_row = cell.row_idx;
            let first_col = row_level_column_count + cell.col_idx;
            let last_row = first_row + cell.row_span - 1;
            let last_col = first_col + cell.col_span - 1;
            if first_row == last_row && first_col == last_col {
                sheet
                    .write_string_with_format(first_row, first_col, &cell.label, &header_fmt)
                    .map_err(|e| format!("falha ao escrever cabeçalho de coluna xlsx: {e}"))?;
            } else {
                sheet
                    .merge_range(first_row, first_col, last_row, last_col, &cell.label, &header_fmt)
                    .map_err(|e| format!("falha ao mesclar cabeçalho de coluna xlsx: {e}"))?;
            }
        }
    }

    let bold_rows: Vec<bool> = row_meta.iter().map(|m| m.bold).collect();
    write_data_rows(sheet, columns, rows, header_row_count, Some(&bold_rows))?;

    workbook
        .save(output)
        .map_err(|e| format!("falha ao gravar '{}': {e}", output.display()))?;
    Ok(rows.len())
}



// ---------------------------------------------------------------------
// PNG de um visual (grava bytes já renderizados)
// ---------------------------------------------------------------------

/// Grava bytes arbitrários (PNG de um visual) num caminho absoluto já
/// escolhido pelo diálogo nativo de salvar (par de `save_text_file` para
/// conteúdo binário — ver regra dura: nada de `<a download>`/Blob URL
/// dentro do webview do Tauri).
pub fn save_binary(output: &Path, bytes: &[u8]) -> Result<(), String> {
    ensure_parent(output)?;
    std::fs::write(output, bytes).map_err(|e| format!("falha ao gravar '{}': {e}", output.display()))
}

// ---------------------------------------------------------------------
// PDF do relatório (uma página por folha)
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPageInput {
    /// PNG já renderizado da página do relatório (2x), em bytes crus.
    pub png_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PdfPageSize {
    /// 16:9 — o tamanho de tela do relatório (slide widescreen, 338,67 x
    /// 190,5 mm, igual ao PowerPoint widescreen).
    Widescreen,
    /// A4 paisagem (297 x 210 mm).
    A4Landscape,
}

impl PdfPageSize {
    fn dims_mm(self) -> (f32, f32) {
        match self {
            PdfPageSize::Widescreen => (338.67, 190.5),
            PdfPageSize::A4Landscape => (297.0, 210.0),
        }
    }
}

/// Monta um PDF multipágina (uma página do relatório por folha) a partir
/// de PNGs já renderizados no frontend — ver doc do módulo para a
/// justificativa da abordagem. Cada imagem é decodificada e colocada
/// centrada na folha, mantendo a proporção (sem cortar nem distorcer).
/// Devolve o número de páginas gravadas.
pub fn export_report_pdf(
    pages: &[PdfPageInput],
    output: &Path,
    page_size: PdfPageSize,
) -> Result<usize, String> {
    if pages.is_empty() {
        return Err("nenhuma página para exportar.".to_string());
    }
    ensure_parent(output)?;
    let (page_w_mm, page_h_mm) = page_size.dims_mm();

    let (doc, first_page_idx, first_layer_idx) =
        PdfDocument::new("Relatório VetroBI", Mm(page_w_mm), Mm(page_h_mm), "Camada 1");

    for (idx, page) in pages.iter().enumerate() {
        let decoded = image::load_from_memory(&page.png_bytes)
            .map_err(|e| format!("PNG inválido na página {}: {e}", idx + 1))?
            .to_rgb8();
        let (px_w, px_h) = (decoded.width(), decoded.height());
        let image_xobject = ImageXObject {
            width: Px(px_w as usize),
            height: Px(px_h as usize),
            color_space: ColorSpace::Rgb,
            bits_per_component: ColorBits::Bit8,
            interpolate: true,
            image_data: decoded.into_raw(),
            image_filter: None,
            clipping_bbox: None,
            smask: None,
        };
        let pdf_image = Image::from(image_xobject);

        let (page_idx, layer_idx) = if idx == 0 {
            (first_page_idx, first_layer_idx)
        } else {
            doc.add_page(Mm(page_w_mm), Mm(page_h_mm), format!("Camada {}", idx + 1))
        };
        let layer = doc.get_page(page_idx).get_layer(layer_idx);

        // Escala para caber na folha inteira sem distorcer, com margem
        // zero (full-bleed) — a resolução 2x do frontend já evita
        // pixelização nessa escala.
        let image_aspect = px_w as f64 / px_h as f64;
        let page_aspect = page_w_mm as f64 / page_h_mm as f64;
        let (fit_w_mm, fit_h_mm) = if image_aspect > page_aspect {
            (page_w_mm as f64, page_w_mm as f64 / image_aspect)
        } else {
            (page_h_mm as f64 * image_aspect, page_h_mm as f64)
        };
        // printpdf escala a partir dos DPI "nativos" da imagem (300 por
        // padrão); converte para fator de escala absoluto em mm.
        const DEFAULT_DPI: f64 = 300.0;
        let native_w_mm = px_w as f64 / DEFAULT_DPI * 25.4;
        let native_h_mm = px_h as f64 / DEFAULT_DPI * 25.4;
        let scale_x = (fit_w_mm / native_w_mm) as f32;
        let scale_y = (fit_h_mm / native_h_mm) as f32;
        let translate_x = (page_w_mm as f64 - fit_w_mm) / 2.0;
        let translate_y = (page_h_mm as f64 - fit_h_mm) / 2.0;

        pdf_image.add_to_layer(
            layer,
            ImageTransform {
                translate_x: Some(Mm(translate_x as f32)),
                translate_y: Some(Mm(translate_y as f32)),
                scale_x: Some(scale_x),
                scale_y: Some(scale_y),
                ..Default::default()
            },
        );
    }

    let file = std::fs::File::create(output)
        .map_err(|e| format!("falha ao criar '{}': {e}", output.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    doc.save(&mut writer)
        .map_err(|e| format!("falha ao gravar PDF '{}': {e}", output.display()))?;
    Ok(pages.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn solid_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut img = image::RgbImage::new(width, height);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgb(rgb);
        }
        let mut bytes: Vec<u8> = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn csv_escapes_and_counts_rows() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("out.csv");
        let columns = vec![
            ExportColumn { name: "Categoria".into(), data_type: "text".into(), num_format: None },
            ExportColumn { name: "Vendas".into(), data_type: "number".into(), num_format: None },
        ];
        let rows = vec![
            vec![JsonValue::String("Café, Ltda".into()), JsonValue::from(1021266.2)],
            vec![JsonValue::Null, JsonValue::from(5)],
        ];
        let n = export_visual_csv(&columns, &rows, &path).unwrap();
        assert_eq!(n, 2);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("Categoria,Vendas\n"));
        assert!(text.contains("\"Café, Ltda\",1021266.2"));
    }

    #[test]
    fn xlsx_round_trips_types_and_number_format() {
        use calamine::{open_workbook_auto, Data, Reader};

        let dir = tempdir().unwrap();
        let path = dir.path().join("out.xlsx");
        let columns = vec![
            ExportColumn { name: "Mês".into(), data_type: "date".into(), num_format: None },
            ExportColumn {
                name: "Faturamento".into(),
                data_type: "number".into(),
                num_format: Some("#,##0.00".into()),
            },
            ExportColumn { name: "Cliente".into(), data_type: "text".into(), num_format: None },
        ];
        let rows = vec![
            vec![
                JsonValue::String("2026-01-01".into()),
                JsonValue::from(1021266.2),
                JsonValue::String("Rhino".into()),
            ],
            vec![JsonValue::Null, JsonValue::from(0), JsonValue::String("—".into())],
        ];
        let n = export_visual_xlsx(&columns, &rows, &path).unwrap();
        assert_eq!(n, 2);

        let mut wb: calamine::Sheets<_> = open_workbook_auto(&path).unwrap();
        let sheet = wb.worksheet_range_at(0).unwrap().unwrap();
        assert_eq!(sheet.get_value((0, 0)), Some(&Data::String("Mês".into())));
        assert_eq!(sheet.get_value((0, 1)), Some(&Data::String("Faturamento".into())));
        // Linha 1 (0-indexed, após o cabeçalho): data e número reais, não texto.
        match sheet.get_value((1, 0)) {
            Some(Data::DateTime(_)) | Some(Data::Float(_)) => {}
            other => panic!("esperava data/serial, achei {other:?}"),
        }
        match sheet.get_value((1, 1)) {
            Some(Data::Float(v)) => assert!((*v - 1021266.2).abs() < 0.001),
            other => panic!("esperava número, achei {other:?}"),
        }
        assert_eq!(sheet.get_value((1, 2)), Some(&Data::String("Rhino".into())));
    }

    #[test]
    fn pdf_has_one_page_per_input_with_correct_order() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("out.pdf");
        let pages = vec![
            PdfPageInput { png_bytes: solid_png(200, 100, [255, 0, 0]) },
            PdfPageInput { png_bytes: solid_png(100, 200, [0, 255, 0]) },
            PdfPageInput { png_bytes: solid_png(160, 90, [0, 0, 255]) },
        ];
        let n = export_report_pdf(&pages, &path, PdfPageSize::Widescreen).unwrap();
        assert_eq!(n, 3);

        let doc = lopdf::Document::load(&path).unwrap();
        let page_ids = doc.get_pages();
        assert_eq!(page_ids.len(), 3, "o PDF deve ter exatamente 3 páginas, uma por entrada");

        // Cada página deve ter um XObject de imagem embutido (prova de
        // que a imagem foi realmente colocada, não só uma folha em branco).
        for (_num, obj_id) in page_ids {
            let page_dict = doc.get_object(obj_id).unwrap().as_dict().unwrap();
            let resources_obj = page_dict.get(b"Resources").unwrap();
            let resources = match resources_obj.as_reference() {
                Ok(ref_id) => doc.get_object(ref_id).unwrap().as_dict().unwrap().clone(),
                Err(_) => resources_obj.as_dict().unwrap().clone(),
            };
            let xobjects_obj = resources.get(b"XObject").unwrap();
            let xobjects = match xobjects_obj.as_reference() {
                Ok(ref_id) => doc.get_object(ref_id).unwrap().as_dict().unwrap().clone(),
                Err(_) => xobjects_obj.as_dict().unwrap().clone(),
            };
            assert!(!xobjects.is_empty(), "página sem XObject de imagem");
        }
    }

    #[test]
    fn pdf_rejects_empty_page_list() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("out.pdf");
        assert!(export_report_pdf(&[], &path, PdfPageSize::A4Landscape).is_err());
    }

    // -------------------------------------------------------------------
    // v0.14 Rodada 1, Frente I: exportação da matriz hierárquica (xlsx)
    // -------------------------------------------------------------------

    #[test]
    fn matrix_xlsx_without_pivot_columns_bolds_subtotal_rows() {
        use calamine::{open_workbook_auto, Data, Reader};

        let dir = tempdir().unwrap();
        let path = dir.path().join("matrix.xlsx");
        // "Ano" (nível de linha) + 2 colunas de valor ("Norte", "Sul") + "Total".
        let columns = vec![
            ExportColumn { name: "Ano".into(), data_type: "text".into(), num_format: None },
            ExportColumn { name: "Norte".into(), data_type: "number".into(), num_format: Some("#,##0".into()) },
            ExportColumn { name: "Sul".into(), data_type: "number".into(), num_format: Some("#,##0".into()) },
            ExportColumn { name: "Total".into(), data_type: "number".into(), num_format: Some("#,##0".into()) },
        ];
        let rows = vec![
            vec![JsonValue::String("2024".into()), JsonValue::from(10), JsonValue::from(20), JsonValue::from(30)],
            vec![JsonValue::String("2025".into()), JsonValue::from(5), JsonValue::from(7), JsonValue::from(12)],
        ];
        // Linha 1 (2025) é a única folha "normal"; linha 0 (2024) e a de
        // Total geral (que o chamador acrescenta) ficam em negrito.
        let row_meta = vec![
            MatrixRowMeta { level: 0, bold: false },
            MatrixRowMeta { level: -1, bold: true },
        ];
        let n = export_matrix_xlsx(&columns, &rows, &[], 1, &row_meta, 1, &path).unwrap();
        assert_eq!(n, 2);

        let mut wb: calamine::Sheets<_> = open_workbook_auto(&path).unwrap();
        let sheet = wb.worksheet_range_at(0).unwrap().unwrap();
        assert_eq!(sheet.get_value((0, 0)), Some(&Data::String("Ano".into())));
        assert_eq!(sheet.get_value((1, 0)), Some(&Data::String("2024".into())));
        assert_eq!(sheet.get_value((2, 3)), Some(&Data::Float(12.0)));

        // Confirma NEGRITO na linha do "Total geral" (índice 2 na planilha:
        // linha 0 = cabeçalho, 1 = 2024, 2 = Total geral), e SEM negrito na
        // linha 2024 comum.
        let mut wb2: calamine::Xlsx<_> = calamine::open_workbook(&path).unwrap();
        let sheet_name = wb2.sheet_names()[0].clone();
        let styles = wb2.worksheet_style(&sheet_name).unwrap();
        let bold_total = styles.get((2, 0)).and_then(|s| s.font.as_ref()).map(|f| f.is_bold()).unwrap_or(false);
        let bold_2024 = styles.get((1, 0)).and_then(|s| s.font.as_ref()).map(|f| f.is_bold()).unwrap_or(false);
        assert!(bold_total, "linha de Total geral deveria estar em negrito");
        assert!(!bold_2024, "linha normal (2024) não deveria estar em negrito");
    }

    #[test]
    fn matrix_xlsx_merges_multilevel_column_headers() {
        use calamine::{open_workbook, Reader, Xlsx};

        let dir = tempdir().unwrap();
        let path = dir.path().join("matrix_pivot.xlsx");
        // 1 nível de linha ("Vendedor") + 2 colunas de valor (folhas de "2024 › Jan", "2024 › Fev").
        let columns = vec![
            ExportColumn { name: "Vendedor".into(), data_type: "text".into(), num_format: None },
            ExportColumn { name: "2024 › Jan".into(), data_type: "number".into(), num_format: None },
            ExportColumn { name: "2024 › Fev".into(), data_type: "number".into(), num_format: None },
        ];
        let rows = vec![vec![JsonValue::String("Ana".into()), JsonValue::from(1), JsonValue::from(2)]];
        // Cabeçalho de 2 linhas: linha 0 = "2024" mesclado nas 2 colunas de
        // valor; linha 1 = "Jan"/"Fev" cada numa coluna.
        let header_cells = vec![
            MatrixHeaderCell { row_idx: 0, col_idx: 0, row_span: 1, col_span: 2, label: "2024".into() },
            MatrixHeaderCell { row_idx: 1, col_idx: 0, row_span: 1, col_span: 1, label: "Jan".into() },
            MatrixHeaderCell { row_idx: 1, col_idx: 1, row_span: 1, col_span: 1, label: "Fev".into() },
        ];
        let row_meta = vec![MatrixRowMeta { level: 0, bold: false }];
        let n = export_matrix_xlsx(&columns, &rows, &header_cells, 2, &row_meta, 1, &path).unwrap();
        assert_eq!(n, 1);

        let mut wb: Xlsx<_> = open_workbook(&path).unwrap();
        let merges = wb.merge_cells_by_sheet_name(&wb.sheet_names()[0].clone()).unwrap();
        // 1 merge pela coluna de nível "Vendedor" (2 linhas de cabeçalho) + 1
        // merge pelo grupo "2024" (2 colunas de valor) = 2 merges; os
        // cabeçalhos "Jan"/"Fev" são 1x1 e não entram como merge.
        assert_eq!(merges.len(), 2, "esperava 2 regiões mescladas: nível 'Vendedor' e grupo '2024'");
    }
}
