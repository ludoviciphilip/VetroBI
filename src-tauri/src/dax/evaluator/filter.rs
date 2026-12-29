//! Filter context: CALCULATE and its modifiers, filter introspection (ISFILTERED, HASONEVALUE...), LOOKUPVALUE.

use super::*;
use crate::dax::registry;

/// DAX `CALCULATE`.
pub(super) fn eval_calculate(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    if args.is_empty() {
        return Err("CALCULATE requer ao menos 1 argumento".to_string());
    }
    let mut next_ctx = apply_context_transition(model, ctx, row_stack);
    apply_calculate_filters(&args[1..], model, ctx, &mut next_ctx, row_stack, vars)?;
    evaluate_ast(&args[0], model, &next_ctx, &[], vars)
}

/// DAX `SELECTEDVALUE`.
pub(super) fn eval_selectedvalue(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    let Some(Expr::TableColRef { table, column }) = args.first() else {
        return Err("SELECTEDVALUE requer Tabela[Coluna]".to_string());
    };
    let alt = if args.len() >= 2 {
        evaluate_ast(&args[1], model, ctx, row_stack, vars)?
    } else {
        DaxValue::Blank
    };
    eval_selected_value(model, ctx, table, column, alt)
}

/// DAX `HASONEVALUE`, `HASONEFILTER`.
pub(super) fn eval_hasonevalue(
    fname: &str,
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
) -> Result<DaxValue, String> {
    let Some(Expr::TableColRef { table, column }) = args.first() else {
        return Ok(DaxValue::Boolean(false));
    };
    if fname == "HASONEFILTER" {
        let direct_count = ctx
            .filters
            .get(&table.to_lowercase())
            .and_then(|cols| cols.get(&column.to_lowercase()))
            .map(|s| s.len())
            .unwrap_or(0);
        Ok(DaxValue::Boolean(direct_count == 1))
    } else {
        let count = count_distinct_visible(model, ctx, table, column);
        Ok(DaxValue::Boolean(count == 1))
    }
}

/// DAX `ISFILTERED`.
pub(super) fn eval_isfiltered(
    args: &[Expr],
    ctx: &FilterContext,
) -> Result<DaxValue, String> {
    let Some(Expr::TableColRef { table, column }) = args.first() else {
        return Ok(DaxValue::Boolean(false));
    };
    let is_direct = ctx
        .filters
        .get(&table.to_lowercase())
        .and_then(|cols| cols.get(&column.to_lowercase()))
        .is_some_and(|s| !s.is_empty());
    Ok(DaxValue::Boolean(is_direct))
}

/// DAX `ISCROSSFILTERED`.
pub(super) fn eval_iscrossfiltered(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
) -> Result<DaxValue, String> {
    let table_name = match args.first() {
        Some(Expr::TableColRef { table, .. }) => Some(table.clone()),
        Some(Expr::Ident(t)) => Some(t.clone()),
        _ => None,
    };
    let Some(table) = table_name else {
        return Ok(DaxValue::Boolean(false));
    };
    if let Some(tbl) = model.get_table(&table) {
        let vis_count = model.get_visible_row_indices(&table, ctx).len();
        let direct = ctx.filters.get(&tbl.name.to_lowercase()).is_some_and(|c| c.values().any(|s| !s.is_empty()));
        let is_filtered = direct || vis_count < tbl.rows.len();
        Ok(DaxValue::Boolean(is_filtered))
    } else {
        Ok(DaxValue::Boolean(false))
    }
}

/// DAX `ISINSCOPE`, `ISATLEVEL`.
pub(super) fn eval_isinscope(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
) -> Result<DaxValue, String> {
    let Some(Expr::TableColRef { table, column }) = args.first() else {
        return Ok(DaxValue::Boolean(false));
    };
    let count = count_distinct_visible(model, ctx, table, column);
    let direct = ctx
        .filters
        .get(&table.to_lowercase())
        .and_then(|cols| cols.get(&column.to_lowercase()))
        .is_some();
    Ok(DaxValue::Boolean(direct || count == 1))
}

/// DAX `FIRSTNONBLANK`, `LASTNONBLANK`.
pub(super) fn eval_first_last_nonblank(
    fname: &str,
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    if args.len() < 2 {
        return Err(format!("{} requer (Tabela[Coluna], expressão)", fname));
    }
    let Some(Expr::TableColRef { table, column }) = args.first() else {
        return Err(format!("{} requer Tabela[Coluna]", fname));
    };
    let Some(tbl) = model.get_table(table) else {
        return Ok(DaxValue::Blank);
    };
    let Some(cidx) = tbl.get_col_idx(column) else {
        return Ok(DaxValue::Blank);
    };
    let vis = model.get_visible_row_indices(table, ctx);
    let mut distinct_vals: Vec<(ValueKey, DaxValue)> = Vec::new();
    let mut seen = HashSet::new();
    for r_idx in vis {
        let v = &tbl.rows[r_idx][cidx];
        if !v.is_blank() && seen.insert(v.value_key()) {
            distinct_vals.push((v.value_key(), v.clone()));
        }
    }
    distinct_vals.sort_by(|a, b| compare_dax_values(&a.1, &b.1).cmp(&0));
    if fname == "LASTNONBLANK" {
        distinct_vals.reverse();
    }
    for (k, v) in distinct_vals {
        let mut test_ctx = ctx.clone();
        let mut set = HashSet::new();
        set.insert(k);
        test_ctx.set_column_filter(&tbl.name, column, set);
        let res = evaluate_ast(&args[1], model, &test_ctx, row_stack, vars)?;
        if !res.is_blank() {
            return Ok(v);
        }
    }
    Ok(DaxValue::Blank)
}

