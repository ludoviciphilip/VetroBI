// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: exportação PBIR sem perdas. O VetroBI só entende uma parte
//! do `visual.json`/`page.json`; em vez de regenerar o arquivo, aplica sobre o
//! original apenas a diferença entre "como foi importado" e "como está agora"
//! (mesma função de geração nos dois lados). Sem diferença, o texto original
//! volta byte a byte.

use crate::pbi::pbip::{report_dir_of, semantic_dir_of};
use crate::pbi::pbip_writer::{
    build_filter_config, build_visual_json, ExportMeasurePayload, ExportPagePayload, ExportPbipPayload,
    ExportVisualPayload,
};
use crate::pbi::{map_pbi_visual_type, map_pbi_visual_type_v014, split_query_ref};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

fn read_json(path: &Path) -> Option<(String, Value)> {
    let text = fs::read_to_string(path).ok()?;
    let value = serde_json::from_str(&text).ok()?;
    Some((text, value))
}

/// Grava `doc`; se ele é o mesmo JSON de `original`, grava o texto original.
/// Um arquivo reescrito mantém o fim de linha do original.
fn write_doc(path: &Path, doc: &Value, original: Option<&str>) -> Result<(), String> {
    let text = match original {
        Some(o) if serde_json::from_str::<Value>(o).ok().as_ref() == Some(doc) => o.to_string(),
        _ => {
            let pretty = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())?;
            if original.is_some_and(|o| o.contains("\r\n")) {
                pretty.replace('\n', "\r\n")
            } else {
                pretty
            }
        }
    };
    if fs::read(path).ok().as_deref() == Some(text.as_bytes()) {
        return Ok(());
    }
    fs::write(path, text).map_err(|e| format!("Erro ao gravar '{}': {}", path.display(), e))
}

/// Uma projeção PBIR com `field`, no formato de um export real do Power BI
/// Desktop (`queryState.<Papel>.projections[]`).
pub(crate) fn projection(query_ref: &str, measures: &[ExportMeasurePayload]) -> Value {
    let (entity, property) = match query_ref.split_once('.') {
        Some((t, p)) if !query_ref.contains('(') && !p.contains(".Variation.") => (t, p),
        _ => return json!({ "queryRef": query_ref }),
    };
    let kind = if measures.iter().any(|m| m.name.eq_ignore_ascii_case(property)) {
        "Measure"
    } else {
        "Column"
    };
    json!({
        "field": { kind: { "Expression": { "SourceRef": { "Entity": entity } }, "Property": property } },
        "queryRef": query_ref,
        "nativeQueryRef": property
    })
}

/// Mesma projeção: `queryRef` igual, ou mesmo tabela.coluna dentro de uma
/// agregação (`Sum(T.C)` no arquivo, `T.C` no VetroBI).
fn same_projection(a: &Value, b: &Value) -> bool {
    let key = |v: &Value| v.get("queryRef").and_then(Value::as_str).map(split_query_ref);
    key(a).is_some() && key(a) == key(b)
}

