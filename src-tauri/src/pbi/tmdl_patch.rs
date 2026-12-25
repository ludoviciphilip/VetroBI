//! Fix (v0.14 lossless .pbip export): "Exportar .pbip" used to regenerate
//! every table/measure/relationship TMDL file FROM SCRATCH out of the
//! lossy, UI-level `Export*Payload` structs, silently dropping everything
//! Power BI Desktop writes that VetroBI doesn't model: `sourceColumn`,
//! `lineageTag`, `summarizeBy`, the exact `dataType` token (`int64`/
//! `decimal` collapsed into `double`), free-form `annotation` lines, and
//! even most of `model.tmdl` (a real project's 697-byte file became 73
//! bytes). The M partition's ORIGINAL path (`\\tsclient\...`, `C:\...`)
//! was also at risk of being replaced by the Linux-resolved runtime path.
//!
//! Approach chosen (documented per the brief): keep the raw TMDL text of
//! each table/measure/relationship/model file exactly as imported
//! (`PbiTableMeta::raw_tmdl`, `PbiProjectSummary::model_tmdl_raw`/
//! `relationships_tmdl_raw`), carried end-to-end through the export
//! payload. On export, this module diffs the current (possibly edited)
//! payload against a FRESH re-parse of that original text and rewrites
//! ONLY the TMDL lines that actually changed, leaving everything else —
//! including line endings (CRLF) and tab indentation — byte-identical.
//! New objects (columns/measures/relationships created in VetroBI, or any
//! table with no `raw_tmdl` at all — brand-new table, or a project saved
//! before this fix) fall back to generating fresh TMDL with the metadata
//! Power BI Desktop itself would write (see `new_column_block`/
//! `new_measure_block`), confirmed against:
//!   - TMDL grammar/property names: Microsoft Learn, "TMDL overview"
//!     (<https://learn.microsoft.com/analysis-services/tmdl/tmdl-overview>)
//!     and the TOM `Column`/`Measure`/`Partition` property reference.
//!   - Concrete defaults (`summarizeBy: sum` for numeric columns, `none`
//!     for text/date; `annotation SummarizationSetBy = Automatic`;
//!     `annotation UnderlyingDateTimeDataType = Date` on `dateTime`
//!     columns; `annotation PBI_FormatHint = {"currencyCulture":"pt-BR"}`
//!     on a currency column): taken verbatim from a REAL Power BI Desktop
//!     export of the Rhino sample project (`tests/fixtures/pbip_roundtrip/`
//!     in this crate, sanitized copy of the project the bug was found in).
//!
//! This module intentionally works on lines-with-terminators
//! (`str::split_inclusive('\n')`) instead of `str::lines()`, so untouched
//! regions (including their `\r\n`/`\n` and leading tabs) are copied out
//! byte-for-byte.

use crate::pbi::pbip_writer::{
    map_bi_type_to_tmdl, quote_tmdl_ident, ExportColumnPayload, ExportMeasurePayload,
    ExportRelationshipPayload, ExportTablePayload,
};
use crate::pbi::tmdl::{self, split_tmdl_assignment, unquote_tmdl_name};
use crate::pbi::{PbiColumnMeta, PbiMeasureMeta};

fn line_core(line: &str) -> &str {
    line.trim_end_matches(['\n', '\r'])
}

fn indent_of(line: &str) -> usize {
    tmdl::leading_indent(line_core(line))
}

fn line_ending_of(raw: &str) -> &'static str {
    if raw.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Finds a top-level (indent 1) declaration block (`column `, `measure `,
/// `partition `) by name. Returns `(start_idx, end_idx_exclusive, indent)`.
fn find_block(lines: &[&str], keyword: &str, name: &str) -> Option<(usize, usize, usize)> {
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line_core(line).trim();
        if let Some(after) = trimmed.strip_prefix(keyword) {
            let (raw_name, _rhs) = split_tmdl_assignment(after);
            if unquote_tmdl_name(raw_name) == name {
                let indent = indent_of(line);
                let end = block_end(lines, i, indent);
                return Some((i, end, indent));
            }
        }
    }
    None
}

fn block_end(lines: &[&str], start: usize, indent: usize) -> usize {
    let mut j = start + 1;
    while j < lines.len() {
        let trimmed = line_core(lines[j]).trim();
        if !trimmed.is_empty() && indent_of(lines[j]) <= indent {
            break;
        }
        j += 1;
    }
    j
}