/// What one CALCULATE filter argument does, computed independently of the
/// other arguments (DAX evaluates them all in the original context).
#[derive(Default)]
pub(crate) struct FilterDelta {
    /// Columns/tables whose outer filters the argument removes.
    pub(crate) clear: Vec<(String, Option<String>)>,
    /// Filters the argument sets.
    pub(crate) set: FilterContext,
    /// KEEPFILTERS: intersect with the outer filters instead of replacing.
    pub(crate) keep: bool,
}

/// Applies the filter arguments of CALCULATE (and friends) to `next_ctx`:
/// modifiers first, then the filters, which replace the outer filters on the
/// columns they target and intersect among themselves.
pub(super) fn apply_calculate_filters(
    args: &[Expr],
    model: &DaxModel,
    outer_ctx: &FilterContext,
    next_ctx: &mut FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<(), String> {
    let mut filters = Vec::new();
    for arg in args {
        if !apply_modifier(arg, model, outer_ctx, next_ctx)? {
            filters.push(arg);
        }
    }
    if filters.is_empty() {
        return Ok(());
    }
    let mut eval_ctx = outer_ctx.clone();
    eval_ctx.rel_overrides = next_ctx.rel_overrides.clone();
    let mut deltas = Vec::with_capacity(filters.len());
    for arg in filters {
        deltas.push(filter_delta(arg, model, &eval_ctx, row_stack, vars)?);
    }
    combine_deltas(next_ctx, deltas);
    Ok(())
}

/// How the filter arguments of one CALCULATE combine: they replace the outer
/// filters on their columns and intersect among themselves; KEEPFILTERS ones
/// are applied last, intersecting. Shared with the SQL pushdown.
pub(crate) fn combine_deltas(next_ctx: &mut FilterContext, deltas: Vec<FilterDelta>) {

    let mut columns: HashMap<(String, String), HashSet<ValueKey>> = HashMap::new();
    let mut tuples = Vec::new();
    for delta in deltas.iter().filter(|d| !d.keep) {
        for (table, column) in &delta.clear {
            match column {
                Some(column) => next_ctx.clear_column(table, column),
                None => next_ctx.clear_table(table),
            }
        }
    }
    for delta in deltas.iter().filter(|d| !d.keep) {
        for (table, cols) in &delta.set.filters {
            for (column, allowed) in cols {
                columns
                    .entry((table.clone(), column.clone()))
                    .and_modify(|set| set.retain(|k| allowed.contains(k)))
                    .or_insert_with(|| allowed.clone());
            }
        }
        tuples.extend(delta.set.tuple_filters.iter().cloned());
    }
    for (table, column) in columns.keys() {
        next_ctx.clear_column(table, column);
    }
    for tuple in &tuples {
        for column in &tuple.columns {
            next_ctx.clear_column(&tuple.table, column);
        }
    }
    for ((table, column), allowed) in columns {
        next_ctx.set_column_filter(&table, &column, allowed);
    }
    next_ctx.tuple_filters.extend(tuples);

    for delta in deltas.into_iter().filter(|d| d.keep) {
        for (table, cols) in delta.set.filters {
            for (column, mut allowed) in cols {
                let existing = next_ctx.filters.entry(table.clone()).or_default();
                if let Some(outer) = existing.get(&column) {
                    allowed.retain(|k| outer.contains(k));
                }
                existing.insert(column, allowed);
            }
        }
        next_ctx.tuple_filters.extend(delta.set.tuple_filters);
    }
}

/// Tables of the expanded table of `table`: itself plus every table reachable
/// through active many-to-one relationships.
pub(crate) fn expanded_tables(model: &DaxModel, table: &str) -> Vec<String> {
    related_tables(model, table, false)
}

/// Tables connected to `table` in the direction filters travel towards it
/// (`cross`), or in its expanded table (`!cross`).
pub(crate) fn related_tables(model: &DaxModel, table: &str, cross: bool) -> Vec<String> {
    let mut out = vec![table.to_lowercase()];
    let mut next = 0;
    while next < out.len() {
        let current = out[next].clone();
        next += 1;
        for (idx, rel) in model.relationships.iter().enumerate() {
            if !rel.is_active {
                continue;
            }
            let from = rel.from_table.to_lowercase();
            let to = rel.to_table.to_lowercase();
            let from_is_one = model.relationship_from_is_one.get(idx).copied().unwrap_or(false);
            let (one, many) = if from_is_one { (from, to) } else { (to, from) };
            let both = rel.cardinality.eq_ignore_ascii_case("1:1")
                || (cross && rel.cross_filter_direction.eq_ignore_ascii_case("both"));
            let other = if many == current {
                one
            } else if one == current && both {
                many
            } else {
                continue;
            };
            if !out.contains(&other) {
                out.push(other);
            }
        }
    }
    out
}

fn require_column<'m>(model: &'m DaxModel, table: &str, column: &str) -> Result<(&'m DaxTableData, usize), String> {
    let tbl = model.get_table(table).ok_or_else(|| format!("Tabela '{}' não encontrada", table))?;
    let cidx = tbl.get_col_idx(column).ok_or_else(|| format!("Coluna '{}[{}]' não encontrada", table, column))?;
    Ok((tbl, cidx))
}

fn require_table<'m>(model: &'m DaxModel, table: &str) -> Result<&'m DaxTableData, String> {
    model.get_table(table).ok_or_else(|| format!("Tabela '{}' não encontrada", table))
}

