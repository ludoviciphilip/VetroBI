// SPDX-License-Identifier: 0BSD
//! Differential tests for the measure compiler: the real shapes of a
//! finance model (measure chains over `SUMX` with a row `IF`, nested
//! `CALCULATE`, `VAR`/`SWITCH`, a disconnected structure table, time
//! intelligence), by year, by month and without an axis, plus one case per
//! refusal.

use super::tests_differential::{open_mem, try_pushdown};
use super::*;
use crate::dax::query_planner::{execute_visual_query_forced as execute_visual_query_with_conn, NativeGroupLevel};
use crate::dax::{DaxMeasureInput, DaxModelSyncPayload, DaxRelationshipInput, DaxTableInput, NativeFilterInput};
use serde_json::json;

const MEASURES: &[(&str, &str)] = &[
    ("Valor Assinado", r#"SUMX(fLanc, fLanc[Valor] * IF(fLanc[Tipo] == "Entrada", 1, -1))"#),
    ("Resultado DRE", r#"CALCULATE([Valor Assinado], dCategorias[DRE] == "Sim")"#),
    ("Faturamento", r#"CALCULATE([Resultado DRE], dCategorias[Grupo DRE] = "Receita Bruta")"#),
    ("Comissao", r#"CALCULATE([Resultado DRE] * 0.1, dCategorias[Categoria] == "Receita")"#),
    ("Imposto", r#"CALCULATE([Resultado DRE] * 0.10, dCategorias[Categoria] == "Receita")"#),
    (
        "Margem",
        r#"CALCULATE([Resultado DRE] - [Comissao] - [Imposto], dCategorias[Grupo DRE] IN {"Receita Bruta", "(-) Custos Variaveis"})"#,
    ),
    (
        "DRE",
        r#"VAR _linha = SELECTEDVALUE(dEstrutura[Linha], "Resultado")
        VAR _rec = CALCULATE([Resultado DRE], dCategorias[Grupo DRE] = "Receita Bruta")
        VAR _imp = -[Imposto]
        VAR _cv = CALCULATE([Resultado DRE], dCategorias[Grupo DRE] = "(-) Custos Variaveis")
        VAR _liq = _rec + _imp
        VAR _res = _liq + _cv - _liq * 0.02
        RETURN SWITCH(_linha, "Receita Bruta", _rec, "Imposto", _imp, "Receita Liquida", _liq, "Resultado", _res)"#,
    ),
    ("AV", r#"DIVIDE([DRE], CALCULATE([Resultado DRE], dCategorias[Grupo DRE] = "Receita Bruta"))"#),
    ("Lucro Passado", r#"CALCULATE([DRE], REMOVEFILTERS(dCalendario), DATEADD(dCalendario[Data], -1, MONTH))"#),
    ("Variacao", r#"DIVIDE([DRE] - [Lucro Passado], [Lucro Passado], "Err")"#),
    ("Fat Passado", r#"CALCULATE([Resultado DRE], dCategorias[Categoria] == "Receita", DATEADD(dCalendario[Data], -1, MONTH))"#),
    ("YoY", r#"CALCULATE([Faturamento], SAMEPERIODLASTYEAR(dCalendario[Data]))"#),
    ("Pedagio", r#"CALCULATE([Resultado DRE], fLanc[Descricao] = "Pedagio")"#),
    ("Saida de Caixa", r#"CALCULATE([Valor Assinado], dCategorias[Saida])"#),
    ("Keep", r#"CALCULATE([Resultado DRE], KEEPFILTERS(dCategorias[Categoria] = "Receita"))"#),
    ("Sem categoria", r#"CALCULATE([Valor Assinado], REMOVEFILTERS(dCategorias))"#),
    ("Sem tudo", r#"CALCULATE([Valor Assinado], ALL(dCategorias[Categoria]), ALL(dCalendario[Ano]))"#),
    ("Receita no todo", r#"DIVIDE([Faturamento], [Sem categoria])"#),
    ("Constante", r#"(-[Comissao] + 3350) * 0.08"#),
    ("Aninhado", r#"CALCULATE(CALCULATE([Valor Assinado], dCategorias[Categoria] = "Receita"), dCategorias[Categoria] = "Fretes", dCategorias[DRE] = "Sim")"#),
    ("Media", r#"AVERAGEX(fLanc, fLanc[Valor] * IF(fLanc[Tipo] = "Entrada", 1, -1))"#),
    ("Menor", r#"MINX(fLanc, IF(fLanc[Valor] > 100, fLanc[Valor], BLANK()))"#),
    ("Maior", r#"MAXX(fLanc, SWITCH(fLanc[Tipo], "Entrada", fLanc[Valor], "Saida", -fLanc[Valor], 0))"#),
    ("Contagem", r#"COUNTX(fLanc, IF(RELATED(dCategorias[DRE]) = "Sim", fLanc[Valor]))"#),
    ("Linhas", r#"COUNTROWS(fLanc) + DISTINCTCOUNT(fLanc[Descricao]) + COUNT(fLanc[Valor])"#),
    ("Zero vezes", r#"SUMX(fLanc, fLanc[Valor] * 0) * BLANK() + SUM(fLanc[Valor]) * 1"#),
    ("Extremos", r#"MAX(fLanc[Valor]) * 0.3 + MIN(fLanc[Valor]) + AVERAGE(fLanc[Valor])"#),
    ("Abertura", r#"SUM(fAberturas[Valor])"#),
    ("Fechamento", r#"[Abertura] + [Valor Assinado]"#),
    // CALCULATE semantics of the DAX compatibility work.
    ("Mesma coluna", r#"CALCULATE([Valor Assinado], dCategorias[Categoria] IN {"Receita", "Fretes"}, dCategorias[Categoria] IN {"Fretes", "Diesel"})"#),
    ("Keep com filtro", r#"CALCULATE([Valor Assinado], KEEPFILTERS(dCategorias[Categoria] IN {"Fretes", "Diesel"}), dCategorias[Categoria] IN {"Receita", "Fretes"})"#),
    ("Sem fato", r#"CALCULATE([Valor Assinado], ALL(fLanc))"#),
    ("Remove fato", r#"CALCULATE([Valor Assinado], REMOVEFILTERS(fLanc), dCategorias[Categoria] = "Diesel")"#),
    ("Exceto grupo", r#"CALCULATE([Valor Assinado], ALLEXCEPT(fLanc, dCategorias[Grupo DRE]))"#),
    ("Sem calendario", r#"CALCULATE([Valor Assinado], REMOVEFILTERS(dCalendario[Data]))"#),
    // Iterators over a dimension column (context transition per member).
    (
        "Gestao",
        r#"SUMX(VALUES(dCalendario[Mes]),
            VAR _fat = [Faturamento]
            VAR _taxa = SWITCH(TRUE(), _fat <= 100, 0.02, _fat <= 300, 0.025, 0.03)
            RETURN [Margem] * _taxa)"#,
    ),
    ("Gestao passada", r#"CALCULATE([Gestao], REMOVEFILTERS(dCalendario), DATEADD(dCalendario[Data], -1, MONTH))"#),
    ("DRE com gestao", r#"[Faturamento] - [Gestao]"#),
    ("Media mensal", r#"AVERAGEX(VALUES(dCalendario[Mes]), [Faturamento])"#),
    ("Meses", r#"COUNTX(DISTINCT(dCalendario[Mes]), [Faturamento])"#),
    ("Pior mes", r#"MINX(VALUES(dCalendario[Mes]), dCalendario[Mes] * [Valor Assinado])"#),
    ("Melhor categoria", r#"MAXX(VALUES(dCategorias[Categoria]), [Valor Assinado])"#),
    ("Por categoria", r#"SUMX(VALUES(dCategorias[Categoria]), [Valor Assinado] * 2)"#),
    ("Sem transicao", r#"SUMX(VALUES(dCalendario[Mes]), SUM(fLanc[Valor]))"#),
    ("Iter remove", r#"SUMX(VALUES(dCalendario[Mes]), CALCULATE([Valor Assinado], REMOVEFILTERS(dCalendario)))"#),
    ("Iter calculate", r#"SUMX(VALUES(dCalendario[Mes]), CALCULATE(SUM(fLanc[Valor]), dCategorias[Categoria] = "Diesel"))"#),
    // Refused shapes.
    ("Filtro fato", r#"CALCULATE([Valor Assinado], FILTER(fLanc, fLanc[Valor] > 50))"#),
    ("Argumento estranho", r#"CALCULATE([Valor Assinado], ALLSELECTED(dCategorias))"#),
    ("Iter variavel externa", r#"VAR _k = 2 RETURN SUMX(VALUES(dCalendario[Mes]), [Faturamento] * _k)"#),
    ("Iter aninhado", r#"SUMX(VALUES(dCalendario[Ano]), SUMX(VALUES(dCalendario[Mes]), [Faturamento]))"#),
    ("Ref no iterador", r#"SUMX(dCategorias, [Valor Assinado])"#),
    ("Filtro tabela", r#"SUMX(FILTER(fLanc, fLanc[Valor] > 10), fLanc[Valor])"#),
    ("Calc no iterador", r#"SUMX(fLanc, CALCULATE(SUM(fLanc[Valor])))"#),
    ("Divisao linha", r#"SUMX(fLanc, fLanc[Valor] / fLanc[Valor])"#),
    ("Predicado agregado", r#"CALCULATE([Valor Assinado], FILTER(dCategorias, [Valor Assinado] > 0))"#),
    ("Userel", r#"CALCULATE([Valor Assinado], USERELATIONSHIP(fLanc[Data], dCalendario[Data]))"#),
    ("Ciclo", r#"[Ciclo 2]"#),
    ("Ciclo 2", r#"[Ciclo]"#),
    ("Sobre dimensao", r#"SUMX(dCategorias, dCategorias[Peso])"#),
];

/// `Ciclo` is left out of the runs: the engine itself answers it with BLANK.
const REFUSED: &[&str] = &[
    "Ref no iterador",
    "Filtro tabela",
    "Calc no iterador",
    "Divisao linha",
    "Predicado agregado",
    "Userel",
    "Ciclo",
    "Sobre dimensao",
    "Filtro fato",
    "Argumento estranho",
    "Iter variavel externa",
    "Iter aninhado",
    // Only a two-way side table: nothing for SQL to add up.
    "Abertura",
];

fn rel(from: &str, fc: &str, to: &str, tc: &str, dir: &str, card: &str) -> DaxRelationshipInput {
    DaxRelationshipInput {
        from_table: from.into(),
        from_column: fc.into(),
        to_table: to.into(),
        to_column: tc.into(),
        cross_filter_direction: dir.into(),
        is_active: true,
        cardinality: card.into(),
    }
}

/// A finance star with blanks everywhere they hurt: NULL value, NULL type,
/// lowercase type, orphan and NULL category keys, months without rows and a
/// two-way 1:1 side table of opening balances.
fn finance(conn: &Connection) -> DaxModel {
    conn.execute_batch(
        "CREATE TABLE dCategorias (Categoria VARCHAR, \"Grupo DRE\" VARCHAR, DRE VARCHAR, Saida BOOLEAN, Peso DOUBLE);
         INSERT INTO dCategorias VALUES
           ('Receita', 'Receita Bruta', 'Sim', FALSE, 1), ('Fretes', 'Receita Bruta', 'Sim', FALSE, 2),
           ('Diesel', '(-) Custos Variaveis', 'Sim', TRUE, 3), ('Aporte', NULL, 'Nao', NULL, NULL),
           ('Sem uso', '(-) Investimentos', 'Sim', TRUE, 4);
         CREATE TABLE dCalendario AS
           SELECT CAST(d AS DATE) AS Data, CAST(year(d) AS BIGINT) AS Ano, CAST(month(d) AS BIGINT) AS Mes
           FROM range(DATE '2025-01-01', DATE '2027-01-01', INTERVAL 1 DAY) t(d);
         CREATE TABLE dEstrutura (Linha VARCHAR, Ordem BIGINT);
         INSERT INTO dEstrutura VALUES ('Receita Bruta', 1), ('Imposto', 2), ('Receita Liquida', 3),
           ('Resultado', 4), ('Nada', 5);
         CREATE TABLE fLanc (Data DATE, Categoria VARCHAR, Valor DOUBLE, Tipo VARCHAR, Descricao VARCHAR);
         INSERT INTO fLanc
           SELECT CAST(DATE '2025-01-03' + to_days(CAST(i * 3 AS INTEGER)) AS DATE),
             ['Receita', 'Receita', 'Fretes', 'Diesel', 'Diesel', 'Aporte', 'receita'][1 + i % 7],
             round(17.13 * (1 + i % 11) + 0.0001 * i, 4),
             CASE WHEN i % 13 = 0 THEN 'entrada' WHEN i % 7 IN (3, 4) THEN 'Saida' WHEN i % 29 = 0 THEN NULL ELSE 'Entrada' END,
             ['Pedagio', 'Posto', 'Cliente', NULL, ''][1 + i % 5]
           FROM range(0, 220) t(i) WHERE i % 90 NOT BETWEEN 40 AND 52;
         INSERT INTO fLanc VALUES
           (DATE '2026-03-10', 'Inexistente', 1000.5, 'Entrada', 'Cliente'),
           (DATE '2026-03-11', NULL, 7.25, 'Saida', 'Posto'),
           (DATE '2026-04-11', 'Receita', NULL, 'Entrada', 'Posto'),
           (NULL, 'Receita', 3.0, 'Entrada', 'Cliente');
         CREATE TABLE fAberturas (Data DATE, Valor DOUBLE);
         INSERT INTO fAberturas VALUES (DATE '2026-01-01', 100), (DATE '2026-03-10', 250.5);",
    )
    .expect("seed finance fixture");
    let tables: &[(&str, &[&str])] = &[
        ("dCategorias", &["text", "text", "text", "boolean", "number"]),
        ("dCalendario", &["date", "number", "number"]),
        ("dEstrutura", &["text", "number"]),
        ("fLanc", &["date", "text", "currency", "text", "text"]),
        ("fAberturas", &["date", "currency"]),
    ];
    let mut inputs = Vec::new();
    let mut loaded = HashMap::new();
    for (name, types) in tables {
        let decl: Vec<Option<String>> = types.iter().map(|t| Some(t.to_string())).collect();
        let data = super::super::duckdb_load::load_table_from_duckdb(conn, name, &decl).expect("load");
        loaded.insert(name.to_lowercase(), (1u64, data));
        inputs.push(DaxTableInput {
            name: name.to_string(),
            column_types: decl,
            duckdb_table: Some(name.to_string()),
            ..Default::default()
        });
    }
    let relationships = vec![
        rel("fLanc", "Categoria", "dCategorias", "Categoria", "single", "N:1"),
        rel("fLanc", "Data", "dCalendario", "Data", "single", "N:1"),
        rel("dCalendario", "Data", "fAberturas", "Data", "both", "1:1"),
    ];
    let measures = MEASURES
        .iter()
        .map(|(n, f)| DaxMeasureInput {
            name: n.to_string(),
            table_name: "fLanc".into(),
            formula: f.to_string(),
            format_string: None,
        })
        .collect();
    let mut model = DaxModel::new();
    model.sync_from_payload_with_duckdb(
        DaxModelSyncPayload { functions: vec![], tables: inputs, relationships, measures },
        loaded,
    );
    model
}

fn visual(kind: &str, x: Option<&str>, y: &[&str], filters: Vec<NativeFilterInput>) -> NativeVisualQueryRequest {
    NativeVisualQueryRequest {
        visual_id: "v".into(),
        visual_type: kind.into(),
        table_id: "fLanc".into(),
        x_axis_field: x.map(str::to_string),
        y_axis_fields: y.iter().map(|s| s.to_string()).collect(),
        aggregation: Some("SUM".into()),
        filters,
        ..Default::default()
    }
}

fn filter(table: &str, column: &str, values: serde_json::Value) -> NativeFilterInput {
    NativeFilterInput {
        table_id: table.into(),
        column: column.into(),
        values: values.as_array().expect("array").clone(),
        operator: None,
    }
}

fn close(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => (x.is_nan() && y.is_nan()) || x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()),
        (None, None) => true,
        _ => false,
    }
}

/// Difference between pushdown and engine, `Ok(None)` when equal.
fn compare(model: &DaxModel, conn: &Connection, r: &NativeVisualQueryRequest) -> Result<Option<String>, String> {
    let engine = execute_visual_query(model, r).expect("DAX path");
    let pd = try_pushdown(model, conn, r, "SUM", Instant::now())?;
    let same = pd.categories == engine.categories
        && pd.category_keys == engine.category_keys
        && pd.legend_keys == engine.legend_keys
        && pd.series.len() == engine.series.len()
        && pd.series.iter().zip(&engine.series).all(|(a, b)| {
            a.name == b.name && a.data.len() == b.data.len() && a.data.iter().zip(&b.data).all(|(x, y)| close(*x, *y))
        });
    Ok((!same).then(|| {
        format!(
            "{:?} by {:?}\n pushdown {:?} {:?}\n engine   {:?} {:?}",
            r.y_axis_fields,
            r.x_axis_field,
            pd.categories,
            pd.series.iter().map(|s| (&s.name, &s.data)).collect::<Vec<_>>(),
            engine.categories,
            engine.series.iter().map(|s| (&s.name, &s.data)).collect::<Vec<_>>(),
        )
    }))
}

fn filter_sets() -> Vec<Vec<NativeFilterInput>> {
    vec![
        vec![],
        vec![filter("dCalendario", "Ano", json!([2026]))],
        vec![filter("dCategorias", "Categoria", json!(["Receita", "Diesel"]))],
        vec![
            filter("fLanc", "Descricao", json!(["Pedagio", "Cliente", null])),
            filter("dCalendario", "Mes", json!([3, 4])),
        ],
        vec![NativeFilterInput {
            operator: Some("between".into()),
            ..filter("dCalendario", "Data", json!(["2025-11-15", "2026-03-20"]))
        }],
        vec![filter("dCategorias", "Grupo DRE", json!([null, "(-) Custos Variaveis"]))],
    ]
}

fn assert_all(kind: &str, x: Option<&str>) {
    let conn = open_mem();
    let model = finance(&conn);
    let mut failures = Vec::new();
    for filters in filter_sets() {
        for (m, _) in MEASURES.iter().filter(|(n, _)| !REFUSED.contains(n) && *n != "Ciclo 2") {
            let r = visual(kind, x, &[m], filters.clone());
            let ids: Vec<String> = filters.iter().map(|f| format!("{}={:?}", f.column, f.values)).collect();
            match compare(&model, &conn, &r) {
                Ok(None) => {}
                Ok(Some(diff)) => failures.push(format!("{diff}\n filters {ids:?}")),
                // A filter set can leave nothing for SQL to add up.
                Err(e) => failures.push(format!("{m} by {x:?} {ids:?}: refused: {e}")),
            }
        }
    }
    let shown = failures.iter().take(8).cloned().collect::<Vec<_>>().join("\n---\n");
    assert!(failures.is_empty(), "{} differences:\n{shown}", failures.len());
}

#[test]
fn every_measure_shape_matches_the_engine_without_axis() {
    assert_all("card", None);
}

#[test]
fn every_measure_shape_matches_the_engine_by_year() {
    assert_all("column", Some("dCalendario.Ano"));
}

#[test]
fn every_measure_shape_matches_the_engine_by_month() {
    assert_all("column", Some("dCalendario.Mes"));
}

#[test]
fn every_measure_shape_matches_the_engine_by_category_overriding_the_axis() {
    assert_all("column", Some("dCategorias.Categoria"));
}

#[test]
fn every_measure_shape_matches_the_engine_by_disconnected_structure() {
    assert_all("matrix", Some("dEstrutura.Linha"));
}

#[test]
fn every_measure_shape_matches_the_engine_by_fact_column() {
    assert_all("column", Some("fLanc.Descricao"));
}

#[test]
fn legend_and_date_hierarchy_match_the_engine() {
    let conn = open_mem();
    let model = finance(&conn);
    for m in ["Valor Assinado", "Faturamento", "Fat Passado", "Sem categoria"] {
        let mut legend = visual("column", Some("dCalendario.Mes"), &[m], vec![]);
        legend.legend_field = Some("dCategorias.Grupo DRE".into());
        assert_eq!(compare(&model, &conn, &legend), Ok(None), "legend {m}");
        let mut levels = visual("column", None, &[m], vec![]);
        levels.x_axis_field = Some("dCalendario.Data".into());
        levels.category_levels =
            vec![NativeGroupLevel { field: "dCalendario.Data".into(), date_part: Some("month".into()) }];
        assert_eq!(compare(&model, &conn, &levels), Ok(None), "date part {m}");
    }
}

#[test]
fn each_refused_shape_falls_back_with_a_reason_and_the_engine_answer() {
    let conn = open_mem();
    let model = finance(&conn);
    for m in REFUSED {
        for x in [None, Some("dCalendario.Ano")] {
            let r = visual(if x.is_some() { "column" } else { "card" }, x, &[m], vec![]);
            let reason = try_pushdown(&model, &conn, &r, "SUM", Instant::now()).expect_err(m);
            let engine = execute_visual_query(&model, &r).expect("DAX path");
            let via = execute_visual_query_with_conn(&model, &r, Some(&conn)).expect("fallback");
            assert_eq!(via.engine, "rust-native", "{m}");
            assert!(via.diagnostic.expect("reason").contains(&reason), "{m}: {reason}");
            assert_eq!(via.categories, engine.categories, "{m}");
            for (a, b) in via.series.iter().zip(&engine.series) {
                assert!(a.data.iter().zip(&b.data).all(|(x, y)| close(*x, *y)), "{m}");
            }
        }
    }
}

#[test]
fn one_refused_measure_does_not_drop_the_others_from_sql() {
    let conn = open_mem();
    let model = finance(&conn);
    let y = ["Faturamento", "Filtro tabela", "DRE"];
    for (kind, x) in [("multi-card", None), ("column", Some("dCalendario.Mes")), ("column", Some("dCalendario.Ano"))] {
        let r = visual(kind, x, &y, vec![]);
        assert_eq!(compare(&model, &conn, &r), Ok(None), "{x:?}");
        let pd = try_pushdown(&model, &conn, &r, "SUM", Instant::now()).expect("partial");
        assert!(pd.diagnostic.expect("note").contains("Filtro tabela"));
    }
}

#[test]
fn a_deep_measure_chain_shares_aggregates_instead_of_growing_the_sql() {
    let conn = open_mem();
    let mut model = finance(&conn);
    // Each level references the previous one twice: 2^40 if expanded.
    let mut prev = "Valor Assinado".to_string();
    for i in 0..40 {
        let name = format!("n{i}");
        model.measures.insert(
            name.clone(),
            DaxMeasureInput {
                name: name.clone(),
                table_name: "fLanc".into(),
                formula: format!("[{prev}] + [{prev}] * 0"),
                format_string: None,
            },
        );
        prev = name;
    }
    let base = crate::dax::build_filter_context(&[], &model);
    let mut c = compile::Compiler::new(&model, &conn, Vec::new());
    c.field("fLanc", &prev, "SUM", &base).expect("compile");
    assert_eq!(c.leaves.len(), 1);
}

/// Hand-derived anchors: parity alone would not notice both paths being wrong.
#[test]
fn calculate_arguments_on_one_column_intersect_and_unknown_ones_are_errors() {
    let conn = open_mem();
    let model = finance(&conn);
    let card = |m: &str| visual("card", None, &[m], vec![]);
    let value = |m: &str| {
        try_pushdown(&model, &conn, &card(m), "SUM", Instant::now()).expect(m).series[0].data[0]
    };
    let fretes: f64 = conn
        .query_row(
            "SELECT SUM(Valor * CASE WHEN LOWER(Tipo) = 'entrada' THEN 1 ELSE -1 END) \
             FROM fLanc WHERE Categoria = 'Fretes'",
            [],
            |r| r.get(0),
        )
        .expect("oracle");
    assert!(close(value("Mesma coluna"), Some(fretes)), "{:?} != {fretes}", value("Mesma coluna"));
    assert!(close(value("Keep com filtro"), Some(fretes)));

    // ALL(fact) drops the dimension filters and a 'between' on them.
    let between = NativeFilterInput {
        operator: Some("between".into()),
        ..filter("dCalendario", "Data", json!(["2026-01-01", "2026-01-31"]))
    };
    let all = |m: &str, f: Vec<NativeFilterInput>| {
        let r = visual("card", None, &[m], f);
        try_pushdown(&model, &conn, &r, "SUM", Instant::now()).expect(m).series[0].data[0]
    };
    let filters = vec![between, filter("dCategorias", "Categoria", json!(["Diesel"]))];
    assert!(close(all("Sem fato", filters), all("Valor Assinado", vec![])));

    model_error(&model, &conn, "CALCULATE([Valor Assinado], SEMFILTRO(dCategorias))");
}

fn model_error(model: &DaxModel, conn: &Connection, formula: &str) {
    let mut model = model.clone();
    model.measures.insert(
        "erro".into(),
        DaxMeasureInput {
            name: "erro".into(),
            table_name: "fLanc".into(),
            formula: formula.into(),
            format_string: None,
        },
    );
    let r = visual("card", None, &["erro"], vec![]);
    try_pushdown(&model, conn, &r, "SUM", Instant::now()).expect_err("unknown argument");
    // The visual path still shows a failing measure as BLANK/0, so ask the
    // evaluator itself.
    model.evaluate_dax("[erro]", &FilterContext::default()).expect_err("the engine rejects it too");
}