/// Index of the `isHidden` line directly under the table header (before the
/// first `column`/`measure`/`partition`/`calculationGroup` declaration).
fn find_table_is_hidden_line(lines: &[&str]) -> Option<usize> {
    for (i, line) in lines.iter().enumerate().skip(1) {
        let trimmed = line_core(line).trim();
        if trimmed.is_empty() {
            continue;
        }
        if indent_of(line) != 1 {
            continue;
        }
        if trimmed == "isHidden" {
            return Some(i);
        }
        if trimmed.starts_with("column ")
            || trimmed.starts_with("measure ")
            || trimmed.starts_with("partition ")
            || trimmed.starts_with("calculationGroup")
        {
            return None;
        }
    }
    None
}

fn default_summarize_by(category: &str) -> &'static str {
    // Matches the real Rhino export: numeric columns default to `sum`,
    // everything else to `none` (TOM `Column.SummarizeBy` default rule —
    // see module docs for the source).
    if category.eq_ignore_ascii_case("number") || category.eq_ignore_ascii_case("currency") {
        "sum"
    } else {
        "none"
    }
}

fn looks_like_currency_format(fmt: &str) -> bool {
    fmt.contains('$') || fmt.contains("R$") || fmt.contains('€') || fmt.contains('£')
}

/// Normalizes M text by blanking out every double-quoted string literal
/// (`"..."`), so two M scripts that differ ONLY in a quoted file path
/// (e.g. the original `\\tsclient\...`/`C:\...` vs. the Linux-resolved
/// runtime path) compare EQUAL here. Used to tell "the query was actually
/// edited" apart from "the same query, just resolved to a different local
/// path at runtime" — the latter must never overwrite the original path
/// in the exported .pbip (see module docs / brief item 4d).
fn normalize_m_ignoring_quoted_literals(m: &str) -> String {
    let mut out = String::with_capacity(m.len());
    let mut in_quotes = false;
    for ch in m.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            out.push('"');
            continue;
        }
        if in_quotes {
            continue;
        }
        if ch.is_whitespace() {
            continue;
        }
        out.push(ch);
    }
    out
}

/// Builds a brand-new TMDL column block (new column created in VetroBI,
/// never present in the original .pbip) with the metadata Power BI Desktop
/// itself would write.
fn new_column_block(col: &ExportColumnPayload, eol: &str) -> String {
    let t = "\t";
    let mut out = String::new();
    if col.is_calculated.unwrap_or(false) {
        if let Some(expr) = &col.expression {
            out.push_str(&format!("{t}column {} = {}{eol}", quote_tmdl_ident(&col.name), expr));
        } else {
            out.push_str(&format!("{t}column {}{eol}", quote_tmdl_ident(&col.name)));
        }
    } else {
        out.push_str(&format!("{t}column {}{eol}", quote_tmdl_ident(&col.name)));
    }
    let exact_type = col
        .exact_data_type
        .clone()
        .unwrap_or_else(|| {
            if col.data_type.eq_ignore_ascii_case("currency")
                || col
                    .format_string
                    .as_deref()
                    .is_some_and(looks_like_currency_format)
            {
                "decimal".to_string()
            } else {
                map_bi_type_to_tmdl(&col.data_type).to_string()
            }
        });
    out.push_str(&format!("{t}{t}dataType: {}{eol}", exact_type));
    if let Some(fmt) = &col.format_string {
        out.push_str(&format!("{t}{t}formatString: {}{eol}", fmt));
    }
    out.push_str(&format!(
        "{t}{t}lineageTag: {}{eol}",
        col.lineage_tag.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
    ));
    out.push_str(&format!(
        "{t}{t}summarizeBy: {}{eol}",
        col.summarize_by.clone().unwrap_or_else(|| default_summarize_by(&col.data_type).to_string())
    ));
    if !col.is_calculated.unwrap_or(false) {
        out.push_str(&format!(
            "{t}{t}sourceColumn: {}{eol}",
            col.source_column.clone().unwrap_or_else(|| col.name.clone())
        ));
    }
    if let Some(sbc) = &col.sort_by_column {
        out.push_str(&format!("{t}{t}sortByColumn: {}{eol}", quote_tmdl_ident(sbc)));
    }
    if col.is_hidden.unwrap_or(false) {
        out.push_str(&format!("{t}{t}isHidden{eol}"));
    }
    out.push_str(eol);
    out.push_str(&format!("{t}{t}annotation SummarizationSetBy = Automatic{eol}"));
    out.push_str(eol);
    if exact_type.eq_ignore_ascii_case("dateTime") {
        out.push_str(&format!("{t}{t}annotation UnderlyingDateTimeDataType = Date{eol}"));
        out.push_str(eol);
    }
    if exact_type.eq_ignore_ascii_case("decimal")
        && col.format_string.as_deref().is_some_and(looks_like_currency_format)
    {
        out.push_str(&format!(
            "{t}{t}annotation PBI_FormatHint = {{\"currencyCulture\":\"pt-BR\"}}{eol}"
        ));
        out.push_str(eol);
    }
    for (k, v) in &col.annotations {
        out.push_str(&format!("{t}{t}annotation {} = {}{eol}", k, v));
        out.push_str(eol);
    }
    out
}