/// ALL/REMOVEFILTERS/ALLEXCEPT/... as CALCULATE modifiers. `Ok(false)` means
/// `expr` is a filter, not a modifier.
pub(crate) fn apply_modifier(
    expr: &Expr,
    model: &DaxModel,
    outer_ctx: &FilterContext,
    next_ctx: &mut FilterContext,
) -> Result<bool, String> {
    let Expr::Call { name, args } = expr else { return Ok(false) };
    let upper = name.trim().to_uppercase();
    if !matches!(
        upper.as_str(),
        "ALL" | "REMOVEFILTERS" | "ALLNOBLANKROW" | "ALLSELECTED" | "ALLEXCEPT" | "ALLCROSSFILTERED"
            | "USERELATIONSHIP" | "CROSSFILTER"
    ) {
        return Ok(false);
    }
    let function = registry::lookup(&upper).ok_or_else(|| super::not_implemented(&upper))?;
    registry::check_args(function, args.len())?;
    let bad_arg = || format!("{upper}: argumento deve ser uma tabela ou Tabela[Coluna]");
    match upper.as_str() {
        "ALL" | "REMOVEFILTERS" | "ALLNOBLANKROW" => {
            if args.is_empty() {
                next_ctx.filters.clear();
                next_ctx.range_filters.clear();
                next_ctx.tuple_filters.clear();
            }
            for arg in args {
                let (table, column) = match arg {
                    Expr::Ident(t) => (t, None),
                    Expr::TableColRef { table, column } => (table, Some(column)),
                    _ => return Err(bad_arg()),
                };
                require_table(model, table)?;
                // Without a blank member ALLNOBLANKROW is exactly ALL; with one
                // the modifier form is not reproduced.
                if upper == "ALLNOBLANKROW" && model.has_orphan_member(table) {
                    return Err(format!(
                        "ALLNOBLANKROW como filtro não é suportada quando '{table}' tem linhas sem correspondência."
                    ));
                }
                match column {
                    Some(column) => {
                        require_column(model, table, column)?;
                        next_ctx.clear_column(table, column);
                    }
                    None => {
                        for table in expanded_tables(model, table) {
                            next_ctx.clear_table(&table);
                        }
                    }
                }
            }
        }
        "ALLCROSSFILTERED" => {
            let Some(Expr::Ident(table)) = args.first() else { return Err(bad_arg()) };
            require_table(model, table)?;
            for table in related_tables(model, table, true) {
                next_ctx.clear_table(&table);
            }
        }
        "ALLSELECTED" => {
            // ALLSELECTED restores the *visual's* starting filter (the shadow
            // captured once in `build_filter_context`), not the unfiltered model.
            let shadow = outer_ctx.shadow_ctx();
            if args.is_empty() {
                next_ctx.filters = shadow.filters.clone();
                next_ctx.range_filters = shadow.range_filters.clone();
                next_ctx.tuple_filters = shadow.tuple_filters.clone();
            }
            for arg in args {
                match arg {
                    Expr::Ident(t) => {
                        require_table(model, t)?;
                        let tl = t.to_lowercase();
                        next_ctx.clear_table(&tl);
                        if let Some(cols) = shadow.filters.get(&tl) {
                            next_ctx.filters.insert(tl.clone(), cols.clone());
                        }
                        if let Some(cols) = shadow.range_filters.get(&tl) {
                            next_ctx.range_filters.insert(tl.clone(), cols.clone());
                        }
                        next_ctx.tuple_filters.extend(shadow.tuple_filters.iter().filter(|tf| tf.table == tl).cloned());
                    }
                    Expr::TableColRef { table, column } => {
                        require_column(model, table, column)?;
                        let (t, c) = (table.to_lowercase(), column.to_lowercase());
                        next_ctx.clear_column(&t, &c);
                        if let Some(v) = shadow.filters.get(&t).and_then(|m| m.get(&c)) {
                            next_ctx.set_column_filter(&t, &c, v.clone());
                        }
                        if let Some((lo, hi)) = shadow.range_filters.get(&t).and_then(|m| m.get(&c)) {
                            next_ctx.set_range_filter(&t, &c, lo.clone(), hi.clone());
                        }
                    }
                    _ => return Err(bad_arg()),
                }
            }
        }
        "ALLEXCEPT" => {
            let Some(Expr::Ident(table)) = args.first() else { return Err(bad_arg()) };
            require_table(model, table)?;
            let expanded = expanded_tables(model, table);
            let mut keep = Vec::new();
            for arg in &args[1..] {
                let Expr::TableColRef { table: t, column } = arg else { return Err(bad_arg()) };
                require_column(model, t, column)?;
                if !expanded.contains(&t.to_lowercase()) {
                    return Err(format!("ALLEXCEPT: '{t}[{column}]' não pertence a '{table}' nem a uma tabela relacionada"));
                }
                keep.push((t.to_lowercase(), column.clone()));
            }
            for t in &expanded {
                let columns: Vec<String> = keep.iter().filter(|(kt, _)| kt == t).map(|(_, c)| c.clone()).collect();
                next_ctx.clear_except(t, &columns);
            }
        }
        _ => {
            // USERELATIONSHIP / CROSSFILTER
            let (Some(Expr::TableColRef { table: t1, column: c1 }), Some(Expr::TableColRef { table: t2, column: c2 })) =
                (args.first(), args.get(1))
            else {
                return Err(format!("{upper} requer duas colunas (Tabela[Coluna])"));
            };
            require_column(model, t1, c1)?;
            require_column(model, t2, c2)?;
            let (activate, direction) = if upper == "USERELATIONSHIP" {
                (Some(true), None)
            } else {
                let raw = match args.get(2) {
                    Some(Expr::Ident(s) | Expr::Text(s)) => s.to_uppercase(),
                    _ => return Err("CROSSFILTER requer a direção (Both, None, OneWay...)".to_string()),
                };
                let mapped = match raw.as_str() {
                    "NONE" => "none",
                    "ONEWAY" | "ONEWAY_LEFTFILTERSRIGHT" | "ONEWAY_RIGHTFILTERSLEFT" | "SINGLE" => "single",
                    "BOTH" => "both",
                    other => return Err(format!("CROSSFILTER: direção '{other}' não suportada")),
                };
                (None, Some(mapped.to_string()))
            };
            next_ctx.rel_overrides.push(RelOverride {
                from_table: t1.clone(),
                from_column: c1.clone(),
                to_table: t2.clone(),
                to_column: c2.clone(),
                activate,
                direction,
            });
        }
    }
    Ok(true)
}

