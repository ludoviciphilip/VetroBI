// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: visuais que o VetroBI não desenha (mapa, faixa de opções,
//! visual personalizado, forma, imagem) não podem trocar de tipo nem sumir
//! num ciclo importar -> exportar.
//!
//! Nomes de propriedade PBIR dos fixtures: `microsoft/skills-for-fabric`
//! (`powerbi-report-cli/references/authoring/{shape,image}.md`) e nomes de
//! `visualType` da documentação de temas do Microsoft Learn
//! (`power-bi/create-reports/report-themes-json-examples`).

use crate::pbi::pbip::open_pbip_project;
use crate::pbi::pbip_writer::{save_pbip_project, ExportPagePayload, ExportPbipPayload, ExportVisualPayload};
use crate::pbi::{map_pbi_visual_type, PbiProjectSummary, PbiVisualMeta};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const KINDS: [(&str, &str); 5] = [
    ("v_map", "map"),
    ("v_ribbon", "ribbonChart"),
    ("v_custom", "PBI_CV_0A1B2C3D"),
    ("v_shape", "shape"),
    ("v_image", "image"),
];

fn visual_json(name: &str, kind: &str) -> String {
    let body = match kind {
        "shape" => r##"{"visualType":"shape","objects":{"shape":[{"properties":{"tileShape":{"expr":{"Literal":{"Value":"'oval'"}}}}}],"fill":[{"properties":{"fillColor":{"solid":{"color":{"expr":{"Literal":{"Value":"'#118DFF'"}}}}}},"selector":{"id":"default"}}]}}"##.to_string(),
        "image" => r##"{"visualType":"image","objects":{"general":[{"properties":{"imageUrl":{"expr":{"ResourcePackageItem":{"PackageName":"RegisteredResources","PackageType":1,"ItemName":"logo123.png"}}}}}]}}"##.to_string(),
        _ => format!(
            r##"{{"visualType":"{kind}","query":{{"queryState":{{"Category":{{"projections":[{{"field":{{"Column":{{"Expression":{{"SourceRef":{{"Entity":"Vendas"}}}},"Property":"Cidade"}}}},"queryRef":"Vendas.Cidade","nativeQueryRef":"Cidade","active":true}}]}},"Size":{{"projections":[{{"field":{{"Measure":{{"Expression":{{"SourceRef":{{"Entity":"Vendas"}}}},"Property":"Total"}}}},"queryRef":"Vendas.Total","nativeQueryRef":"Total"}}]}}}}}},"objects":{{"bubbles":[{{"properties":{{"bubbleSize":{{"expr":{{"Literal":{{"Value":"-10D"}}}}}}}}}}]}},"drillFilterOtherVisuals":true}}"##
        ),
    };
    // CRLF, como o Power BI Desktop grava.
    format!(
        "{{\r\n  \"$schema\": \"https://developer.microsoft.com/json-schemas/fabric/item/report/definition/visualContainer/2.9.0/schema.json\",\r\n  \"name\": \"{name}\",\r\n  \"position\": {{ \"x\": 10, \"y\": 20, \"z\": 5, \"width\": 300, \"height\": 200, \"tabOrder\": 3 }},\r\n  \"visual\": {body}\r\n}}"
    )
}

const REPORT_JSON: &str = "{\r\n  \"publicCustomVisuals\": [\"PBI_CV_0A1B2C3D\"],\r\n  \"resourcePackages\": [{\"name\":\"RegisteredResources\",\"type\":\"RegisteredResources\",\"items\":[{\"name\":\"logo123.png\",\"path\":\"logo123.png\",\"type\":\"Image\"}]}]\r\n}";

