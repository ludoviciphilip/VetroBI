// SPDX-License-Identifier: 0BSD
//! Table constructor, ROW, GENERATE, natural joins, FILTERS, CONTAINS and the
//! `*NONBLANKVALUE` / ISAFTER / RANK.EQ helpers.

use super::*;

type TableResult<'a> = Result<(TableEval<'a>, Vec<usize>, FilterContext), String>;

fn owned<'a>(name: &str, columns: Vec<String>, rows: Vec<Vec<DaxValue>>, ctx: FilterContext) -> TableResult<'a> {
    let mut table = synth_table(name.to_string(), columns, rows);
    table.col_types = infer_types(table.columns.len(), &table.rows);
    let n = table.rows.len();
    Ok((TableEval::Owned(table), (0..n).collect(), ctx))
}

/// `{v, ...}` (column "Value") or `{(a, b), ...}` (columns "Value1", "Value2").
pub(super) fn eval_constructor<'a>(
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let mut rows = Vec::with_capacity(args.len());
    for arg in args {
        let cells = match arg {
            Expr::Call { name, args } if name == "()" => args.as_slice(),
            other => std::slice::from_ref(other),
        };
        let row = cells
            .iter()
            .map(|e| evaluate_ast(e, model, ctx, row_stack, vars))
            .collect::<Result<Vec<_>, _>>()?;
        if rows.first().is_some_and(|first: &Vec<DaxValue>| first.len() != row.len()) {
            return Err("Construtor de tabela: todas as linhas precisam ter o mesmo número de valores.".to_string());
        }
        rows.push(row);
    }
    let width = rows.first().map_or(1, Vec::len);
    let columns = if width == 1 {
        vec!["Value".to_string()]
    } else {
        (1..=width).map(|i| format!("Value{i}")).collect()
    };
    owned("{}", columns, rows, ctx.clone())
}

/// `ROW("name", expr, ...)`
pub(super) fn eval_row<'a>(
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let pairs = parse_name_expr_pairs("ROW", args)?;
    let row = pairs
        .iter()
        .map(|(_, e)| evaluate_ast(e, model, ctx, row_stack, vars))
        .collect::<Result<Vec<_>, _>>()?;
    owned("ROW", pairs.into_iter().map(|(n, _)| n).collect(), vec![row], ctx.clone())
}

/// Output column names of a two-table result: model columns stay qualified,
/// extension columns keep their own name; duplicates are refused.
fn joined_name(model: &DaxModel, table: &DaxTableData, idx: usize) -> String {
    match column_lineage(model, table, idx) {
        Some((t, c)) => qualified_col_name(&t, &c),
        None => split_qualified_col(&table.columns[idx]).map_or_else(|| table.columns[idx].clone(), |(_, c)| c.to_string()),
    }
}

fn check_unique(function: &str, columns: &[String]) -> Result<(), String> {
    let mut seen = HashSet::new();
    match columns.iter().find(|c| !seen.insert(c.to_lowercase())) {
        Some(c) => Err(format!("{function}: coluna '{c}' duplicada no resultado")),
        None => Ok(()),
    }
}

/// `GENERATE(t1, t2)` / `GENERATEALL`: t2 is evaluated in the row context of
/// each row of t1.
pub(super) fn eval_generate<'a>(
    all: bool,
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let function = if all { "GENERATEALL" } else { "GENERATE" };
    let (left, left_rows, base_ctx) = eval_table_expr(&args[0], model, ctx, row_stack, vars)?;
    let left = left.as_ref();
    let mut columns: Vec<String> = (0..left.columns.len()).map(|i| joined_name(model, left, i)).collect();
    let mut right_names: Option<Vec<String>> = None;
    let mut rows = Vec::new();
    for &l in &left_rows {
        let mut stack = row_stack.to_vec();
        stack.push(RowContext { table: left, row_idx: l });
        let (right, right_rows, _) = eval_table_expr(&args[1], model, &base_ctx, &stack, vars)?;
        let right = right.as_ref();
        right_names.get_or_insert_with(|| (0..right.columns.len()).map(|i| joined_name(model, right, i)).collect());
        for &r in &right_rows {
            let mut row = left.rows[l].clone();
            row.extend(right.rows[r].clone());
            rows.push(row);
        }
        if all && right_rows.is_empty() {
            let mut row = left.rows[l].clone();
            row.extend(vec![DaxValue::Blank; right.columns.len()]);
            rows.push(row);
        }
    }
    columns.extend(right_names.unwrap_or_default());
    check_unique(function, &columns)?;
    owned(function, columns, rows, base_ctx)
}

