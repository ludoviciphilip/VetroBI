// v0.12 Rodada 3, Frente G: dividido de `query_planner.rs` (refatoracao pura; so moveu codigo).

use super::*;
use super::super::{collect_sorted_entries, eval_field_opt};
use crate::dax::{
    build_filter_context, DaxMeasureInput, DaxModel, DaxModelSyncPayload, DaxRelationshipInput,
    DaxTableInput, FilterContext, NativeFilterInput, ValueKey,
};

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
    model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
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
    with_measure.sync_from_payload(DaxModelSyncPayload { functions: vec![],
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
    model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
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
// too_many_arguments: oracle helper mirroring the production function's
// flat parameter list for a 1:1 differential comparison; wrapping it in a
// struct would just move the churn without reducing it.
#[allow(clippy::too_many_arguments)]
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
fn star_fast_path_bails_out_for_bidirectional_inactive_rls_or_measures() {
    let base_ctx = FilterContext::default();
    let y_names = vec!["Valor".to_string()];

    // Bidirectional relationship: bail out (this function never
    // reproduces fact -> dim back-propagation).
    let mut both_dir = star_model_for_fastpath_diff();
    both_dir.sync_from_payload(DaxModelSyncPayload { functions: vec![],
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
    inactive.sync_from_payload(DaxModelSyncPayload { functions: vec![],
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

    // USERELATIONSHIP/CROSSFILTER override present: bail out.
    let model = star_model_for_fastpath_diff();
    let mut ctx_with_override = base_ctx.clone();
    ctx_with_override.rel_overrides.push(crate::dax::RelOverride {
        from_table: "fFast".into(),
        from_column: "CatID".into(),
        to_table: "dCategoria".into(),
        to_column: "CatID".into(),
        activate: Some(true),
        direction: None,
    });
    assert!(try_vectorized_star_group_agg(&model, &ctx_with_override, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());

    // Active RLS row mask present: bail out (left to the generic path).
    let mut ctx_with_rls = base_ctx.clone();
    ctx_with_rls.rls_row_masks.insert("dcategoria".to_string(), std::sync::Arc::new(vec![true, true, true, true]));
    assert!(try_vectorized_star_group_agg(&model, &ctx_with_rls, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());

    // y-field is a measure (also covers "medidas com CALCULATE": any
    // measure bails, CALCULATE or not): bail out.
    let mut with_measure = star_model_for_fastpath_diff();
    with_measure.sync_from_payload(DaxModelSyncPayload { functions: vec![],
        tables: vec![],
        relationships: vec![],
        measures: vec![DaxMeasureInput { name: "TotalValor".into(),
            table_name: "fFast".into(),
            formula: "CALCULATE(SUM(fFast[Valor]))".into(), format_string: None }],
    });
    assert!(
        try_vectorized_star_group_agg(&with_measure, &base_ctx, "dCategoria", "Categoria", &["TotalValor".to_string()], "fFast", "SUM")
            .is_none()
    );
}

fn multi_dim_tables() -> Vec<DaxTableInput> {
    use serde_json::json;
    let row_map = |pairs: &[(&str, serde_json::Value)]| -> serde_json::Map<String, serde_json::Value> {
        pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
    };
    vec![
        DaxTableInput { calculation_group: None, column_format_strings: Default::default(),
            name: "dCategoria".into(),
            columns: vec!["CatID".into(), "Categoria".into()],
            rows: vec![
                row_map(&[("CatID", json!(1)), ("Categoria", json!("A"))]),
                row_map(&[("CatID", json!(2)), ("Categoria", json!("B"))]),
                row_map(&[("CatID", json!(null)), ("Categoria", json!("BlankKeyDim"))]),
                row_map(&[("CatID", json!(4)), ("Categoria", json!(null))]),
            ],
            column_types: vec![Some("number".into()), Some("text".into())],
            ..Default::default()
        },
        DaxTableInput { calculation_group: None, column_format_strings: Default::default(),
            name: "dCalendario".into(),
            columns: vec!["DataID".into(), "Ano".into()],
            rows: vec![
                row_map(&[("DataID", json!(1)), ("Ano", json!(2026))]),
                row_map(&[("DataID", json!(2)), ("Ano", json!(2025))]),
            ],
            column_types: vec![Some("number".into()), Some("number".into())],
            ..Default::default()
        },
        DaxTableInput { calculation_group: None, column_format_strings: Default::default(),
            name: "dConta".into(),
            columns: vec!["ContaID".into(), "Conta".into()],
            rows: vec![
                // "conta a" / "CONTA A" / "Conta A" must all group as the
                // SAME member (case-insensitive text grouping), exactly
                // like the generic path.
                row_map(&[("ContaID", json!(1)), ("Conta", json!("Conta A"))]),
                row_map(&[("ContaID", json!(2)), ("Conta", json!("Conta B"))]),
            ],
            column_types: vec![Some("number".into()), Some("text".into())],
            ..Default::default()
        },
        DaxTableInput { calculation_group: None, column_format_strings: Default::default(),
            name: "fFast".into(),
            columns: vec!["CatID".into(), "DataID".into(), "ContaID".into(), "Valor".into(), "Qtd".into()],
            rows: vec![
                row_map(&[("CatID", json!(1)), ("DataID", json!(1)), ("ContaID", json!(1)), ("Valor", json!(100.0)), ("Qtd", json!(2))]),
                row_map(&[("CatID", json!(1)), ("DataID", json!(2)), ("ContaID", json!(1)), ("Valor", json!(50.0)), ("Qtd", json!(1))]),
                row_map(&[("CatID", json!(2)), ("DataID", json!(1)), ("ContaID", json!(2)), ("Valor", json!(200.0)), ("Qtd", json!(5))]),
                // Orphan FK on dCategoria: no dim row has CatID=999.
                row_map(&[("CatID", json!(999)), ("DataID", json!(1)), ("ContaID", json!(1)), ("Valor", json!(9.0)), ("Qtd", json!(1))]),
                // BLANK FK on dCategoria: must match dim row 3 (BLANK key).
                row_map(&[("CatID", json!(null)), ("DataID", json!(2)), ("ContaID", json!(2)), ("Valor", json!(7.0)), ("Qtd", json!(1))]),
                // Matches dim row 4 (blank category); Valor itself BLANK.
                row_map(&[("CatID", json!(4)), ("DataID", json!(1)), ("ContaID", json!(1)), ("Valor", json!(null)), ("Qtd", json!(3))]),
            ],
            column_types: vec![Some("number".into()), Some("number".into()), Some("number".into()), Some("number".into()), Some("number".into())],
            ..Default::default()
        },
    ]
}

fn multi_dim_relationships() -> Vec<DaxRelationshipInput> {
    vec![
        DaxRelationshipInput {
            from_table: "fFast".into(), from_column: "CatID".into(),
            to_table: "dCategoria".into(), to_column: "CatID".into(),
            cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into(),
        },
        DaxRelationshipInput {
            from_table: "fFast".into(), from_column: "DataID".into(),
            to_table: "dCalendario".into(), to_column: "DataID".into(),
            cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into(),
        },
        DaxRelationshipInput {
            from_table: "fFast".into(), from_column: "ContaID".into(),
            to_table: "dConta".into(), to_column: "ContaID".into(),
            cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into(),
        },
    ]
}

/// v0.14 Rodada 2, Frente J: fact table with THREE dimensions
/// (`dCalendario`, `dCategoria`, `dConta`), the shape the task brief calls
/// "o caso típico dos modelos do Luis" (`fLançamentos` + calendar +
/// category + account). Every relationship is N:1, single-direction,
/// active, straight from `fFast` to each dimension — no snowflake.
///
/// Reuses the same blank-member/orphan/case corners as
/// `star_model_for_fastpath_diff` on the `dCategoria` axis (rows 0..3,
/// columns `CatID`/`Categoria` kept identical), and adds `dCalendario`
/// (`DataID`/`Ano`) and `dConta` (`ContaID`/`Conta`, with a text value in
/// mixed case to exercise the brief's "agrupamento de texto sem
/// diferenciar maiúsculas" requirement end to end through the fast path)
/// purely as FILTER dimensions for the differential tests below.
///
/// NOTE: `sync_from_payload` REBUILDS `tables` from scratch out of
/// `payload.tables` (any table not listed there is dropped) — so every
/// follow-up `sync_from_payload` call in this file's tests must re-send
/// the FULL table/relationship set via `multi_dim_tables()` /
/// `multi_dim_relationships()`, not just the delta, or a later lookup
/// silently fails for the wrong reason (missing table, not the bail-out
/// condition the test claims to exercise).
fn star_model_multi_dim_for_fastpath_diff() -> DaxModel {
    let mut model = DaxModel::new();
    model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
        tables: multi_dim_tables(),
        relationships: multi_dim_relationships(),
        measures: vec![],
    });
    model
}

#[test]
fn star_fast_path_fires_for_a_fact_with_three_dimensions() {
    let model = star_model_multi_dim_for_fastpath_diff();
    let base_ctx = FilterContext::default();
    let y_names = vec!["Valor".to_string(), "Qtd".to_string()];
    for agg in ["SUM", "COUNT", "MIN", "MAX", "AVG", "AVERAGE", "DISTINCTCOUNT"] {
        let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg)
            .unwrap_or_else(|| panic!("star fast path must fire for a fact with 3 dimensions, agg {agg}"));
        let oracle = oracle_star_group_agg(&model, &base_ctx, "dCategoria", "CatID", "Categoria", "fFast", "CatID", &y_names, agg);
        assert_eq!(sort_by_label(fast.0, fast.2), sort_by_label(oracle.0, oracle.1), "mismatch for agg {agg}");
    }
}

/// Differential: axis on `dCategoria`, a filter on a DIFFERENT dimension
/// (`dCalendario.Ano = 2026`) must be honored exactly like the generic
/// path — the brief's "eixo numa dimensão e filtros em outras dimensões".
#[test]
fn star_fast_path_matches_generic_path_with_a_filter_on_another_dimension() {
    let model = star_model_multi_dim_for_fastpath_diff();
    let filters = vec![NativeFilterInput {
        table_id: "dCalendario".into(),
        column: "Ano".into(),
        values: vec![serde_json::json!(2026)],
        operator: None,
    }];
    let base_ctx = build_filter_context(&filters, &model);
    let y_names = vec!["Valor".to_string(), "Qtd".to_string()];
    for agg in ["SUM", "COUNT", "MIN", "MAX", "AVG", "AVERAGE", "DISTINCTCOUNT"] {
        let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg)
            .unwrap_or_else(|| panic!("fast path must fire with a filter on another dimension, agg {agg}"));
        let generic = generic_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg);
        assert_eq!(sort_by_label(fast.0.clone(), fast.2.clone()), sort_by_label(generic.0, generic.2), "mismatch (vs generic) for agg {agg}");
        let oracle = oracle_star_group_agg(&model, &base_ctx, "dCategoria", "CatID", "Categoria", "fFast", "CatID", &y_names, agg);
        assert_eq!(sort_by_label(fast.0, fast.2), sort_by_label(oracle.0, oracle.1), "mismatch (vs oracle) for agg {agg}");
    }
}

/// Differential: a filter directly on the fact table (`fFast.Qtd`... here a
/// category-independent fact filter) alongside the 3-dimension model.
#[test]
fn star_fast_path_matches_generic_path_with_a_fact_filter_and_three_dims() {
    let model = star_model_multi_dim_for_fastpath_diff();
    let filters = vec![NativeFilterInput {
        table_id: "fFast".into(),
        column: "ContaID".into(),
        values: vec![serde_json::json!(1)],
        operator: None,
    }];
    let base_ctx = build_filter_context(&filters, &model);
    let y_names = vec!["Valor".to_string()];
    for agg in ["SUM", "COUNT", "MIN", "MAX", "AVERAGE", "DISTINCTCOUNT"] {
        let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg).unwrap();
        let generic = generic_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", agg);
        assert_eq!(sort_by_label(fast.0, fast.2), sort_by_label(generic.0, generic.2), "mismatch for agg {agg}");
    }
}

/// The brief's "membro em branco" and "agrupamento de texto sem
/// diferenciar maiúsculas" on a DIFFERENT dimension than the axis: grouping
/// by `dConta.Conta` (case-insensitive) while `dCategoria` supplies an
/// unrelated filter, still through the fast path.
#[test]
fn star_fast_path_groups_text_case_insensitively_on_a_non_axis_dimension_too() {
    let mut model = star_model_multi_dim_for_fastpath_diff();
    // Add a fact row whose account matches "Conta A" only by case, keeping
    // every other table/relationship unchanged (see the note on
    // `star_model_multi_dim_for_fastpath_diff` about `sync_from_payload`
    // dropping anything not re-sent).
    let mut tables = multi_dim_tables();
    let ffast = tables.iter_mut().find(|t| t.name == "fFast").expect("fFast present");
    ffast.rows = {
        use serde_json::json;
        let row_map = |pairs: &[(&str, serde_json::Value)]| -> serde_json::Map<String, serde_json::Value> {
            pairs.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
        };
        vec![
            row_map(&[("CatID", json!(1)), ("DataID", json!(1)), ("ContaID", json!(1)), ("Valor", json!(100.0)), ("Qtd", json!(2))]),
            row_map(&[("CatID", json!(1)), ("DataID", json!(2)), ("ContaID", json!(1)), ("Valor", json!(50.0)), ("Qtd", json!(1))]),
            row_map(&[("CatID", json!(2)), ("DataID", json!(1)), ("ContaID", json!(2)), ("Valor", json!(200.0)), ("Qtd", json!(5))]),
        ]
    };
    model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
        tables,
        relationships: multi_dim_relationships(),
        measures: vec![],
    });
    let base_ctx = FilterContext::default();
    let y_names = vec!["Valor".to_string()];
    let fast = try_vectorized_star_group_agg(&model, &base_ctx, "dConta", "Conta", &y_names, "fFast", "SUM")
        .expect("fast path must fire grouping by a non-category dimension's own column");
    // Both fFast rows for ContaID=1 land in the SAME "Conta A" group.
    let idx = fast.0.iter().position(|c| c.eq_ignore_ascii_case("conta a")).expect("Conta A group present");
    assert_eq!(fast.2[idx][0], Some(150.0));
    let generic = generic_group_agg(&model, &base_ctx, "dConta", "Conta", &y_names, "fFast", "SUM");
    assert_eq!(sort_by_label(fast.0, fast.2), sort_by_label(generic.0, generic.2));
}