fn write(path: PathBuf, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn fixture(root: &Path) -> PathBuf {
    let pbip = root.join("Vendas.pbip");
    write(pbip.clone(), r#"{"version":"1.0","artifacts":[{"report":{"path":"Vendas.Report"}}]}"#);
    let def = root.join("Vendas.Report/definition");
    write(def.join("report.json"), REPORT_JSON);
    write(root.join("Vendas.Report/StaticResources/RegisteredResources/logo123.png"), [0x89u8, b'P', b'N', b'G']);
    write(def.join("pages/p1/page.json"), "{\r\n  \"name\": \"p1\",\r\n  \"displayName\": \"Página\",\r\n  \"width\": 1280,\r\n  \"height\": 720\r\n}");
    for (name, kind) in KINDS {
        write(def.join(format!("pages/p1/visuals/{name}/visual.json")), visual_json(name, kind));
    }
    pbip
}

/// O que o app 0.14 manda de volta para um visual importado sem edição
/// (`Ribbon.tsx::handleExportPbip`, que não envia `rawJson`).
fn app_payload(v: &PbiVisualMeta) -> ExportVisualPayload {
    ExportVisualPayload {
        id: v.id.clone(),
        visual_type: v.visual_type.clone(),
        title: v.title.clone(),
        x: v.x,
        y: v.y,
        w: v.w,
        h: v.h,
        table_id: v.table_hint.clone().unwrap_or_default(),
        x_axis_field: v.category_field.clone(),
        y_axis_fields: v.value_fields.clone(),
        ..Default::default()
    }
}

fn export_payload(summary: &PbiProjectSummary) -> ExportPbipPayload {
    ExportPbipPayload {
        project_name: "Vendas".into(),
        theme_palette: Some(vec!["#000000".into()]),
        pages: summary
            .pages
            .iter()
            .map(|p| ExportPagePayload {
                id: p.id.clone(),
                name: p.name.clone(),
                width: p.width,
                height: p.height,
                visuals: p.visuals.iter().map(app_payload).collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn read_visual(root: &Path, name: &str) -> Value {
    let path = root.join(format!("Vendas.Report/definition/pages/p1/visuals/{name}/visual.json"));
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: visual.json perdido ({e})"));
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn import_keeps_every_visual_and_never_turns_it_into_a_column_chart() {
    let dir = tempfile::tempdir().unwrap();
    let summary = open_pbip_project(&fixture(dir.path()), None).unwrap();
    let got: Vec<(&str, &str)> = summary.pages[0]
        .visuals
        .iter()
        .map(|v| (v.id.as_str(), v.visual_type.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("v_custom", "unsupported"),
            ("v_image", "image"),
            ("v_map", "unsupported"),
            ("v_ribbon", "ribbon"),
            ("v_shape", "shape"),
        ]
    );
}

#[test]
fn export_over_original_keeps_visual_types_queries_and_report_json() {
    let dir = tempfile::tempdir().unwrap();
    let summary = open_pbip_project(&fixture(dir.path()), None).unwrap();
    save_pbip_project(dir.path(), &export_payload(&summary)).unwrap();

    for (name, kind) in KINDS {
        let out = read_visual(dir.path(), name);
        assert_eq!(out["visual"]["visualType"], kind, "{name}");
        let original: Value = serde_json::from_str(&visual_json(name, kind)).unwrap();
        assert_eq!(out["visual"]["query"], original["visual"]["query"], "{name}: query");
        assert_eq!(out["position"]["z"], 5, "{name}: z");
    }
    let report = fs::read_to_string(dir.path().join("Vendas.Report/definition/report.json")).unwrap();
    assert_eq!(report, REPORT_JSON, "report.json (custom visuals, recursos) não pode ser sobrescrito");
}

#[test]
fn legacy_saved_project_column_fallback_does_not_overwrite_the_map() {
    // Projeto salvo na 0.14: o mapa ficou gravado como "column".
    let dir = tempfile::tempdir().unwrap();
    let summary = open_pbip_project(&fixture(dir.path()), None).unwrap();
    let mut payload = export_payload(&summary);
    for v in &mut payload.pages[0].visuals {
        if v.visual_type == "unsupported" || v.visual_type == "ribbon" {
            v.visual_type = "column".into();
        }
    }
    payload.pages[0].visuals.retain(|v| !matches!(v.id.as_str(), "v_shape" | "v_image"));
    save_pbip_project(dir.path(), &payload).unwrap();

    for (name, kind) in KINDS {
        let out = read_visual(dir.path(), name);
        assert_eq!(out["visual"]["visualType"], kind, "{name}");
    }
    assert_eq!(read_visual(dir.path(), "v_map")["visual"]["query"]["queryState"]["Size"]["projections"][0]["queryRef"], json!("Vendas.Total"));
}

#[test]
fn old_fallback_mapping_is_still_recognised() {
    assert_eq!(map_pbi_visual_type("map"), "unsupported");
    assert_eq!(map_pbi_visual_type("columnChart"), "stacked-column");
    assert_eq!(map_pbi_visual_type("barChart"), "stacked-bar");
    assert_eq!(map_pbi_visual_type("hundredPercentStackedColumnChart"), "hundred-stacked-column");
    assert_eq!(map_pbi_visual_type("hundredPercentStackedBarChart"), "hundred-stacked-bar");
}

/// Payload como o app 0.15 manda: original + a fotografia da importação.
fn app_payload_v015(summary: &PbiProjectSummary) -> ExportPbipPayload {
    let mut payload = export_payload(summary);
    for (page, meta) in payload.pages.iter_mut().zip(&summary.pages) {
        page.baseline = Some(Box::new(page.clone()));
        page.raw_text = meta.raw_text.clone();
        page.imported_visual_ids = meta.visuals.iter().map(|v| v.id.clone()).collect();
        for (vis, m) in page.visuals.iter_mut().zip(&meta.visuals) {
            vis.pbi_visual_type = Some(m.original_visual_type.clone());
            vis.baseline = Some(Box::new(vis.clone()));
            vis.raw_text = m.raw_text.clone();
        }
    }
    payload
}

fn report_files(root: &Path) -> Vec<(String, Vec<u8>)> {
    let base = root.join("Vendas.Report");
    let mut out: Vec<_> = walkdir::WalkDir::new(&base)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e.path().strip_prefix(&base).unwrap().to_string_lossy().replace('\\', "/");
            (rel, fs::read(e.path()).unwrap())
        })
        .filter(|(rel, _)| rel != "definition.pbir" && rel != "definition/pages/pages.json")
        .collect();
    out.sort();
    out
}

#[test]
fn unedited_export_is_byte_identical_over_the_original_and_into_a_new_folder() {
    let src = tempfile::tempdir().unwrap();
    let pbip = fixture(src.path());
    let before = report_files(src.path());
    let summary = open_pbip_project(&pbip, None).unwrap();
    let mut payload = app_payload_v015(&summary);
    payload.source_pbip_path = Some(pbip.to_string_lossy().into_owned());

    save_pbip_project(src.path(), &payload).unwrap();
    assert_eq!(report_files(src.path()), before);

    let other = tempfile::tempdir().unwrap();
    save_pbip_project(other.path(), &payload).unwrap();
    assert_eq!(report_files(other.path()), before, "imagem, report.json e visuais têm de ir junto");
}

#[test]
fn editing_one_thing_rewrites_only_that_and_keeps_crlf() {
    let dir = tempfile::tempdir().unwrap();
    let summary = open_pbip_project(&fixture(dir.path()), None).unwrap();
    let mut payload = app_payload_v015(&summary);
    let map = payload.pages[0].visuals.iter_mut().find(|v| v.id == "v_map").unwrap();
    map.x = 640.0;
    save_pbip_project(dir.path(), &payload).unwrap();

    let out = read_visual(dir.path(), "v_map");
    let mut expected: Value = serde_json::from_str(&visual_json("v_map", "map")).unwrap();
    expected["position"]["x"] = json!(640.0);
    assert_eq!(out, expected);
    let text = fs::read_to_string(dir.path().join("Vendas.Report/definition/pages/p1/visuals/v_map/visual.json")).unwrap();
    assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());
}

#[test]
fn deleted_visual_is_removed_and_does_not_come_back_in_a_new_folder() {
    let src = tempfile::tempdir().unwrap();
    let pbip = fixture(src.path());
    let summary = open_pbip_project(&pbip, None).unwrap();
    let mut payload = app_payload_v015(&summary);
    payload.source_pbip_path = Some(pbip.to_string_lossy().into_owned());
    payload.pages[0].visuals.retain(|v| v.id != "v_map");

    let other = tempfile::tempdir().unwrap();
    save_pbip_project(other.path(), &payload).unwrap();
    save_pbip_project(src.path(), &payload).unwrap();
    for root in [src.path(), other.path()] {
        assert!(!root.join("Vendas.Report/definition/pages/p1/visuals/v_map").exists());
        assert!(root.join("Vendas.Report/definition/pages/p1/visuals/v_custom/visual.json").is_file());
    }
}

/// Papéis com nomes que o VetroBI não gera (`X`, `Y2`) continuam com o nome
/// original quando o usuário troca um campo.
#[test]
fn editing_fields_keeps_the_original_role_names() {
    for (kind, state, new_values, expected_roles) in [
        ("scatterChart", r#"{"X":{"projections":[{"queryRef":"V.a"}]},"Y":{"projections":[{"queryRef":"V.b"}]}}"#, vec!["b", "c"], vec!["X", "Y"]),
        ("lineClusteredColumnComboChart", r#"{"Category":{"projections":[{"queryRef":"V.a"}]},"Y":{"projections":[{"queryRef":"V.b"}]},"Y2":{"projections":[{"queryRef":"V.d"}]}}"#, vec!["b", "d", "c"], vec!["Category", "Y", "Y2"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let pbip = fixture(dir.path());
        let vj = dir.path().join("Vendas.Report/definition/pages/p1/visuals/v_map/visual.json");
        fs::write(&vj, format!(r#"{{"name":"v_map","position":{{"x":0,"y":0,"width":100,"height":100}},"visual":{{"visualType":"{kind}","query":{{"queryState":{state}}}}}}}"#)).unwrap();
        let summary = open_pbip_project(&pbip, None).unwrap();
        let mut payload = app_payload_v015(&summary);
        let vis = payload.pages[0].visuals.iter_mut().find(|v| v.id == "v_map").unwrap();
        vis.table_id = "V".into();
        vis.baseline.as_mut().unwrap().table_id = "V".into();
        vis.y_axis_fields = new_values.iter().map(|s| s.to_string()).collect();
        save_pbip_project(dir.path(), &payload).unwrap();

        let out = read_visual(dir.path(), "v_map");
        let state = out["visual"]["query"]["queryState"].as_object().unwrap();
        let mut roles: Vec<&str> = state.keys().map(String::as_str).collect();
        roles.sort();
        assert_eq!(roles, expected_roles, "{kind}");
        let all: Vec<&str> = roles
            .iter()
            .flat_map(|r| state[*r]["projections"].as_array().unwrap())
            .map(|p| p["queryRef"].as_str().unwrap())
            .collect();
        let unique: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(all.len(), unique.len(), "{kind}: campo duplicado {all:?}");
        assert!(all.iter().any(|q| q.ends_with(".c")), "{kind}");
    }
}

#[test]
fn pbix_unsupported_visual_keeps_type_and_data_roles() {
    let layout = r#"{"sections":[{"name":"s","displayName":"P","visualContainers":[{"x":1,"y":2,"width":3,"height":4,"config":"{\"name\":\"m\",\"singleVisual\":{\"visualType\":\"filledMap\",\"projections\":{\"Category\":[{\"queryRef\":\"V.Cidade\"}],\"Tooltips\":[{\"queryRef\":\"Sum(V.Total)\"}]}}}"}]}]}"#;
    let pages = crate::pbi::parse_legacy_report_json(layout).unwrap();
    let v = &pages[0].visuals[0];
    assert_eq!(v.visual_type, "unsupported");

    let dir = tempfile::tempdir().unwrap();
    let mut vis = app_payload(v);
    vis.pbi_visual_type = Some(v.original_visual_type.clone());
    vis.projections = v.projections.clone();
    vis.x_axis_field = None;
    vis.y_axis_fields = vec![];
    let payload = ExportPbipPayload {
        project_name: "Vendas".into(),
        pages: vec![ExportPagePayload { id: "s".into(), name: "P".into(), visuals: vec![vis], ..Default::default() }],
        ..Default::default()
    };
    save_pbip_project(dir.path(), &payload).unwrap();
    let out: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("Vendas.Report/definition/pages/s/visuals/m/visual.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(out["visual"]["visualType"], "filledMap");
    assert_eq!(out["visual"]["query"]["queryState"]["Category"]["projections"][0]["queryRef"], "V.Cidade");
    assert_eq!(out["visual"]["query"]["queryState"]["Tooltips"]["projections"][0]["queryRef"], "Sum(V.Total)");
}

#[test]
fn image_is_loaded_and_path_traversal_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pbip = fixture(dir.path());
    let summary = open_pbip_project(&pbip, None).unwrap();
    let img = summary.pages[0].visuals.iter().find(|v| v.id == "v_image").unwrap();
    assert_eq!(img.image_data_url.as_deref(), Some("data:image/png;base64,iVBORw=="));
    let shape = summary.pages[0].visuals.iter().find(|v| v.id == "v_shape").unwrap();
    assert_eq!((shape.shape_kind.as_deref(), shape.shape_fill.as_deref()), (Some("oval"), Some("#118DFF")));
    assert!(summary.warnings.iter().any(|w| w.contains("'map'")));

    let vj = dir.path().join("Vendas.Report/definition/pages/p1/visuals/v_image/visual.json");
    fs::write(&vj, visual_json("v_image", "image").replace("logo123.png", "../../definition/report.json")).unwrap();
    let summary = open_pbip_project(&pbip, None).unwrap();
    assert!(summary.pages[0].visuals.iter().find(|v| v.id == "v_image").unwrap().image_data_url.is_none());
}

/// Relatório PBIR real: exportar para outra pasta sem editar não muda um byte.
#[test]
#[ignore]
fn rhino_report_roundtrip() {
    let root = std::env::var("VETROBI_RHINO_ORIGINAL").map(PathBuf::from).expect("VETROBI_RHINO_ORIGINAL");
    let pbip = root.join("Rhino Bip.pbip");
    let summary = open_pbip_project(&pbip, None).unwrap();
    let mut payload = app_payload_v015(&summary);
    payload.project_name = "Rhino Bip".into();
    payload.source_pbip_path = Some(pbip.to_string_lossy().into_owned());
    let out = tempfile::tempdir().unwrap();
    save_pbip_project(out.path(), &payload).unwrap();

    let mut checked = 0;
    let base = root.join("Rhino Bip.Report");
    for e in walkdir::WalkDir::new(&base).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        let rel = e.path().strip_prefix(&base).unwrap();
        if rel.starts_with(".pbi") {
            continue;
        }
        let got = fs::read(out.path().join("Rhino Bip.Report").join(rel)).unwrap_or_else(|_| panic!("faltou {rel:?}"));
        assert!(got == fs::read(e.path()).unwrap(), "difere: {rel:?}");
        checked += 1;
    }
    assert!(checked > 35, "{checked}");
}