/// `NATURALINNERJOIN` / `NATURALLEFTOUTERJOIN` on the columns both tables have
/// in common (same model column, or same name when neither comes from the
/// model). Joins that would need a model relationship are refused.
pub(super) fn eval_natural_join<'a>(
    outer: bool,
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let function = if outer { "NATURALLEFTOUTERJOIN" } else { "NATURALINNERJOIN" };
    let (left, left_rows, base_ctx) = eval_table_expr(&args[0], model, ctx, row_stack, vars)?;
    let (right, right_rows, _) = eval_table_expr(&args[1], model, ctx, row_stack, vars)?;
    let (left, right) = (left.as_ref(), right.as_ref());
    let bare = |name: &str| split_qualified_col(name).map_or(name, |(_, c)| c).to_lowercase();
    let mut common = Vec::new();
    for i in 0..left.columns.len() {
        for j in 0..right.columns.len() {
            if bare(&left.columns[i]) != bare(&right.columns[j]) {
                continue;
            }
            if column_lineage(model, left, i) != column_lineage(model, right, j) {
                return Err(format!(
                    "{function}: a coluna '{}' vem de colunas diferentes do modelo; junção por relacionamento não é suportada.",
                    bare(&left.columns[i])
                ));
            }
            common.push((i, j));
        }
    }
    if common.is_empty() {
        return Err(format!(
            "{function}: nenhuma coluna em comum (junção por relacionamento não é suportada)."
        ));
    }
    let rest: Vec<usize> = (0..right.columns.len()).filter(|j| !common.iter().any(|(_, c)| c == j)).collect();
    let mut columns: Vec<String> = (0..left.columns.len()).map(|i| joined_name(model, left, i)).collect();
    columns.extend(rest.iter().map(|&j| joined_name(model, right, j)));
    check_unique(function, &columns)?;
    let key = |t: &DaxTableData, row: usize, cols: &[usize]| {
        cols.iter().map(|&c| t.rows[row][c].canonical_key()).collect::<Vec<_>>().join("\u{1}")
    };
    let (left_keys, right_keys): (Vec<usize>, Vec<usize>) = common.iter().copied().unzip();
    let mut matches: HashMap<String, Vec<usize>> = HashMap::new();
    for &r in &right_rows {
        matches.entry(key(right, r, &right_keys)).or_default().push(r);
    }
    let mut rows = Vec::new();
    for &l in &left_rows {
        match matches.get(&key(left, l, &left_keys)) {
            Some(found) => {
                for &r in found {
                    let mut row = left.rows[l].clone();
                    row.extend(rest.iter().map(|&j| right.rows[r][j].clone()));
                    rows.push(row);
                }
            }
            None if outer => {
                let mut row = left.rows[l].clone();
                row.extend(vec![DaxValue::Blank; rest.len()]);
                rows.push(row);
            }
            None => {}
        }
    }
    owned(function, columns, rows, base_ctx)
}

fn column_arg<'m>(function: &str, model: &'m DaxModel, expr: &Expr) -> Result<(&'m DaxTableData, usize), String> {
    let Expr::TableColRef { table, column } = expr else {
        return Err(format!("{function} requer Tabela[Coluna]"));
    };
    let tbl = model.get_table(table).ok_or_else(|| format!("Tabela '{}' não encontrada", table))?;
    let cidx = tbl.get_col_idx(column).ok_or_else(|| format!("Coluna '{}[{}]' não encontrada", table, column))?;
    Ok((tbl, cidx))
}

fn distinct_sorted(table: &DaxTableData, cidx: usize, rows: &[usize]) -> Vec<DaxValue> {
    let mut seen = HashSet::new();
    let mut values: Vec<DaxValue> = rows
        .iter()
        .map(|&i| table.rows[i][cidx].clone())
        .filter(|v| !v.is_blank() && seen.insert(v.canonical_key()))
        .collect();
    values.sort_by(|a, b| compare_dax_values(a, b).cmp(&0));
    values
}

/// `FILTERS(column)`: the values of the filters applied directly to the column
/// (all its values when it is not filtered).
pub(super) fn eval_filters<'a>(args: &[Expr], model: &'a DaxModel, ctx: &FilterContext) -> TableResult<'a> {
    let (tbl, cidx) = column_arg("FILTERS", model, &args[0])?;
    let (t, c) = (tbl.name.to_lowercase(), tbl.columns[cidx].to_lowercase());
    let mut direct = FilterContext::default();
    if let Some(allowed) = ctx.filters.get(&t).and_then(|m| m.get(&c)) {
        direct.set_column_filter(&t, &c, allowed.clone());
    }
    if let Some((lo, hi)) = ctx.range_filters.get(&t).and_then(|m| m.get(&c)) {
        direct.set_range_filter(&t, &c, lo.clone(), hi.clone());
    }
    direct.tuple_filters = ctx.tuple_filters.iter().filter(|f| f.table == t && f.columns.contains(&c)).cloned().collect();
    let values = distinct_sorted(tbl, cidx, &model.get_visible_row_indices(&tbl.name, &direct));
    let name = tbl.name.clone();
    let column = tbl.columns[cidx].clone();
    let col_type = tbl.col_types[cidx];
    let mut synth = synth_table(name, vec![column], values.into_iter().map(|v| vec![v]).collect());
    synth.col_types = vec![col_type];
    let n = synth.rows.len();
    Ok((TableEval::Owned(synth), (0..n).collect(), ctx.clone()))
}