/// Índice da primeira propriedade/anotação (indent + 1) depois do cabeçalho:
/// o que vem antes é cabeçalho + expressão.
fn first_property_line(block: &[String], indent: usize) -> usize {
    (1..block.len())
        .find(|&i| !line_core(&block[i]).trim().is_empty() && indent_of(&block[i]) == indent + 1)
        .unwrap_or(block.len())
}

/// Troca, insere ou remove UMA propriedade (`key: valor`, ou a flag `key`),
/// sem mexer nas outras linhas do bloco. `value = None` remove.
fn set_property(block: &mut Vec<String>, indent: usize, key: &str, line: Option<String>, eol: &str) {
    let found = block.iter().position(|l| {
        let t = line_core(l).trim();
        indent_of(l) == indent + 1 && (t == key || t.strip_prefix(key).is_some_and(|r| r.starts_with(':')))
    });
    let line = line.map(|l| format!("{}{l}{eol}", "\t".repeat(indent + 1)));
    match (found, line) {
        (Some(i), Some(l)) => block[i] = l,
        (Some(i), None) => {
            block.remove(i);
        }
        (None, Some(l)) => {
            // Junto das outras propriedades: antes da linha em branco que as encerra.
            let start = first_property_line(block, indent);
            let end = (start..block.len()).find(|&i| line_core(&block[i]).trim().is_empty()).unwrap_or(block.len());
            block.insert(end, l);
        }
        (None, None) => {}
    }
}

/// Reescreve no bloco de uma coluna só o que mudou em relação ao original
/// (`lineageTag`, `sourceColumn`, `dataCategory`, anotações... ficam).
fn patched_column_block(col: &ExportColumnPayload, pristine: &PbiColumnMeta, original: &[&str], eol: &str) -> String {
    let mut block: Vec<String> = original.iter().map(|s| s.to_string()).collect();
    let indent = indent_of(&block[0]);
    if col.name != pristine.name || col.expression != pristine.expression {
        let header = match &col.expression {
            Some(expr) if col.is_calculated.unwrap_or(false) => {
                format!("\tcolumn {} = {}{eol}", quote_tmdl_ident(&col.name), expr)
            }
            _ => format!("\tcolumn {}{eol}", quote_tmdl_ident(&col.name)),
        };
        // Expressão igual: mantém as linhas dela (só o nome muda).
        if col.expression == pristine.expression {
            let line = line_core(&block[0]);
            let rest = line.trim_start().strip_prefix("column ").map(|a| split_tmdl_assignment(a).1);
            let tail = if rest.flatten().is_some() { line.find('=').map(|i| format!(" {}", &line[i..])) } else { None };
            block[0] = format!("\tcolumn {}{}{eol}", quote_tmdl_ident(&col.name), tail.unwrap_or_default());
        } else {
            let end = first_property_line(&block, indent);
            block.splice(0..end, [header]);
        }
    }
    if !pristine.data_type.eq_ignore_ascii_case(&col.data_type) || col.exact_data_type.is_some() {
        let exact = col.exact_data_type.clone().unwrap_or_else(|| map_bi_type_to_tmdl(&col.data_type).to_string());
        set_property(&mut block, indent, "dataType", Some(format!("dataType: {exact}")), eol);
    }
    if col.format_string != pristine.format_string {
        let line = col.format_string.as_ref().map(|f| format!("formatString: {f}"));
        set_property(&mut block, indent, "formatString", line, eol);
    }
    if col.sort_by_column != pristine.sort_by_column {
        let line = col.sort_by_column.as_ref().map(|c| format!("sortByColumn: {}", quote_tmdl_ident(c)));
        set_property(&mut block, indent, "sortByColumn", line, eol);
    }
    if col.is_hidden.unwrap_or(false) != pristine.is_hidden {
        let line = col.is_hidden.unwrap_or(false).then(|| "isHidden".to_string());
        set_property(&mut block, indent, "isHidden", line, eol);
    }
    block.concat()
}