/// Computes what one filter argument does. Anything the engine does not
/// understand is an error: ignoring it would silently change the number.
pub(crate) fn filter_delta(
    expr: &Expr,
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<FilterDelta, String> {
    let mut delta = FilterDelta::default();
    let (name, args) = match expr {
        Expr::Call { name, args } => (name.trim().to_uppercase(), args.as_slice()),
        Expr::Ident(table) => {
            if vars.contains_key(&table.to_lowercase()) {
                return Err(format!("A variável '{table}' não é uma tabela e não pode ser usada como filtro."));
            }
            require_table(model, table)?;
            table_delta(expr, model, ctx, row_stack, vars, &mut delta)?;
            return Ok(delta);
        }
        _ => {
            predicate_delta(expr, model, ctx, row_stack, vars, &mut delta)?;
            return Ok(delta);
        }
    };
    if let Some(def) = model.udfs.get(&name) {
        let expanded = crate::dax::udf::expand_call(def, args)?;
        return filter_delta(&expanded, model, ctx, row_stack, vars);
    }
    let function = registry::lookup(&name).ok_or_else(|| super::not_implemented(&name))?;
    registry::check_args(function, args.len())?;

    if name == "KEEPFILTERS" {
        let Some(inner) = args.first() else { return Ok(delta) };
        if matches!(inner, Expr::Call { name, .. } if registry::lookup(name)
            .is_some_and(|f| f.kind & registry::MODIFIER != 0 && f.kind & registry::TABLE == 0))
            || matches!(inner, Expr::Call { name, .. } if name.eq_ignore_ascii_case("ALL") || name.eq_ignore_ascii_case("ALLSELECTED"))
        {
            let is_treatas = matches!(inner, Expr::Call { name, .. } if name.eq_ignore_ascii_case("TREATAS"));
            if !is_treatas {
                return Err("KEEPFILTERS só aceita um filtro (predicado, tabela ou TREATAS).".to_string());
            }
        }
        let mut kept = filter_delta(inner, model, ctx, row_stack, vars)?;
        kept.keep = true;
        return Ok(kept);
    }
    if name == "TREATAS" {
        treatas_delta(args, model, ctx, row_stack, vars, &mut delta)?;
        return Ok(delta);
    }
    let is_date = is_date_table_function(&name);
    if is_date || matches!(name.as_str(), "FIRSTNONBLANK" | "LASTNONBLANK") {
        let Some(Expr::TableColRef { table, column }) = args.first() else {
            return Err(format!("{name} requer Tabela[Coluna] no 1º argumento"));
        };
        let (tbl, _) = require_column(model, table, column)?;
        let table_name = tbl.name.clone();
        date_delta(&name, args, model, ctx, row_stack, vars, table, column, &mut delta.set)?;
        delta.clear.push((table_name, None));
        return Ok(delta);
    }
    if function.kind & registry::TABLE != 0 {
        table_delta(expr, model, ctx, row_stack, vars, &mut delta)?;
        return Ok(delta);
    }
    predicate_delta(expr, model, ctx, row_stack, vars, &mut delta)?;
    Ok(delta)
}

#[allow(clippy::too_many_arguments)]
fn date_delta(
    name: &str,
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
    table: &str,
    column: &str,
    set: &mut FilterContext,
) -> Result<(), String> {
    let value = |i: usize| -> Result<DaxValue, String> {
        args.get(i).map_or(Ok(DaxValue::Blank), |e| evaluate_ast(e, model, ctx, row_stack, vars))
    };
    let interval = |i: usize| -> Result<String, String> {
        match args.get(i) {
            Some(Expr::Ident(s)) if ["DAY", "MONTH", "QUARTER", "YEAR"].iter().any(|v| s.eq_ignore_ascii_case(v)) => {
                Ok(s.to_uppercase())
            }
            _ => Err(format!("{name}: intervalo deve ser DAY, MONTH, QUARTER ou YEAR")),
        }
    };
    let count = |i: usize| -> Result<i32, String> { Ok(value(i)?.as_f64().unwrap_or(0.0) as i32) };
    match name {
        "DATEADD" => apply_date_shift(model, ctx, set, table, column, count(1)?, &interval(2)?),
        "PREVIOUSDAY" => apply_date_shift(model, ctx, set, table, column, -1, "DAY"),
        "NEXTDAY" => apply_date_shift(model, ctx, set, table, column, 1, "DAY"),
        "SAMEPERIODLASTYEAR" => apply_date_shift(model, ctx, set, table, column, -1, "YEAR"),
        "PREVIOUSMONTH" => apply_complete_period_shift(model, ctx, set, table, column, -1, "MONTH"),
        "NEXTMONTH" => apply_complete_period_shift(model, ctx, set, table, column, 1, "MONTH"),
        "PREVIOUSQUARTER" => apply_complete_period_shift(model, ctx, set, table, column, -1, "QUARTER"),
        "NEXTQUARTER" => apply_complete_period_shift(model, ctx, set, table, column, 1, "QUARTER"),
        "PREVIOUSYEAR" => apply_complete_period_shift(model, ctx, set, table, column, -1, "YEAR"),
        "NEXTYEAR" => apply_complete_period_shift(model, ctx, set, table, column, 1, "YEAR"),
        "PARALLELPERIOD" => apply_complete_period_shift(model, ctx, set, table, column, count(1)?, &interval(2)?),
        "DATESMTD" => apply_period_to_date(model, ctx, set, table, column, "MTD", (12, 31)),
        "DATESQTD" => apply_period_to_date(model, ctx, set, table, column, "QTD", (12, 31)),
        "DATESYTD" => {
            let year_end = if args.len() >= 2 { parse_fiscal_year_end(&value(1)?.as_display_string()) } else { (12, 31) };
            apply_period_to_date(model, ctx, set, table, column, "YTD", year_end)
        }
        "DATESBETWEEN" => {
            apply_dates_between(model, set, table, column, &value(1)?.as_display_string(), &value(2)?.as_display_string())
        }
        "DATESINPERIOD" => {
            apply_dates_in_period(model, set, table, column, &value(1)?.as_display_string(), count(2)?, &interval(3)?)
        }
        "FIRSTNONBLANK" | "LASTNONBLANK" => {
            let picked = eval_call(name, args, model, ctx, row_stack, vars)?;
            let allowed = (!picked.is_blank()).then(|| picked.value_key()).into_iter().collect();
            set.set_column_filter(table, column, allowed);
        }
        _ => {
            let allowed = resolve_date_boundary_keys(model, ctx, table, column, name);
            set.set_column_filter(table, column, allowed);
        }
    }
    Ok(())
}

/// TREATAS's target columns, grouped by table so a multi-column TREATAS onto
/// the same table becomes ONE tuple filter (only the combinations that occur).
fn treatas_delta(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
    delta: &mut FilterDelta,
) -> Result<(), String> {
    let (src, src_indices, _) = eval_table_expr(&args[0], model, ctx, row_stack, vars)?;
    let src = src.as_ref();
    if src.columns.len() != args.len() - 1 {
        return Err("TREATAS: o número de colunas de destino deve ser igual ao da tabela".to_string());
    }
    let mut by_table: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (pos, col_expr) in args[1..].iter().enumerate() {
        let Expr::TableColRef { table, column } = col_expr else {
            return Err("TREATAS: destino deve ser Tabela[Coluna]".to_string());
        };
        require_column(model, table, column)?;
        by_table.entry(table.clone()).or_default().push((pos, column.clone()));
    }
    for (table, cols) in by_table {
        set_rows(&mut delta.set, &table, &cols, src, &src_indices);
    }
    Ok(())
}

/// Filters `table` by the combinations of `cols` present in `rows` of `src`.
fn set_rows(set: &mut FilterContext, table: &str, cols: &[(usize, String)], src: &DaxTableData, rows: &[usize]) {
    if let [(pos, column)] = cols {
        let allowed = rows.iter().map(|&i| src.rows[i][*pos].value_key()).collect();
        set.set_column_filter(table, column, allowed);
    } else {
        let names: Vec<String> = cols.iter().map(|(_, c)| c.clone()).collect();
        let tuples = rows.iter().map(|&i| cols.iter().map(|(pos, _)| src.rows[i][*pos].value_key()).collect()).collect();
        set.set_tuple_filter(table, &names, tuples);
    }
}

/// A table expression used as a filter: its rows become the filter, on every
/// column that has model lineage. A physical table is filtered by its key
/// column when the first column is unique, otherwise by whole rows.
fn table_delta(
    expr: &Expr,
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
    delta: &mut FilterDelta,
) -> Result<(), String> {
    let (table, rows, base_ctx) = eval_table_expr(expr, model, ctx, row_stack, vars)?;
    // Filters removed (or replaced) inside the expression, e.g. FILTER(ALL(t), ...).
    for (t, cols) in &ctx.filters {
        for (c, allowed) in cols {
            if base_ctx.filters.get(t).and_then(|m| m.get(c)) != Some(allowed) {
                delta.clear.push((t.clone(), Some(c.clone())));
            }
        }
    }
    for (t, cols) in &ctx.range_filters {
        for (c, range) in cols {
            if base_ctx.range_filters.get(t).and_then(|m| m.get(c)) != Some(range) {
                delta.clear.push((t.clone(), Some(c.clone())));
            }
        }
    }
    let tbl = table.as_ref();
    let filter_cols: Vec<(usize, String, String)> = match &table {
        TableEval::Borrowed(_) => {
            let unique_key = !tbl.columns.is_empty() && {
                let mut seen = HashSet::new();
                tbl.rows.iter().all(|r| seen.insert(r[0].value_key()))
            };
            let n = if unique_key { 1 } else { tbl.columns.len() };
            (0..n).map(|i| (i, tbl.name.clone(), tbl.columns[i].clone())).collect()
        }
        TableEval::Owned(_) => {
            (0..tbl.columns.len()).filter_map(|i| column_lineage(model, tbl, i).map(|(t, c)| (i, t, c))).collect()
        }
    };
    let mut by_table: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (cidx, t, c) in filter_cols {
        by_table.entry(t).or_default().push((cidx, c));
    }
    for (t, cols) in by_table {
        set_rows(&mut delta.set, &t, &cols, tbl, &rows);
    }
    Ok(())
}

/// The model columns a boolean filter tests row by row. Arguments of
/// aggregations and other context functions are not part of the row test.
fn predicate_columns(expr: &Expr, model: &DaxModel, out: &mut Vec<(String, String)>) -> Result<(), String> {
    match expr {
        Expr::TableColRef { table, column } => {
            require_column(model, table, column)?;
            if !out.iter().any(|(t, c)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column)) {
                out.push((table.clone(), column.clone()));
            }
        }
        Expr::BracketRef(name) if model.get_measure(name).is_some() => {
            return Err(format!(
                "A medida [{name}] não pode ser usada num filtro booleano de CALCULATE; use FILTER."
            ));
        }
        Expr::Binary { left, right, .. } => {
            predicate_columns(left, model, out)?;
            predicate_columns(right, model, out)?;
        }
        Expr::Unary { expr, .. } => predicate_columns(expr, model, out)?,
        Expr::InList { expr, list } => {
            predicate_columns(expr, model, out)?;
            for item in list {
                predicate_columns(item, model, out)?;
            }
        }
        Expr::VarBlock { bindings, body } => {
            for (_, e) in bindings {
                predicate_columns(e, model, out)?;
            }
            predicate_columns(body, model, out)?;
        }
        Expr::Call { name, args } if is_row_function(name) => {
            for a in args {
                predicate_columns(a, model, out)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Scalar functions that only look at the values of their arguments.
pub(super) fn is_row_function(name: &str) -> bool {
    const CONTEXT_FUNCTIONS: &[&str] = &[
        "SUM", "AVERAGE", "AVERAGEA", "MIN", "MINA", "MAX", "MAXA", "COUNT", "COUNTA", "COUNTBLANK", "COUNTROWS",
        "DISTINCTCOUNT", "DISTINCTCOUNTNOBLANK", "MEDIAN", "PRODUCT", "GEOMEAN", "STDEV.S", "STDEV.P", "VAR.S",
        "VAR.P", "PERCENTILE.INC", "PERCENTILE.EXC", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX",
        "MEDIANX", "PRODUCTX", "GEOMEANX", "STDEVX.S", "STDEVX.P", "VARX.S", "VARX.P", "PERCENTILEX.INC",
        "PERCENTILEX.EXC", "CONCATENATEX", "CALCULATE", "SELECTEDVALUE", "LOOKUPVALUE", "EARLIER", "EARLIEST",
        "RELATED", "HASONEVALUE", "HASONEFILTER", "ISFILTERED", "ISCROSSFILTERED", "ISINSCOPE", "RANKX", "RANK",
        "ROWNUMBER", "ISEMPTY", "FIRSTDATE", "LASTDATE", "STARTOFMONTH", "ENDOFMONTH", "STARTOFQUARTER",
        "ENDOFQUARTER", "STARTOFYEAR", "ENDOFYEAR", "FIRSTNONBLANK", "LASTNONBLANK",
    ];
    let upper = name.trim().to_uppercase();
    registry::lookup(&upper).is_some_and(|f| f.kind & registry::SCALAR != 0) && !CONTEXT_FUNCTIONS.contains(&upper.as_str())
}

/// `Table[Col] = x`, `NOT(...)`, `Table[A] > 1 || Table[B] = 2`: the values (or
/// combinations of values) of the tested columns that satisfy the predicate.
fn predicate_delta(
    expr: &Expr,
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
    delta: &mut FilterDelta,
) -> Result<(), String> {
    let mut columns = Vec::new();
    predicate_columns(expr, model, &mut columns)?;
    let Some((table, _)) = columns.first().cloned() else {
        return Err("Filtro de CALCULATE não suportado: a expressão não testa nenhuma coluna.".to_string());
    };
    if columns.iter().any(|(t, _)| !t.eq_ignore_ascii_case(&table)) {
        return Err("Um filtro booleano de CALCULATE só pode usar colunas de uma tabela.".to_string());
    }
    let tbl = require_table(model, &table)?;
    let mut cols = Vec::with_capacity(columns.len());
    for (t, c) in &columns {
        cols.push((require_column(model, t, c)?.1, c.clone()));
    }
    let mut kept = Vec::new();
    for row_idx in 0..tbl.rows.len() {
        let mut stack = row_stack.to_vec();
        stack.push(RowContext { table: tbl, row_idx });
        if evaluate_ast(expr, model, ctx, &stack, vars)?.as_bool() {
            kept.push(row_idx);
        }
    }
    set_rows(&mut delta.set, &tbl.name, &cols, tbl, &kept);
    Ok(())
}

pub(super) fn eval_lookupvalue(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    let Some(Expr::TableColRef { table: res_table, column: res_col }) = args.first() else {
        return Err("LOOKUPVALUE requer Tabela[ColunaResultado] no 1º argumento".to_string());
    };
    let tbl = model
        .get_table(res_table)
        .ok_or_else(|| format!("Tabela '{}' não encontrada em LOOKUPVALUE", res_table))?;
    let res_cidx = tbl
        .get_col_idx(res_col)
        .ok_or_else(|| format!("Coluna '{}[{}]' não encontrada em LOOKUPVALUE", res_table, res_col))?;

    let has_alternate = args.len() >= 4 && args.len().is_multiple_of(2);
    let pairs_end = if has_alternate { args.len() - 1 } else { args.len() };
    let alternate = if has_alternate {
        evaluate_ast(&args[args.len() - 1], model, ctx, row_stack, vars)?
    } else {
        DaxValue::Blank
    };

    let mut criteria: Vec<(usize, DaxValue)> = Vec::new();
    let mut i = 1;
    while i + 1 < pairs_end {
        let Some(Expr::TableColRef { column: scol, .. }) = args.get(i) else {
            return Err("LOOKUPVALUE espera pares (Tabela[ColunaBusca], ValorBusca)".to_string());
        };
        let scidx = tbl
            .get_col_idx(scol)
            .ok_or_else(|| format!("Coluna '{}[{}]' não encontrada", tbl.name, scol))?;
        let target_val = evaluate_ast(&args[i + 1], model, ctx, row_stack, vars)?;
        criteria.push((scidx, target_val));
        i += 2;
    }

    let mut found: Option<DaxValue> = None;
    for row in &tbl.rows {
        let matches = criteria.iter().all(|(cidx, expected)| row[*cidx].dax_equals(expected));
        if matches {
            let candidate = row[res_cidx].clone();
            if let Some(ref prev) = found {
                if !prev.dax_equals(&candidate) {
                    if has_alternate {
                        return Ok(alternate);
                    }
                    return Err("LOOKUPVALUE: múltiplas linhas correspondentes com valores diferentes".to_string());
                }
            } else {
                found = Some(candidate);
            }
        }
    }

    Ok(found.unwrap_or(alternate))
}

pub(super) fn eval_selected_value(
    model: &DaxModel,
    ctx: &FilterContext,
    table_name: &str,
    col_name: &str,
    alternate: DaxValue,
) -> Result<DaxValue, String> {
    let Some(tbl) = model.get_table(table_name) else {
        return Ok(alternate);
    };
    let Some(cidx) = tbl.get_col_idx(col_name) else {
        return Ok(alternate);
    };
    let visible = model.get_visible_row_indices(table_name, ctx);
    let mut distinct_keys = HashSet::new();
    let mut first_val: Option<DaxValue> = None;

    for r_idx in visible {
        let val = &tbl.rows[r_idx][cidx];
        if val.is_blank() {
            continue;
        }
        distinct_keys.insert(val.value_key());
        if first_val.is_none() {
            first_val = Some(val.clone());
        }
        if distinct_keys.len() > 1 {
            return Ok(alternate);
        }
    }

    if distinct_keys.len() == 1 {
        Ok(first_val.unwrap_or(alternate))
    } else {
        Ok(alternate)
    }
}

pub(super) fn count_distinct_visible(
    model: &DaxModel,
    ctx: &FilterContext,
    table_name: &str,
    col_name: &str,
) -> usize {
    let Some(tbl) = model.get_table(table_name) else { return 0 };
    let Some(cidx) = tbl.get_col_idx(col_name) else { return 0 };
    model
        .get_visible_row_indices(table_name, ctx)
        .into_iter()
        .filter(|&i| !tbl.rows[i][cidx].is_blank())
        .map(|i| tbl.rows[i][cidx].value_key())
        .collect::<HashSet<_>>()
        .len()
}

#[cfg(test)]
mod tests {
    use crate::dax::{
        build_filter_context, DaxMeasureInput, DaxModel, DaxModelSyncPayload, DaxRelationshipInput, DaxTableInput,
        NativeFilterInput,
    };
    use serde_json::json;

    fn row(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object().unwrap().clone()
    }

    /// A tiny star schema (no global state: built fresh in every test),
    /// mirroring tests/dax-corpus/models/vendas.json closely enough to
    /// hand-check every assertion below. `orphan`: adds one f_Vendas row
    /// whose ProdutoID (9) doesn't exist in d_Produto, to exercise the
    /// blank-member tests.
    fn sales_model(orphan: bool) -> DaxModel {
        let mut f_rows = vec![
            row(json!({"VendaID": 1, "ProdutoID": 1, "ClienteID": 1, "Valor": 25.0})),
            row(json!({"VendaID": 2, "ProdutoID": 1, "ClienteID": 2, "Valor": 50.0})),
            row(json!({"VendaID": 3, "ProdutoID": 2, "ClienteID": 1, "Valor": 36.0})),
            row(json!({"VendaID": 4, "ProdutoID": 2, "ClienteID": 2, "Valor": 60.0})),
            row(json!({"VendaID": 5, "ProdutoID": 2, "ClienteID": 2, "Valor": 24.0})),
            row(json!({"VendaID": 6, "ProdutoID": 4, "ClienteID": 1, "Valor": 300.0})),
            row(json!({"VendaID": 7, "ProdutoID": 1, "ClienteID": 1, "Valor": 20.0})),
        ];
        if orphan {
            // ProdutoID 9 doesn't exist in d_Produto below -> orphan FK.
            f_rows.push(row(json!({"VendaID": 8, "ProdutoID": 9, "ClienteID": 1, "Valor": 99.0})));
        }
        let mut model = DaxModel::new();
        model.sync_from_payload(DaxModelSyncPayload { functions: vec![],
            tables: vec![
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    duckdb_table: None,
                    name: "d_Produto".into(),
                    columns: vec!["ProdutoID".into(), "Produto".into(), "Categoria".into()],
                    rows: vec![
                        row(json!({"ProdutoID": 1, "Produto": "Caneta", "Categoria": "Papelaria"})),
                        row(json!({"ProdutoID": 2, "Produto": "Caderno", "Categoria": "Papelaria"})),
                        row(json!({"ProdutoID": 3, "Produto": "Mouse", "Categoria": "Informatica"})),
                        row(json!({"ProdutoID": 4, "Produto": "Teclado", "Categoria": "Informatica"})),
                    ],
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    duckdb_table: None,
                    name: "d_Cliente".into(),
                    columns: vec!["ClienteID".into(), "Cliente".into()],
                    rows: vec![
                        row(json!({"ClienteID": 1, "Cliente": "Ana"})),
                        row(json!({"ClienteID": 2, "Cliente": "Bruno"})),
                        row(json!({"ClienteID": 3, "Cliente": "Carla"})),
                    ],
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
                DaxTableInput { calculation_group: None,  column_format_strings: Default::default(),
                    duckdb_table: None,
                    name: "f_Vendas".into(),
                    // (ProdutoID, ClienteID): (1,1)x2, (1,2), (2,1), (2,2)x2, (4,1) — a
                    // deliberately non-bijective mix so a per-column AND decomposition
                    // of a 2-column filter differs from the true tuple set.
                    columns: vec!["VendaID".into(), "ProdutoID".into(), "ClienteID".into(), "Valor".into()],
                    rows: f_rows,
                    column_types: vec![],
                    sort_by_columns: Default::default(), is_calculated: false, expression: None, calculated_columns: ::std::collections::HashMap::new() 
                },
            ],
            relationships: vec![
                DaxRelationshipInput {
                    from_table: "f_Vendas".into(),
                    from_column: "ProdutoID".into(),
                    to_table: "d_Produto".into(),
                    to_column: "ProdutoID".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
                DaxRelationshipInput {
                    from_table: "f_Vendas".into(),
                    from_column: "ClienteID".into(),
                    to_table: "d_Cliente".into(),
                    to_column: "ClienteID".into(),
                    cross_filter_direction: "single".into(),
                    is_active: true, cardinality: "N:1".into(), },
            ],
            measures: vec![DaxMeasureInput { name: "Total".into(),
                table_name: "f_Vendas".into(),
                formula: "SUM(f_Vendas[Valor])".into(), format_string: None }],
        });
        model
    }

    fn val(model: &DaxModel, expr: &str, filters: &[NativeFilterInput]) -> f64 {
        let ctx = build_filter_context(filters, model);
        model.evaluate_dax(expr, &ctx).unwrap().as_f64().unwrap()
    }

    fn filt(table: &str, column: &str, values: &[&str]) -> NativeFilterInput {
        NativeFilterInput {
            table_id: table.into(),
            column: column.into(),
            values: values.iter().map(|v| json!(v)).collect(),
         ..Default::default() }
    }

    #[test]
    fn allselected_table_arg_restores_shadow_not_model_total() {
        let model = sales_model(false);
        let slicer = [filt("d_Produto", "Produto", &["Caneta", "Mouse"])];
        // Caneta(25+50+20)=95, Mouse has no rows here -> shadow total = 95.
        let got = val(
            &model,
            "CALCULATE(CALCULATE([Total], ALLSELECTED(d_Produto)), d_Produto[Produto] = \"Caneta\")",
            &slicer,
        );
        let shadow_total = val(&model, "[Total]", &slicer);
        assert_eq!(got, shadow_total, "ALLSELECTED(table) must restore the visual's shadow filter");
        let model_total = val(&model, "[Total]", &[]);
        assert_ne!(got, model_total, "ALLSELECTED must not behave like ALL/REMOVEFILTERS (model-wide total)");
    }

    #[test]
    fn allselected_column_outside_shadow_clears_fully() {
        let model = sales_model(false);
        // Shadow never touched d_Produto[Produto] at all, so ALLSELECTED on
        // that column must behave like a full clear, not a no-op.
        let got = val(&model, "CALCULATE(CALCULATE([Total], ALLSELECTED(d_Produto[Produto])), d_Produto[Produto] = \"Caneta\")", &[]);
        let total_all = val(&model, "[Total]", &[]);
        assert_eq!(got, total_all);
    }

    #[test]
    fn tuple_filter_restricts_to_exact_combinations_not_cross_join() {
        let model = sales_model(false);
        let expr = "CALCULATE([Total], TREATAS(SUMMARIZE(FILTER(f_Vendas, (f_Vendas[ProdutoID] = 1 && f_Vendas[ClienteID] = 1) || (f_Vendas[ProdutoID] = 2 && f_Vendas[ClienteID] = 2)), f_Vendas[ProdutoID], f_Vendas[ClienteID]), f_Vendas[ProdutoID], f_Vendas[ClienteID]))";
        // Rows with (1,1): VendaID 1,7 (25+20=45); rows with (2,2): VendaID 4,5 (60+24=84). Total 129.
        let got = val(&model, expr, &[]);
        assert_eq!(got, 129.0);
        // A naive per-column AND decomposition (ProdutoID∈{1,2}, ClienteID∈{1,2})
        // would additionally admit VendaID 2 (1,2)=50 and VendaID 3 (2,1)=36,
        // landing on 215 instead — the exact bug this filter exists to avoid.
        assert_ne!(got, 215.0);
    }

    #[test]
    fn keepfilters_intersects_tuple_filters_instead_of_replacing() {
        let model = sales_model(false);
        let expr = "CALCULATE(CALCULATE([Total], KEEPFILTERS(TREATAS(SUMMARIZE(FILTER(f_Vendas, (f_Vendas[ProdutoID] = 1 && f_Vendas[ClienteID] = 1) || (f_Vendas[ProdutoID] = 4 && f_Vendas[ClienteID] = 1)), f_Vendas[ProdutoID], f_Vendas[ClienteID]), f_Vendas[ProdutoID], f_Vendas[ClienteID]))), TREATAS(SUMMARIZE(FILTER(f_Vendas, (f_Vendas[ProdutoID] = 1 && f_Vendas[ClienteID] = 1) || (f_Vendas[ProdutoID] = 2 && f_Vendas[ClienteID] = 2)), f_Vendas[ProdutoID], f_Vendas[ClienteID]), f_Vendas[ProdutoID], f_Vendas[ClienteID]))";
        // Outer tuple set = {(1,1),(2,2)}; inner (without KEEPFILTERS) would be
        // {(1,1),(4,1)}. KEEPFILTERS intersects: only (1,1) survives -> 45.
        let got = val(&model, expr, &[]);
        assert_eq!(got, 45.0);
    }

    #[test]
    fn values_table_includes_blank_member_for_orphan_fk() {
        let model = sales_model(true);
        let n_table = val(&model, "COUNTROWS(d_Produto)", &[]);
        let n_values = val(&model, "COUNTROWS(VALUES(d_Produto))", &[]);
        let n_distinct = val(&model, "COUNTROWS(DISTINCT(d_Produto[Produto]))", &[]);
        assert_eq!(n_table, 4.0, "the physical table never gains a blank row");
        assert_eq!(n_values, 5.0, "VALUES(table) must surface the blank member for the orphan FK");
        assert_eq!(n_distinct, 4.0, "DISTINCT never includes the blank member");
    }

    #[test]
    fn values_blank_member_disappears_under_a_direct_filter() {
        let model = sales_model(true);
        let direct = [filt("d_Produto", "Categoria", &["Papelaria"])];
        let got = val(&model, "COUNTROWS(VALUES(d_Produto))", &direct);
        // Papelaria has 2 physical rows and the blank member can never match
        // a direct equality filter, so it must not be counted here.
        assert_eq!(got, 2.0);
    }
}