/// Aplica em `doc` a diferença `base` -> `cur`.
fn merge(doc: &mut Value, base: &Value, cur: &Value) {
    if base == cur {
        return;
    }
    match (doc, cur) {
        (Value::Object(doc), Value::Object(cur)) => {
            let empty = Map::new();
            let base = base.as_object().unwrap_or(&empty);
            for key in base.keys().filter(|k| !cur.contains_key(*k)) {
                doc.remove(key);
            }
            for (key, value) in cur {
                if base.get(key) == Some(value) {
                    continue;
                }
                match doc.get_mut(key) {
                    Some(slot) => merge(slot, base.get(key).unwrap_or(&Value::Null), value),
                    None => {
                        doc.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (Value::Array(doc), Value::Array(cur)) => merge_array(doc, base, cur),
        (doc, cur) => *doc = cur.clone(),
    }
}

fn merge_array(doc: &mut Vec<Value>, base: &Value, cur: &[Value]) {
    let base = base.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let all = |key: &str| cur.iter().chain(base).all(|v| v.get(key).is_some());
    if all("queryRef") {
        *doc = cur
            .iter()
            .map(|c| doc.iter().find(|d| same_projection(d, c)).unwrap_or(c).clone())
            .collect();
    } else if all("properties") {
        // Cartões de formatação: casados pelo `selector`; o que o VetroBI não
        // gera (outros seletores) fica como está.
        let selector = |v: &Value| v.get("selector").cloned();
        doc.retain(|d| {
            let s = selector(d);
            !base.iter().any(|b| selector(b) == s) || cur.iter().any(|c| selector(c) == s)
        });
        for c in cur {
            let s = selector(c);
            let old = base.iter().find(|b| selector(b) == s);
            match doc.iter_mut().find(|d| selector(d) == s) {
                Some(slot) => merge(slot, old.unwrap_or(&Value::Null), c),
                None => doc.push(c.clone()),
            }
        }
    } else {
        *doc = cur.to_vec();
    }
}

const STATE: &str = "/visual/query/queryState";

fn role_projections<'a>(doc: &'a Value, role: &str) -> &'a [Value] {
    doc.pointer(STATE)
        .and_then(|s| s.get(role))
        .and_then(|r| r.get("projections"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// O VetroBI gera papéis com nomes próprios (`Category`, `Y`); o arquivo pode
/// usar outros (`X` na dispersão, `Values`...). Um papel gerado que não existe
/// no original assume o nome do papel original com os mesmos campos.
fn align_roles(original: &Value, base: &mut Value, cur: &mut Value) {
    let Some(state) = original.pointer(STATE).and_then(Value::as_object) else {
        return;
    };
    let generated: Vec<String> = base
        .pointer(STATE)
        .and_then(Value::as_object)
        .map(|s| s.keys().cloned().collect())
        .unwrap_or_default();
    for role in generated.iter().filter(|r| !state.contains_key(*r)) {
        let fields = role_projections(base, role).to_vec();
        let alias = state.keys().find(|candidate| {
            !generated.contains(candidate) && {
                let other = role_projections(original, candidate);
                other.len() == fields.len() && fields.iter().all(|f| other.iter().any(|o| same_projection(o, f)))
            }
        });
        if let Some(alias) = alias {
            for doc in [&mut *base, &mut *cur] {
                if let Some(s) = doc.pointer_mut(STATE).and_then(Value::as_object_mut) {
                    if let Some(v) = s.remove(role) {
                        s.insert(alias.clone(), v);
                    }
                }
            }
        }
    }
}

/// Combinado: `Y2` (linha) entra no VetroBI junto dos valores de `Y`. Se os
/// valores mudaram, o que continua em `Y2` sai de `Y` (e vice-versa), sem
/// campo duplicado nem série excluída que volta.
fn split_secondary_axis(doc: &mut Value, base: &Value, cur: &Value) {
    if role_projections(base, "Y") == role_projections(cur, "Y") || role_projections(doc, "Y2").is_empty() {
        return;
    }
    let values = role_projections(cur, "Y").to_vec();
    let mut secondary = role_projections(doc, "Y2").to_vec();
    secondary.retain(|p| values.iter().any(|v| same_projection(v, p)));
    let Some(state) = doc.pointer_mut(STATE).and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(primary) = state.get_mut("Y").and_then(|r| r.get_mut("projections")).and_then(Value::as_array_mut) {
        primary.retain(|p| !secondary.iter().any(|s| same_projection(s, p)));
    }
    if secondary.is_empty() {
        state.remove("Y2");
    } else {
        state["Y2"]["projections"] = Value::Array(secondary);
    }
}

fn visual_type_of(doc: &Value) -> Option<&str> {
    doc.get("visual")?.get("visualType")?.as_str()
}

/// Projeto salvo antes da 0.15 (sem `raw_text`/`baseline`): o que existe no
/// disco é a única fonte das propriedades que o app não guardou.
fn merge_without_baseline(existing: &Value, vis: &ExportVisualPayload, payload: &ExportPbipPayload, vid: &str) -> Value {
    let disk_type = visual_type_of(existing).map(str::to_string);
    let is_old_fallback = disk_type
        .as_deref()
        .is_some_and(|t| map_pbi_visual_type_v014(t) == vis.visual_type && map_pbi_visual_type(t) != vis.visual_type);
    if let Some(t) = disk_type.as_deref() {
        // O app só tem um "column" no lugar de um visual que não desenhava.
        if is_old_fallback && matches!(map_pbi_visual_type(t), "unsupported" | "ribbon" | "shape" | "image") {
            let mut doc = existing.clone();
            let cur = json!({ "x": vis.x, "y": vis.y, "width": vis.w, "height": vis.h });
            if let Some(pos) = doc.get_mut("position").and_then(Value::as_object_mut) {
                for (k, v) in cur.as_object().into_iter().flatten() {
                    // O app arredonda na importação: diferença < 1 não é movimento.
                    let moved = pos.get(k).and_then(Value::as_f64).is_none_or(|old| (old - v.as_f64().unwrap_or(old)).abs() >= 1.0);
                    if moved {
                        pos.insert(k.clone(), v.clone());
                    }
                }
            }
            return doc;
        }
    }

    let mut doc = build_visual_json(vis, payload, vid, Some(existing));
    if let (true, Some(t)) = (is_old_fallback, disk_type.as_deref()) {
        doc["visual"]["visualType"] = json!(t);
    }
    align_roles(existing, &mut doc, &mut Value::Null);
    // Projeções iguais mantêm o objeto original (`field`, `nativeQueryRef`...).
    let old_state = existing.pointer("/visual/query/queryState");
    if let (Some(Value::Object(old_state)), Some(Value::Object(new_state))) =
        (old_state, doc.pointer_mut("/visual/query/queryState"))
    {
        for (role, obj) in new_state.iter_mut() {
            let old = old_state.get(role).and_then(|o| o.get("projections")).and_then(Value::as_array);
            let Some((old, new)) = old.zip(obj.get_mut("projections").and_then(Value::as_array_mut)) else {
                continue;
            };
            for p in new {
                if let Some(o) = old.iter().find(|o| same_projection(o, p)) {
                    *p = o.clone();
                }
            }
        }
        // Papéis que o VetroBI não modela (`Tooltips`...) continuam.
        let used: Vec<Value> = new_state
            .values()
            .filter_map(|r| r.get("projections")?.as_array())
            .flatten()
            .cloned()
            .collect();
        for (role, old) in old_state {
            let repeated = old
                .get("projections")
                .and_then(Value::as_array)
                .is_some_and(|ps| ps.iter().any(|p| used.iter().any(|u| same_projection(u, p))));
            if !repeated {
                new_state.entry(role.clone()).or_insert_with(|| old.clone());
            }
        }
    }
    // `z`/`tabOrder` continuam.
    if let Some(Value::Object(old_pos)) = existing.get("position") {
        if let Some(pos) = doc.get_mut("position").and_then(Value::as_object_mut) {
            for (k, v) in old_pos {
                pos.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    doc
}

pub(crate) fn write_visual_json(
    path: &Path,
    vis: &ExportVisualPayload,
    payload: &ExportPbipPayload,
    vid: &str,
) -> Result<(), String> {
    let disk = read_json(path);
    if let (Some(raw), Some(base)) = (vis.raw_text.as_deref(), vis.baseline.as_deref()) {
        let mut doc: Value = serde_json::from_str(raw).map_err(|e| format!("visual '{}': original inválido: {}", vid, e))?;
        let mut base_doc = build_visual_json(base, payload, &base.id, None);
        let mut cur_doc = build_visual_json(vis, payload, vid, None);
        align_roles(&doc, &mut base_doc, &mut cur_doc);
        merge(&mut doc, &base_doc, &cur_doc);
        split_secondary_axis(&mut doc, &base_doc, &cur_doc);
        return write_doc(path, &doc, Some(raw));
    }
    let existing = vis.raw_json.clone().or_else(|| disk.as_ref().map(|d| d.1.clone()));
    let doc = match &existing {
        Some(existing) if existing.get("visual").is_some() => merge_without_baseline(existing, vis, payload, vid),
        _ => build_visual_json(vis, payload, vid, None),
    };
    // Um "unsupported" sem o tipo original não tem como ser escrito.
    if visual_type_of(&doc).is_none_or(str::is_empty) {
        return Ok(());
    }
    write_doc(path, &doc, disk.as_ref().map(|d| d.0.as_str()))
}

fn page_fields(page: &ExportPagePayload, pid: &str) -> Value {
    let mut doc = json!({ "name": pid, "displayName": page.name, "width": page.width, "height": page.height });
    if !page.filters.is_empty() {
        doc["filterConfig"] = build_filter_config(&page.filters);
    }
    doc
}

pub(crate) fn write_page_json(path: &Path, page: &ExportPagePayload, pid: &str) -> Result<(), String> {
    let disk = read_json(path);
    if let (Some(raw), Some(base)) = (page.raw_text.as_deref(), page.baseline.as_deref()) {
        let mut doc: Value = serde_json::from_str(raw).map_err(|e| format!("página '{}': original inválido: {}", pid, e))?;
        // `name` é o mesmo dos dois lados: o original nunca muda de id.
        merge(&mut doc, &page_fields(base, pid), &page_fields(page, pid));
        return write_doc(path, &doc, Some(raw));
    }
    let mut doc = page
        .raw_json
        .clone()
        .or_else(|| disk.as_ref().map(|d| d.1.clone()))
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    for (key, value) in page_fields(page, pid).as_object().into_iter().flatten() {
        // Largura/altura iguais (o app arredonda) não reescrevem o número.
        let same = matches!((doc.get(key).and_then(Value::as_f64), value.as_f64()), (Some(a), Some(b)) if (a - b).abs() < 1.0);
        if !same {
            doc[key.as_str()] = value.clone();
        }
    }
    write_doc(path, &doc, disk.as_ref().map(|d| d.0.as_str()))
}

pub(crate) fn write_pages_json(pages_dir: &Path, page_ids: &[String]) -> Result<(), String> {
    let path = pages_dir.join("pages.json");
    let disk = read_json(&path);
    let mut doc = disk.as_ref().map(|d| d.1.clone()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let active = doc.get("activePageName").and_then(Value::as_str).map(str::to_string);
    doc["pageOrder"] = json!(page_ids);
    doc["activePageName"] = json!(active
        .filter(|a| page_ids.contains(a))
        .or_else(|| page_ids.first().cloned())
        .unwrap_or_default());
    write_doc(&path, &doc, disk.as_ref().map(|d| d.0.as_str()))
}

pub(crate) fn write_definition_pbir(rep_dir: &Path, model_folder: &str) -> Result<(), String> {
    let path = rep_dir.join("definition.pbir");
    let disk = read_json(&path);
    let target = format!("../{}", model_folder);
    let mut doc = disk
        .as_ref()
        .map(|d| d.1.clone())
        .unwrap_or_else(|| json!({ "version": "4.0", "datasetReference": { "byPath": { "path": target } } }));
    if let Some(slot) = doc.pointer_mut("/datasetReference/byPath/path") {
        *slot = json!(target);
    }
    write_doc(&path, &doc, disk.as_ref().map(|d| d.0.as_str()))
}

/// `name` declarado em `<dir>/<pasta>/<file>` -> pasta (o Power BI permite
/// renomear a pasta).
pub(crate) fn folders_by_name(dir: &Path, file: &str) -> HashMap<String, PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let (_, doc) = read_json(&e.path().join(file))?;
            Some((doc.get("name")?.as_str()?.to_string(), e.path()))
        })
        .collect()
}

pub(crate) fn folder_for(dir: &Path, by_name: &HashMap<String, PathBuf>, name: &str, fallback: &str) -> PathBuf {
    by_name.get(name).cloned().unwrap_or_else(|| dir.join(fallback))
}

/// Arquivos do modelo que o app não manda de volta (culturas, expressões,
/// tabelas de data automáticas...): vêm da origem, sem sobrescrever nada.
/// Tabelas do usuário NÃO são copiadas (excluídas/renomeadas voltariam).
pub(crate) fn copy_source_model(source_pbip: &Path, sem_dir: &Path) -> Result<(), String> {
    let Some(src) = semantic_dir_of(source_pbip) else {
        return Ok(());
    };
    if fs::canonicalize(&src).ok() == fs::canonicalize(sem_dir).ok() {
        return Ok(());
    }
    for entry in WalkDir::new(&src).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        let Ok(rel) = entry.path().strip_prefix(&src) else { continue };
        let name = entry.file_name().to_string_lossy();
        let parts: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect();
        let wanted = match parts.iter().map(|p| p.as_ref()).collect::<Vec<_>>().as_slice() {
            [".platform"] | ["definition.pbism"] => true,
            ["definition", "model.tmdl" | "database.tmdl" | "expressions.tmdl"] => true,
            ["definition", "cultures", _] => true,
            ["definition", "tables", _] => {
                name.starts_with("LocalDateTable_") || name.starts_with("DateTableTemplate_")
            }
            _ => false,
        };
        let target = sem_dir.join(rel);
        if wanted && !target.exists() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("Erro ao criar '{}': {}", parent.display(), e))?;
            }
            fs::copy(entry.path(), &target).map_err(|e| format!("Erro ao copiar '{}': {}", rel.display(), e))?;
        }
    }
    Ok(())
}

/// Exportando para outra pasta: copia da `.Report` de origem tudo o que o
/// VetroBI não vai gerar. Nunca sobrescreve nada no destino.
pub(crate) fn copy_source_report(source_pbip: &Path, rep_dir: &Path, payload: &ExportPbipPayload) -> Result<(), String> {
    let Some(src) = report_dir_of(source_pbip) else {
        return Ok(());
    };
    if fs::canonicalize(&src).ok() == fs::canonicalize(rep_dir).ok() || !src.join("definition").join("pages").is_dir() {
        return Ok(());
    }

    // Páginas e visuais excluídos no app não voltam pela cópia.
    let pages_dir = src.join("definition").join("pages");
    let mut skipped: Vec<PathBuf> = vec![src.join(".pbi")];
    for (name, dir) in folders_by_name(&pages_dir, "page.json") {
        let Some(page) = payload.pages.iter().find(|p| p.id == name) else {
            skipped.push(dir);
            continue;
        };
        for (vname, vdir) in folders_by_name(&dir.join("visuals"), "visual.json") {
            if page.visuals.iter().any(|v| v.id == vname) {
                continue;
            }
            let was_imported = if page.imported_visual_ids.is_empty() {
                // Projeto pré-0.15: só formas e imagens nunca eram importadas.
                !read_json(&vdir.join("visual.json"))
                    .is_some_and(|(_, d)| matches!(visual_type_of(&d).map(map_pbi_visual_type), Some("shape" | "image")))
            } else {
                page.imported_visual_ids.contains(&vname)
            };
            if was_imported {
                skipped.push(vdir);
            }
        }
        // Grupos (`visualGroup`, sem `visual`) nunca são importados.
        for e in fs::read_dir(dir.join("visuals")).into_iter().flatten().flatten() {
            if read_json(&e.path().join("visual.json")).is_some_and(|(_, d)| d.get("visualGroup").is_some()) {
                skipped.retain(|s| *s != e.path());
            }
        }
    }

    let entries = WalkDir::new(&src).into_iter().filter_entry(|e| !skipped.iter().any(|s| s == e.path()));
    for entry in entries {
        let entry = entry.map_err(|e| format!("Erro ao ler o relatório de origem: {}", e))?;
        let Ok(rel) = entry.path().strip_prefix(&src) else { continue };
        let target = rep_dir.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("Erro ao criar '{}': {}", target.display(), e))?;
        } else if !target.exists() {
            fs::copy(entry.path(), &target).map_err(|e| format!("Erro ao copiar '{}': {}", rel.display(), e))?;
        }
    }
    Ok(())
}