/// Builds a brand-new measure block with a fresh `lineageTag` and
/// `formatString` (if provided) — the metadata Power BI Desktop itself
/// writes for a measure created in the client.
fn new_measure_block(m: &ExportMeasurePayload, eol: &str) -> String {
    let t = "\t";
    let mut out = String::new();
    out.push_str(&format!("{t}measure {} ={eol}{t}{t}{t}```{eol}", quote_tmdl_ident(&m.name)));
    for line in m.formula.lines() {
        out.push_str(&format!("{t}{t}{t}{}{eol}", line));
    }
    out.push_str(&format!("{t}{t}{t}```{eol}"));
    if let Some(fs_str) = &m.format_string {
        out.push_str(&format!("{t}{t}formatString: {}{eol}", fs_str));
    }
    if let Some(df) = &m.display_folder {
        out.push_str(&format!("{t}{t}displayFolder: {}{eol}", df));
    }
    out.push_str(&format!(
        "{t}{t}lineageTag: {}{eol}",
        m.lineage_tag.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
    ));
    out.push_str(eol);
    out
}

/// Como `patched_column_block`: fórmula, formato e pasta; o resto fica.
fn patched_measure_block(m: &ExportMeasurePayload, pristine: &PbiMeasureMeta, original: &[&str], eol: &str) -> String {
    let mut block: Vec<String> = original.iter().map(|s| s.to_string()).collect();
    let indent = indent_of(&block[0]);
    if m.formula != pristine.expression {
        let t = "\t";
        let mut expr = vec![
            format!("{t}measure {} ={eol}", quote_tmdl_ident(&m.name)),
            format!("{t}{t}{t}```{eol}"),
        ];
        expr.extend(m.formula.lines().map(|l| format!("{t}{t}{t}{l}{eol}")));
        expr.push(format!("{t}{t}{t}```{eol}"));
        let end = first_property_line(&block, indent);
        block.splice(0..end, expr);
    }
    if m.format_string != pristine.format_string {
        let line = m.format_string.as_ref().map(|f| format!("formatString: {f}"));
        set_property(&mut block, indent, "formatString", line, eol);
    }
    if m.display_folder != pristine.display_folder {
        let line = m.display_folder.as_ref().map(|f| format!("displayFolder: {f}"));
        set_property(&mut block, indent, "displayFolder", line, eol);
    }
    block.concat()
}