/// `CONTAINS(table, column, value, [column, value]...)`
pub(super) fn eval_contains(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    if !(args.len() - 1).is_multiple_of(2) {
        return Err("CONTAINS requer (tabela, coluna, valor, ...)".to_string());
    }
    let (table, rows, _) = eval_table_expr(&args[0], model, ctx, row_stack, vars)?;
    let table = table.as_ref();
    let mut wanted = Vec::new();
    for pair in args[1..].chunks(2) {
        let idx = match &pair[0] {
            Expr::TableColRef { table: t, column } => row_col_idx(table, t, column),
            Expr::BracketRef(column) => bare_col_idx(table, column),
            _ => None,
        }
        .ok_or_else(|| "CONTAINS: a coluna não pertence à tabela".to_string())?;
        wanted.push((idx, evaluate_ast(&pair[1], model, ctx, row_stack, vars)?));
    }
    Ok(DaxValue::Boolean(rows.iter().any(|&r| wanted.iter().all(|(i, v)| table.rows[r][*i].dax_equals(v)))))
}

/// `ISAFTER` / `ISONORAFTER(value1, value2, [ASC|DESC], ...)`: would a row with
/// these keys come after (or on) the given position in that sort order?
pub(super) fn eval_is_after(
    or_on: bool,
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    let direction = |e: Option<&Expr>| match e {
        Some(Expr::Ident(s)) if s.eq_ignore_ascii_case("ASC") => Some(false),
        Some(Expr::Ident(s)) if s.eq_ignore_ascii_case("DESC") => Some(true),
        _ => None,
    };
    let mut keys = Vec::new();
    let mut i = 0;
    while i + 1 < args.len() {
        let value = evaluate_ast(&args[i], model, ctx, row_stack, vars)?;
        let position = evaluate_ast(&args[i + 1], model, ctx, row_stack, vars)?;
        let order = direction(args.get(i + 2));
        i += if order.is_some() { 3 } else { 2 };
        keys.push((value, position, order.unwrap_or(false)));
    }
    if i != args.len() {
        return Err("ISAFTER/ISONORAFTER: esperados pares (valor, posição, [ASC|DESC])".to_string());
    }
    for (value, position, descending) in keys {
        let ord = compare_dax_values(&value, &position);
        if ord != 0 {
            return Ok(DaxValue::Boolean((ord > 0) != descending));
        }
    }
    Ok(DaxValue::Boolean(or_on))
}

/// `FIRSTNONBLANKVALUE` / `LASTNONBLANKVALUE(column, expr)`: the expression at
/// the first (last) value of the column where it is not BLANK.
pub(super) fn eval_nonblank_value(
    last: bool,
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    let (tbl, cidx) = column_arg("FIRSTNONBLANKVALUE/LASTNONBLANKVALUE", model, &args[0])?;
    let base = apply_context_transition(model, ctx, row_stack);
    let mut values = distinct_sorted(tbl, cidx, &model.get_visible_row_indices(&tbl.name, &base));
    if last {
        values.reverse();
    }
    for value in values {
        let mut next = base.clone();
        next.set_column_filter(&tbl.name, &tbl.columns[cidx], [value.value_key()].into_iter().collect());
        let result = evaluate_ast(&args[1], model, &next, &[], vars)?;
        if !result.is_blank() {
            return Ok(result);
        }
    }
    Ok(DaxValue::Blank)
}

/// `RANK.EQ(value, column, [order])`: ties share a rank; BLANK when the value is
/// not in the column.
pub(super) fn eval_rank_eq(
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    let value = evaluate_ast(&args[0], model, ctx, row_stack, vars)?;
    let (tbl, cidx) = column_arg("RANK.EQ", model, &args[1])?;
    let ascending = match args.get(2) {
        None | Some(Expr::Blank) => false,
        Some(Expr::Ident(s)) if s.eq_ignore_ascii_case("ASC") => true,
        Some(Expr::Ident(s)) if s.eq_ignore_ascii_case("DESC") => false,
        Some(e) => evaluate_ast(e, model, ctx, row_stack, vars)?.as_bool(),
    };
    let Some(value) = value.as_f64().filter(|_| !value.is_blank()) else { return Ok(DaxValue::Blank) };
    let numbers: Vec<f64> = model
        .get_visible_row_indices(&tbl.name, ctx)
        .into_iter()
        .map(|i| &tbl.rows[i][cidx])
        .filter(|v| !v.is_blank())
        .filter_map(DaxValue::as_f64)
        .collect();
    if !numbers.contains(&value) {
        return Ok(DaxValue::Blank);
    }
    let before = numbers.iter().filter(|&&n| if ascending { n < value } else { n > value }).count();
    Ok(DaxValue::Integer(before as i64 + 1))
}