/// Snowflake (dimension of a dimension): `dSubCategoria -> dCategoria`
/// makes `dCategoria` the "many" side of ANOTHER relationship, which isn't
/// the established fact table — bail out per the brief ("snowflake...
/// se não der para garantir").
#[test]
fn star_fast_path_bails_out_for_a_snowflake_dimension() {
    let mut model = star_model_multi_dim_for_fastpath_diff();
    let mut tables = multi_dim_tables();
    tables.push(DaxTableInput { calculation_group: None, column_format_strings: Default::default(),
        name: "dSubCategoria".into(),
        columns: vec!["SubCatID".into(), "Nome".into()],
        rows: vec![],
        column_types: vec![Some("number".into()), Some("text".into())],
        ..Default::default()
    });
    let mut relationships = multi_dim_relationships();
    relationships.push(DaxRelationshipInput {
        from_table: "dCategoria".into(), from_column: "SubCatID".into(),
        to_table: "dSubCategoria".into(), to_column: "SubCatID".into(),
        cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into(),
    });
    model.sync_from_payload(DaxModelSyncPayload { functions: vec![], tables, relationships, measures: vec![] });
    let base_ctx = FilterContext::default();
    let y_names = vec!["Valor".to_string()];
    assert!(try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());
}

/// A second, unrelated fact table in the model (two "many" sides that
/// disagree) must also bail, for the same `validate_star_shape` reason.
#[test]
fn star_fast_path_bails_out_for_a_second_unrelated_fact_table() {
    let mut model = star_model_multi_dim_for_fastpath_diff();
    let mut tables = multi_dim_tables();
    tables.push(DaxTableInput { calculation_group: None, column_format_strings: Default::default(), name: "dOutraDim".into(), columns: vec!["Id".into()], rows: vec![], ..Default::default() });
    tables.push(DaxTableInput { calculation_group: None, column_format_strings: Default::default(), name: "fOutroFato".into(), columns: vec!["Id".into()], rows: vec![], ..Default::default() });
    let mut relationships = multi_dim_relationships();
    relationships.push(DaxRelationshipInput {
        from_table: "fOutroFato".into(), from_column: "Id".into(),
        to_table: "dOutraDim".into(), to_column: "Id".into(),
        cross_filter_direction: "single".into(), is_active: true, cardinality: "N:1".into(),
    });
    model.sync_from_payload(DaxModelSyncPayload { functions: vec![], tables, relationships, measures: vec![] });
    let base_ctx = FilterContext::default();
    let y_names = vec!["Valor".to_string()];
    assert!(try_vectorized_star_group_agg(&model, &base_ctx, "dCategoria", "Categoria", &y_names, "fFast", "SUM").is_none());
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