/// Attempts to patch `raw` (the table's original TMDL text) in place.
/// Returns `None` when the original text can't be re-parsed (defensive —
/// caller falls back to fresh generation).
pub fn render_table_patched(
    tbl: &ExportTablePayload,
    table_measures: &[ExportMeasurePayload],
    raw: &str,
) -> Option<String> {
    let pristine = tmdl::parse_table_tmdl(raw).ok()?;
    let eol = line_ending_of(raw);
    let mut lines: Vec<String> = raw.split_inclusive('\n').map(|s| s.to_string()).collect();

    // 1. Table name (header line, index 0).
    if !pristine.name.is_empty() && pristine.name != tbl.name {
        lines[0] = format!("table {}{eol}", quote_tmdl_ident(&tbl.name));
    }

    // 2. isHidden toggle.
    let want_hidden = tbl.is_hidden.unwrap_or(false);
    if want_hidden != pristine.is_hidden {
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        if want_hidden {
            lines.insert(1, format!("\tisHidden{eol}"));
        } else if let Some(idx) = find_table_is_hidden_line(&refs) {
            lines.remove(idx);
        }
    }

    // 3. Columns: match by name first, then (rename heuristic) by position.
    let mut used_pristine = vec![false; pristine.columns.len()];
    let mut matches: Vec<Option<usize>> = Vec::with_capacity(tbl.columns.len());
    for col in &tbl.columns {
        let found = pristine
            .columns
            .iter()
            .position(|p| p.name == col.name && !used_pristine[pristine.columns.iter().position(|pp| pp.name == p.name).unwrap_or(usize::MAX)]);
        matches.push(found);
    }
    // Rename heuristic pass: unmatched payload columns paired by same index
    // with an unused pristine column whose name doesn't appear anywhere in
    // the current payload columns (so it's truly gone, not just reordered).
    for (idx, m) in matches.iter_mut().enumerate() {
        if m.is_some() {
            if let Some(mi) = *m {
                used_pristine[mi] = true;
            }
            continue;
        }
        if idx < pristine.columns.len() && !used_pristine[idx] {
            let still_present = tbl.columns.iter().any(|c| c.name == pristine.columns[idx].name);
            if !still_present {
                *m = Some(idx);
                used_pristine[idx] = true;
            }
        }
    }

    // Rebuild the file: re-emit every block from the ORIGINAL text that is
    // still referenced (verbatim when unchanged, patched when changed),
    // drop blocks for removed columns, and append brand-new ones before
    // the first `partition`/end-of-header marker.
    let mut rebuilt = String::new();
    // Re-scan line-by-line, replacing column blocks as we pass over them,
    // so everything NOT a column block (header, measures, calc items,
    // partition, trailing annotations) stays byte-identical.
    let joined: String = lines.concat();
    let cur_lines: Vec<&str> = joined.split_inclusive('\n').collect();
    let mut i = 0;
    let mut emitted_new_columns = false;
    while i < cur_lines.len() {
        let trimmed = line_core(cur_lines[i]).trim();
        if let Some(after) = trimmed.strip_prefix("column ") {
            let (raw_name, _rhs) = split_tmdl_assignment(after);
            let orig_name = unquote_tmdl_name(raw_name);
            let indent = indent_of(cur_lines[i]);
            let end = block_end(&cur_lines, i, indent);
            // Which payload column (if any) maps to this original block?
            if let Some((p_idx, _)) = matches
                .iter()
                .enumerate()
                .find(|(_, m)| m.map(|mi| pristine.columns.get(mi).map(|p| p.name.clone())) == Some(Some(orig_name.clone())))
            {
                let col = &tbl.columns[p_idx];
                let p_meta = &pristine.columns[matches[p_idx].unwrap()];
                let unchanged = col.name == p_meta.name
                    && p_meta.data_type.eq_ignore_ascii_case(&col.data_type)
                    && p_meta.format_string == col.format_string
                    && p_meta.sort_by_column == col.sort_by_column
                    && p_meta.is_hidden == col.is_hidden.unwrap_or(false)
                    && p_meta.expression == col.expression;
                if unchanged {
                    for l in &cur_lines[i..end] {
                        rebuilt.push_str(l);
                    }
                } else {
                    rebuilt.push_str(&patched_column_block(col, p_meta, &cur_lines[i..end], eol));
                }
            }
            // Original column with no match at all in the payload = removed
            // from VetroBI: simply drop its block (emit nothing).
            i = end;
            continue;
        }
        if !emitted_new_columns && (trimmed.starts_with("partition ") || trimmed.starts_with("measure ")) {
            for (p_idx, m) in matches.iter().enumerate() {
                if m.is_none() {
                    rebuilt.push_str(&new_column_block(&tbl.columns[p_idx], eol));
                }
            }
            emitted_new_columns = true;
        }
        rebuilt.push_str(cur_lines[i]);
        i += 1;
    }
    if !emitted_new_columns {
        for (p_idx, m) in matches.iter().enumerate() {
            if m.is_none() {
                rebuilt.push_str(&new_column_block(&tbl.columns[p_idx], eol));
            }
        }
    }

    // 4. Measures: same match-by-name strategy, scanning the REBUILT text
    // (columns already patched) so block ranges stay valid.
    let rebuilt_lines: Vec<&str> = rebuilt.split_inclusive('\n').collect();
    let mut final_text = String::new();
    let mut handled_measure_names: Vec<String> = Vec::new();
    let mut i = 0;
    let mut emitted_new_measures = false;
    while i < rebuilt_lines.len() {
        let trimmed = line_core(rebuilt_lines[i]).trim();
        if let Some(after) = trimmed.strip_prefix("measure ") {
            let (raw_name, _rhs) = split_tmdl_assignment(after);
            let orig_name = unquote_tmdl_name(raw_name);
            let indent = indent_of(rebuilt_lines[i]);
            let end = block_end(&rebuilt_lines, i, indent);
            handled_measure_names.push(orig_name.clone());
            if let Some(cur) = table_measures.iter().find(|m| m.name == orig_name) {
                if let Some(p_meta) = pristine.measures.iter().find(|p| p.name == orig_name) {
                    let unchanged = p_meta.expression == cur.formula
                        && p_meta.format_string == cur.format_string
                        && p_meta.display_folder == cur.display_folder;
                    if unchanged {
                        for l in &rebuilt_lines[i..end] {
                            final_text.push_str(l);
                        }
                    } else {
                        final_text.push_str(&patched_measure_block(cur, p_meta, &rebuilt_lines[i..end], eol));
                    }
                } else {
                    final_text.push_str(&new_measure_block(cur, eol));
                }
            }
            // Measure removed from VetroBI: drop it.
            i = end;
            continue;
        }
        if !emitted_new_measures && trimmed.starts_with("partition ") {
            for m in table_measures {
                if !handled_measure_names.iter().any(|n| n == &m.name) {
                    final_text.push_str(&new_measure_block(m, eol));
                }
            }
            emitted_new_measures = true;
        }
        final_text.push_str(rebuilt_lines[i]);
        i += 1;
    }
    if !emitted_new_measures {
        for m in table_measures {
            if !handled_measure_names.iter().any(|n| n == &m.name) {
                final_text.push_str(&new_measure_block(m, eol));
            }
        }
    }

    // 5. M partition: NEVER touch it unless the caller passed an `mScript`
    // that genuinely differs from the pristine partition's own M text (an
    // actual Power Query edit) — see module docs re: the resolved-path bug.
    if let (Some(new_m), Some(part)) = (tbl.m_script.as_deref(), pristine.partitions.first()) {
        let new_m_trim = new_m.trim();
        let structurally_changed = !new_m_trim.is_empty()
            && normalize_m_ignoring_quoted_literals(new_m_trim)
                != normalize_m_ignoring_quoted_literals(part.expression.trim());
        if structurally_changed {
            if let Some((start, end, _)) = find_block(
                &final_text.split_inclusive('\n').collect::<Vec<_>>(),
                "partition ",
                &part.name,
            ) {
                let cur_lines: Vec<String> = final_text.split_inclusive('\n').map(|s| s.to_string()).collect();
                let mut out = String::new();
                for l in &cur_lines[..start] {
                    out.push_str(l);
                }
                out.push_str(&format!("\tpartition {} = m{eol}\t\tmode: import{eol}\t\tsource ={eol}", quote_tmdl_ident(&part.name)));
                for line in new_m_trim.lines() {
                    out.push_str(&format!("\t\t\t\t{}{eol}", line));
                }
                out.push_str(eol);
                for l in &cur_lines[end..] {
                    out.push_str(l);
                }
                final_text = out;
            }
        }
    }

    Some(final_text)
}

/// Patches `relationships.tmdl`: untouched relationships keep their
/// original block verbatim (including `lineageTag`), only the ones that
/// actually changed are rewritten, and brand-new relationships are
/// appended with a fresh `lineageTag`.
pub fn render_relationships_patched(rels: &[ExportRelationshipPayload], raw: &str) -> Option<String> {
    let pristine = tmdl::parse_relationships_tmdl(raw);
    let eol = line_ending_of(raw);
    let lines: Vec<&str> = raw.split_inclusive('\n').collect();

    let key = |ft: &str, fc: &str, tt: &str, tc: &str| format!("{ft}.{fc}>{tt}.{tc}");
    let mut out = String::new();
    let mut handled: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = line_core(lines[i]).trim();
        if trimmed.starts_with("relationship ") {
            let indent = indent_of(lines[i]);
            let end = block_end(&lines, i, indent);
            // Re-parse just this block to get its identity.
            let block_text: String = lines[i..end].iter().map(|l| line_core(l)).collect::<Vec<_>>().join("\n");
            if let Some(p) = tmdl::parse_relationships_tmdl(&block_text).into_iter().next() {
                let k = key(&p.from_table, &p.from_column, &p.to_table, &p.to_column);
                handled.push(k.clone());
                // Fix (v0.14 lossless .pbip export, item 1): relationships
                // touching Power BI's own hidden auto-date tables never
                // appear in `rels` (VetroBI's model excludes those tables
                // entirely — see `PbiProjectSummary::hidden_tables_raw`),
                // so without this they'd look "deleted by the user" and
                // get dropped on every export.
                let is_hidden_date_rel = p.from_table.starts_with("LocalDateTable_")
                    || p.from_table.starts_with("DateTableTemplate_")
                    || p.to_table.starts_with("LocalDateTable_")
                    || p.to_table.starts_with("DateTableTemplate_");
                if is_hidden_date_rel {
                    for l in &lines[i..end] {
                        out.push_str(l);
                    }
                    i = end;
                    continue;
                }
                if let Some(cur) = rels.iter().find(|r| {
                    key(&r.from_table, &r.from_column, &r.to_table, &r.to_column) == k
                }) {
                    let unchanged = cur.cardinality.as_deref().unwrap_or("N:1") == p.cardinality
                        && cur.cross_filter_direction.eq_ignore_ascii_case(&p.cross_filter_direction)
                        && cur.is_active == p.is_active;
                    if unchanged {
                        for l in &lines[i..end] {
                            out.push_str(l);
                        }
                    } else {
                        out.push_str(&patched_relationship_block(cur, &lines[i..end], eol));
                    }
                }
                // Else: relationship removed in VetroBI -> drop it.
                i = end;
                continue;
            }
        }
        out.push_str(lines[i]);
        i += 1;
    }
    // New relationships (no pristine match at all).
    for r in rels {
        let k = key(&r.from_table, &r.from_column, &r.to_table, &r.to_column);
        if !handled.contains(&k) {
            out.push_str(&render_relationship_block(r, None, eol));
        }
    }
    let _ = pristine;
    Some(out)
}

/// Reescreve só cardinalidade, direção e ativo; o nome do relacionamento (sua
/// identidade) e as demais propriedades ficam.
fn patched_relationship_block(rel: &ExportRelationshipPayload, original: &[&str], eol: &str) -> String {
    let mut block: Vec<String> = original.iter().map(|s| s.to_string()).collect();
    let indent = indent_of(&block[0]);
    let (from, to) = match rel.cardinality.as_deref().unwrap_or("N:1") {
        "1:N" => (Some("one"), Some("many")),
        "1:1" => (Some("one"), Some("one")),
        "N:N" => (Some("many"), Some("many")),
        _ => (None, None),
    };
    for (key, value) in [
        ("fromCardinality", from),
        ("toCardinality", to),
        ("crossFilteringBehavior", rel.cross_filter_direction.eq_ignore_ascii_case("both").then_some("bothDirections")),
        ("isActive", (!rel.is_active).then_some("false")),
    ] {
        set_property(&mut block, indent, key, value.map(|v| format!("{key}: {v}")), eol);
    }
    block.concat()
}

fn render_relationship_block(rel: &ExportRelationshipPayload, lineage_tag: Option<&str>, eol: &str) -> String {
    let mut out = String::new();
    let name = lineage_tag
        .map(|t| format!("rel_{}", t.chars().take(8).collect::<String>()))
        .unwrap_or_else(|| format!("rel_{}", uuid::Uuid::new_v4().simple()));
    out.push_str(&format!("relationship {}{eol}", name));
    out.push_str(&format!(
        "\tfromColumn: {}.{}{eol}",
        quote_tmdl_ident(&rel.from_table),
        quote_tmdl_ident(&rel.from_column)
    ));
    out.push_str(&format!(
        "\ttoColumn: {}.{}{eol}",
        quote_tmdl_ident(&rel.to_table),
        quote_tmdl_ident(&rel.to_column)
    ));
    match rel.cardinality.as_deref().unwrap_or("N:1") {
        "1:N" => {
            out.push_str(&format!("\tfromCardinality: one{eol}"));
            out.push_str(&format!("\ttoCardinality: many{eol}"));
        }
        "1:1" => {
            out.push_str(&format!("\tfromCardinality: one{eol}"));
            out.push_str(&format!("\ttoCardinality: one{eol}"));
        }
        "N:N" => {
            out.push_str(&format!("\tfromCardinality: many{eol}"));
            out.push_str(&format!("\ttoCardinality: many{eol}"));
        }
        _ => {}
    }
    if rel.cross_filter_direction.eq_ignore_ascii_case("both") {
        out.push_str(&format!("\tcrossFilteringBehavior: bothDirections{eol}"));
    }
    if !rel.is_active {
        out.push_str(&format!("\tisActive: false{eol}"));
    }
    if let Some(lt) = lineage_tag.or(rel.lineage_tag.as_deref()) {
        out.push_str(&format!("\tlineageTag: {}{eol}", lt));
    }
    out.push_str(eol);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_raw() -> &'static str {
        "table dTeste\r\n\tlineageTag: aaaa-1111\r\n\r\n\tcolumn Ano\r\n\t\tdataType: int64\r\n\t\tformatString: 0\r\n\t\tlineageTag: col-ano-tag\r\n\t\tsummarizeBy: none\r\n\t\tsourceColumn: Ano\r\n\r\n\t\tannotation SummarizationSetBy = Automatic\r\n\r\n\tpartition dTeste = m\r\n\t\tmode: import\r\n\t\tsource =\r\n\t\t\t\tlet\r\n\t\t\t\t    Source = Excel.Workbook(File.Contents(\"C:\\\\Dados\\\\Base.xlsx\")),\r\n\t\t\t\t    x = Source\r\n\t\t\t\tin\r\n\t\t\t\t    x\r\n"
    }

    fn col(name: &str, dt: &str, fmt: Option<&str>) -> ExportColumnPayload {
        ExportColumnPayload {
            name: name.to_string(),
            data_type: dt.to_string(),
            format_string: fmt.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn test_noop_roundtrip_is_byte_identical() {
        let raw = sample_raw();
        let tbl = ExportTablePayload {
            name: "dTeste".into(),
            is_hidden: None,
            m_script: Some(
                "let\n    Source = Excel.Workbook(File.Contents(\"C:\\\\Dados\\\\Base.xlsx\")),\n    x = Source\nin\n    x"
                    .to_string(),
            ),
            columns: vec![col("Ano", "number", Some("0"))],
            is_calculated: None,
            calculated_expression: None,
            calculation_group: None,
            lineage_tag: None,
            raw_tmdl: Some(raw.to_string()),
        };
        let out = render_table_patched(&tbl, &[], raw).expect("patch");
        assert_eq!(out, raw, "no-op export must be byte-identical to the original TMDL");
    }

    #[test]
    fn test_sourcecolumn_lineagetag_formatstring_summarizeby_preserved() {
        let raw = sample_raw();
        let tbl = ExportTablePayload {
            name: "dTeste".into(),
            is_hidden: None,
            m_script: None,
            columns: vec![col("Ano", "number", Some("0"))],
            is_calculated: None,
            calculated_expression: None,
            calculation_group: None,
            lineage_tag: None,
            raw_tmdl: Some(raw.to_string()),
        };
        let out = render_table_patched(&tbl, &[], raw).expect("patch");
        assert!(out.contains("sourceColumn: Ano"));
        assert!(out.contains("lineageTag: col-ano-tag"));
        assert!(out.contains("summarizeBy: none"));
        assert!(out.contains("dataType: int64"), "exact int64 type must survive, not degrade to double");
        assert!(out.contains("annotation SummarizationSetBy = Automatic"));
    }

    #[test]
    fn test_m_path_untouched_when_query_not_edited() {
        let raw = sample_raw();
        let tbl = ExportTablePayload {
            name: "dTeste".into(),
            is_hidden: None,
            // Simulates the bug: frontend sends back the RESOLVED runtime
            // path. Since it's identical in content to a re-flow of the
            // SAME M (just resolved differently at runtime, not an actual
            // edit), the writer must not use it to replace the partition.
            m_script: Some(
                "let\n    Source = Excel.Workbook(File.Contents(\"/home/user/Base.xlsx\")),\n    x = Source\nin\n    x"
                    .to_string(),
            ),
            columns: vec![col("Ano", "number", Some("0"))],
            is_calculated: None,
            calculated_expression: None,
            calculation_group: None,
            lineage_tag: None,
            raw_tmdl: Some(raw.to_string()),
        };
        let out = render_table_patched(&tbl, &[], raw).expect("patch");
        assert!(
            out.contains("C:\\\\Dados\\\\Base.xlsx") || out.contains(r"C:\Dados\Base.xlsx"),
            "original Windows path must be kept unless the query itself changed structurally"
        );
    }

    #[test]
    fn test_new_measure_gets_lineage_tag_and_format_string() {
        let raw = sample_raw();
        let tbl = ExportTablePayload {
            name: "dTeste".into(),
            is_hidden: None,
            m_script: None,
            columns: vec![col("Ano", "number", Some("0"))],
            is_calculated: None,
            calculated_expression: None,
            calculation_group: None,
            lineage_tag: None,
            raw_tmdl: Some(raw.to_string()),
        };
        let new_measure = ExportMeasurePayload {
            name: "Total".into(),
            table_name: "dTeste".into(),
            formula: "SUM(dTeste[Ano])".into(),
            format_string: Some("#,0".into()),
            display_folder: None,
            description: None,
            lineage_tag: None,
        };
        let new_measures = vec![new_measure.clone()];
        let out = render_table_patched(&tbl, &new_measures, raw).expect("patch");
        assert!(out.contains("measure Total"), "new measure block must be spliced in");
        assert!(out.contains("formatString: #,0"), "new measure keeps its formatString");
        // Re-run with measures via the fuller path used by pbip_writer
        // (measures are matched against `tbl.measures`? no - against the
        // GLOBAL payload list in pbip_writer; here we exercise just the
        // table/column slice, so assert indirectly through the pure column
        // preservation and test the measure block builder directly).
        let block = new_measure_block(&new_measure, "\r\n");
        assert!(block.contains("formatString: #,0"));
        assert!(block.contains("lineageTag:"));
        let _ = out;
    }

    #[test]
    fn test_render_relationships_only_touches_changed_one() {
        let raw = "relationship rel_1\r\n\tfromColumn: fTab.ColA\r\n\ttoColumn: dTab.ColB\r\n\tlineageTag: rel-tag-1\r\n\r\nrelationship rel_2\r\n\tfromColumn: fTab.ColC\r\n\ttoColumn: dTab.ColD\r\n\tcrossFilteringBehavior: bothDirections\r\n\tlineageTag: rel-tag-2\r\n\r\n";
        let rels = vec![
            ExportRelationshipPayload {
                from_table: "fTab".into(),
                from_column: "ColA".into(),
                to_table: "dTab".into(),
                to_column: "ColB".into(),
                cross_filter_direction: "single".into(),
                is_active: true,
                cardinality: Some("N:1".into()),
                lineage_tag: None,
            },
            ExportRelationshipPayload {
                from_table: "fTab".into(),
                from_column: "ColC".into(),
                to_table: "dTab".into(),
                to_column: "ColD".into(),
                cross_filter_direction: "both".into(),
                is_active: false, // CHANGED: was active
                cardinality: Some("N:1".into()),
                lineage_tag: None,
            },
        ];
        let out = render_relationships_patched(&rels, raw).expect("patch");
        assert!(out.contains("lineageTag: rel-tag-1"), "unchanged relationship keeps its original lineageTag verbatim");
        assert!(out.contains("isActive: false"), "the changed relationship gets its new isActive");
    }
}
