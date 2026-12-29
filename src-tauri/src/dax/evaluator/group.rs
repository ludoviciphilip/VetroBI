// SPDX-License-Identifier: 0BSD
//! Grouping table functions: SUMMARIZE (with ROLLUP), SUMMARIZECOLUMNS (with
//! ROLLUPADDISSUBTOTAL, ROLLUPGROUP, IGNORE) and GROUPBY/CURRENTGROUP.

use super::*;
use std::cell::RefCell;

type Column = (String, String);
type TableResult<'a> = Result<(TableEval<'a>, Vec<usize>, FilterContext), String>;

thread_local! {
    /// Columns rolled up in the SUMMARIZE subtotal row being evaluated.
    static ROLLED_UP: RefCell<Vec<Vec<Column>>> = const { RefCell::new(Vec::new()) };
    /// Rows of the GROUPBY group being aggregated.
    static CURRENT_GROUP: RefCell<Vec<DaxTableData>> = const { RefCell::new(Vec::new()) };
}

struct Pushed<T: 'static>(&'static std::thread::LocalKey<RefCell<Vec<T>>>);
impl<T> Pushed<T> {
    fn new(key: &'static std::thread::LocalKey<RefCell<Vec<T>>>, value: T) -> Self {
        key.with(|k| k.borrow_mut().push(value));
        Pushed(key)
    }
}
impl<T> Drop for Pushed<T> {
    fn drop(&mut self) {
        self.0.with(|k| k.borrow_mut().pop());
    }
}

/// DAX `ISSUBTOTAL(column)`: only meaningful inside a SUMMARIZE extension.
pub(super) fn eval_issubtotal(args: &[Expr]) -> Result<DaxValue, String> {
    let Some(Expr::TableColRef { table, column }) = args.first() else {
        return Err("ISSUBTOTAL requer Tabela[Coluna]".to_string());
    };
    ROLLED_UP.with(|r| match r.borrow().last() {
        Some(rolled) => Ok(DaxValue::Boolean(
            rolled.iter().any(|(t, c)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column)),
        )),
        None => Err("ISSUBTOTAL só pode ser usada dentro de SUMMARIZE.".to_string()),
    })
}

/// A set of columns that roll up together (a column, or a ROLLUPGROUP) and the
/// name of its IsSubtotal column, when it has one.
struct Level {
    columns: Vec<Column>,
    flag: Option<String>,
}

/// Group-by arguments of one kind: always present, or a rollup hierarchy.
struct Block {
    levels: Vec<Level>,
    rollup: bool,
}

fn group_columns(expr: &Expr) -> Result<Option<Vec<Column>>, String> {
    match expr {
        Expr::TableColRef { table, column } => Ok(Some(vec![(table.clone(), column.clone())])),
        Expr::Call { name, args } if name.eq_ignore_ascii_case("ROLLUPGROUP") => args
            .iter()
            .map(|a| match a {
                Expr::TableColRef { table, column } => Ok((table.clone(), column.clone())),
                _ => Err("ROLLUPGROUP só aceita colunas".to_string()),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Ok(None),
    }
}

fn call_named<'e>(expr: &'e Expr, function: &str) -> Option<&'e [Expr]> {
    match expr {
        Expr::Call { name, args } if name.eq_ignore_ascii_case(function) => Some(args),
        _ => None,
    }
}

/// Every combination of rollup depths: `active[block]` = how many levels stay.
fn grouping_sets(blocks: &[Block]) -> Vec<Vec<usize>> {
    blocks.iter().fold(vec![vec![]], |sets, block| {
        let depths: Vec<usize> =
            if block.rollup { (0..=block.levels.len()).rev().collect() } else { vec![block.levels.len()] };
        sets.iter()
            .flat_map(|set| depths.iter().map(|&d| set.iter().copied().chain([d]).collect()))
            .collect()
    })
}

fn table_of(columns: &[String], types: &[ColumnType], rows: Vec<Vec<DaxValue>>, name: &str) -> DaxTableData {
    let mut table = synth_table(name.to_string(), columns.to_vec(), rows);
    table.col_types = types.to_vec();
    table
}

fn value_type(values: impl Iterator<Item = DaxValue>) -> ColumnType {
    let mut found = None;
    for v in values {
        let kind = match v {
            DaxValue::Blank => continue,
            DaxValue::Integer(_) => ColumnType::Integer,
            DaxValue::Decimal(_) => ColumnType::Decimal,
            DaxValue::Currency(_) => ColumnType::Currency,
            DaxValue::DateTime(_) => ColumnType::Date,
            DaxValue::Boolean(_) => ColumnType::Boolean,
            DaxValue::Text(_) => ColumnType::Text,
        };
        match found {
            None => found = Some(kind),
            Some(previous) if previous == kind => {}
            // Integers and decimals mix into a decimal column.
            Some(ColumnType::Integer | ColumnType::Decimal)
                if matches!(kind, ColumnType::Integer | ColumnType::Decimal) =>
            {
                found = Some(ColumnType::Decimal)
            }
            Some(_) => return ColumnType::Text,
        }
    }
    found.unwrap_or(ColumnType::Text)
}

/// Column types of a synthetic table, from the values it holds.
pub(super) fn infer_types(columns: usize, rows: &[Vec<DaxValue>]) -> Vec<ColumnType> {
    (0..columns).map(|c| value_type(rows.iter().map(|r| r[c].clone()))).collect()
}

/// SUMMARIZE(table, groupBy_col..., [ROLLUP(col...)], ["name", expr]...): distinct
/// combinations of the group-by columns over the visible rows of `table` (group-by
/// columns may live in tables reached via many-to-one relationships). Extension
/// columns are evaluated once per group, in the filter context of that group.
pub(super) fn eval_summarize<'a>(
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let (base, base_indices, base_ctx) = eval_table_expr(&args[0], model, ctx, row_stack, vars)?;
    let base_t = base.as_ref();

    let mut blocks: Vec<Block> = Vec::new();
    let mut pos = 1;
    while let Some(expr) = args.get(pos) {
        if let Some(columns) = group_columns(expr)? {
            blocks.push(Block { levels: vec![Level { columns, flag: None }], rollup: false });
        } else if let Some(rolled) = call_named(expr, "ROLLUP") {
            let levels = rolled
                .iter()
                .map(|e| match group_columns(e)? {
                    Some(columns) => Ok(Level { columns, flag: None }),
                    None => Err("ROLLUP só aceita colunas ou ROLLUPGROUP".to_string()),
                })
                .collect::<Result<Vec<_>, String>>()?;
            blocks.push(Block { levels, rollup: true });
        } else {
            break;
        }
        pos += 1;
    }
    let extensions = parse_name_expr_pairs("SUMMARIZE", &args[pos..])?;
    let group_cols: Vec<Column> =
        blocks.iter().flat_map(|b| b.levels.iter().flat_map(|l| l.columns.iter().cloned())).collect();

    // Per group-by column: Some(idx) when it's a column of the base table itself, None when it
    // must be fetched through relationships (RELATED-style lookup).
    let mut sources = Vec::with_capacity(group_cols.len());
    for (t, c) in &group_cols {
        let direct = row_col_idx(base_t, t, c);
        if direct.is_none() && model.get_table(t).and_then(|mt| mt.get_col_idx(c)).is_none() {
            return Err(format!("SUMMARIZE: coluna '{}[{}]' não encontrada", t, c));
        }
        sources.push(direct);
    }
    let full_rows: Vec<Vec<DaxValue>> = base_indices
        .iter()
        .map(|&r_idx| {
            let rc = RowContext { table: base_t, row_idx: r_idx };
            group_cols
                .iter()
                .zip(&sources)
                .map(|((t, c), src)| match src {
                    Some(cidx) => base_t.rows[r_idx][*cidx].clone(),
                    None => resolve_related(model, &rc, t, c).unwrap_or(DaxValue::Blank),
                })
                .collect()
        })
        .collect();

    let mut out: Vec<Vec<DaxValue>> = Vec::new();
    for set in grouping_sets(&blocks) {
        let mut active = Vec::new();
        let mut rolled = Vec::new();
        let mut position = 0;
        for (block, &depth) in blocks.iter().zip(&set) {
            for (i, level) in block.levels.iter().enumerate() {
                for column in &level.columns {
                    if i < depth {
                        active.push(position);
                    } else {
                        rolled.push(column.clone());
                    }
                    position += 1;
                }
            }
        }
        let names: Vec<String> =
            active.iter().map(|&i| qualified_col_name(&group_cols[i].0, &group_cols[i].1)).collect();
        let mut seen = HashSet::new();
        let mut groups = Vec::new();
        for row in &full_rows {
            let key: Vec<DaxValue> = active.iter().map(|&i| row[i].clone()).collect();
            if seen.insert(key.iter().map(|v| v.canonical_key()).collect::<Vec<_>>().join("\u{1}")) {
                groups.push(key);
            }
        }
        let groups = synth_table("SUMMARIZE".to_string(), names, groups);
        let _rolled = Pushed::new(&ROLLED_UP, rolled);
        for g_idx in 0..groups.rows.len() {
            let mut row = vec![DaxValue::Blank; group_cols.len()];
            for (value, &i) in groups.rows[g_idx].iter().zip(&active) {
                row[i] = value.clone();
            }
            let rc = RowContext { table: &groups, row_idx: g_idx };
            let group_ctx = apply_lineage_transition(model, &base_ctx, &rc);
            let mut stack = row_stack.to_vec();
            stack.push(rc);
            for (_, e) in &extensions {
                row.push(evaluate_ast(e, model, &group_ctx, &stack, vars)?);
            }
            out.push(row);
        }
    }
    let mut columns: Vec<String> = group_cols.iter().map(|(t, c)| qualified_col_name(t, c)).collect();
    columns.extend(extensions.iter().map(|(n, _)| n.clone()));
    let types = infer_types(columns.len(), &out);
    let n = out.len();
    Ok((TableEval::Owned(table_of(&columns, &types, out, "SUMMARIZE")), (0..n).collect(), base_ctx))
}

fn parse_rollup_add_subtotal(args: &[Expr]) -> Result<Block, String> {
    let unsupported = || {
        "ROLLUPADDISSUBTOTAL: filtros de nível não são suportados; use (coluna, \"nome\", ...).".to_string()
    };
    let mut levels = Vec::new();
    let mut i = usize::from(matches!(args.first(), Some(Expr::Blank)));
    while i < args.len() {
        if matches!(args[i], Expr::Blank) {
            i += 1;
            continue;
        }
        let columns = group_columns(&args[i])?.ok_or_else(unsupported)?;
        let Some(Expr::Text(flag)) = args.get(i + 1) else {
            return Err("ROLLUPADDISSUBTOTAL: cada coluna precisa do nome da coluna IsSubtotal".to_string());
        };
        levels.push(Level { columns, flag: Some(flag.clone()) });
        i += 2;
    }
    Ok(Block { levels, rollup: true })
}

/// Visible combinations of `columns` under `ctx`: distinct tuples per table,
/// then the cartesian product across tables (including blank members).
fn combinations(model: &DaxModel, ctx: &FilterContext, columns: &[Column]) -> Result<Vec<Vec<DaxValue>>, String> {
    let mut table_order: Vec<String> = Vec::new();
    let mut by_table: HashMap<String, Vec<(usize, usize)>> = HashMap::new(); // table_lower -> [(orig_pos, tbl_cidx)]
    for (pos, (t, c)) in columns.iter().enumerate() {
        let mt = model.get_table(t).ok_or_else(|| format!("SUMMARIZECOLUMNS: tabela '{}' não encontrada", t))?;
        let cidx = mt
            .get_col_idx(c)
            .ok_or_else(|| format!("SUMMARIZECOLUMNS: coluna '{}[{}]' não encontrada", t, c))?;
        let tl = mt.name.to_lowercase();
        if !by_table.contains_key(&tl) {
            table_order.push(mt.name.clone());
        }
        by_table.entry(tl).or_default().push((pos, cidx));
    }

    let max_combos = 100_000usize;
    let mut combos: Vec<Vec<DaxValue>> = vec![vec![DaxValue::Blank; columns.len()]];
    for tname in &table_order {
        let tbl = model.get_table(tname).ok_or_else(|| format!("Tabela '{}' não encontrada", tname))?;
        let cols_spec = &by_table[&tname.to_lowercase()];
        let mut seen = HashSet::new();
        let mut tuples = Vec::new();
        for r_idx in model.get_visible_row_indices(tname, ctx) {
            let tup: Vec<DaxValue> = cols_spec.iter().map(|&(_, ci)| tbl.rows[r_idx][ci].clone()).collect();
            if seen.insert(tup.iter().map(|v| v.canonical_key()).collect::<Vec<_>>().join("\u{1}")) {
                tuples.push(tup);
            }
        }
        // v0.12 Frente B: a fact row whose relationship key matches NO row
        // of `tname` at all (an orphan) attributes to the dimension's
        // blank member — same correction as `query_planner::collect_sorted_entries`
        // — so SUMMARIZECOLUMNS must show an all-BLANK tuple for this
        // table too, unless one already exists or the blank member is filtered out.
        if !tuples.iter().any(|t| t.iter().all(DaxValue::is_blank))
            && model.blank_member_visible(&tname.to_lowercase(), ctx)
            && super::super::query_planner::relationship_orphans_exist(model, ctx, tname)
        {
            tuples.push(vec![DaxValue::Blank; cols_spec.len()]);
        }
        if tuples.is_empty() {
            return Ok(Vec::new());
        }
        let mut next = Vec::with_capacity((combos.len() * tuples.len()).min(max_combos));
        'outer: for base_row in &combos {
            for tup in &tuples {
                if next.len() >= max_combos {
                    break 'outer;
                }
                let mut r = base_row.clone();
                for (&(pos, _), val) in cols_spec.iter().zip(tup.iter()) {
                    r[pos] = val.clone();
                }
                next.push(r);
            }
        }
        combos = next;
    }
    Ok(combos)
}

/// `SUMMARIZECOLUMNS(groupBy..., [filterTable...], ["name", expr]...)`
pub(super) fn eval_summarizecolumns<'a>(
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut g_end = 0;
    while let Some(expr) = args.get(g_end) {
        if let Some(columns) = group_columns(expr)? {
            blocks.push(Block { levels: vec![Level { columns, flag: None }], rollup: false });
        } else if let Some(rolled) = call_named(expr, "ROLLUPADDISSUBTOTAL") {
            blocks.push(parse_rollup_add_subtotal(rolled)?);
        } else {
            break;
        }
        g_end += 1;
    }

    // Trailing extension pairs `("name", expr)`.
    let ext_start = (g_end..=args.len())
        .find(|&i| (args.len() - i).is_multiple_of(2) && (i..args.len()).step_by(2).all(|k| matches!(args[k], Expr::Text(_))))
        .unwrap_or(args.len());

    let filter_args = &args[g_end..ext_start];
    let extensions: Vec<(String, &Expr, bool)> = parse_name_expr_pairs("SUMMARIZECOLUMNS", &args[ext_start..])?
        .into_iter()
        .map(|(name, expr)| match call_named(expr, "IGNORE") {
            Some([inner]) => (name, inner, true),
            _ => (name, expr, false),
        })
        .collect();

    let mut eval_ctx = ctx.clone();
    apply_calculate_filters(filter_args, model, ctx, &mut eval_ctx, row_stack, vars)?;

    let group_cols: Vec<Column> =
        blocks.iter().flat_map(|b| b.levels.iter().flat_map(|l| l.columns.iter().cloned())).collect();
    // Output layout: each level's columns followed by its IsSubtotal column.
    let mut columns: Vec<String> = Vec::new();
    let mut types: Vec<ColumnType> = Vec::new();
    for block in &blocks {
        for level in &block.levels {
            for (t, c) in &level.columns {
                let mt = model.get_table(t).ok_or_else(|| format!("SUMMARIZECOLUMNS: tabela '{}' não encontrada", t))?;
                let cidx = mt
                    .get_col_idx(c)
                    .ok_or_else(|| format!("SUMMARIZECOLUMNS: coluna '{}[{}]' não encontrada", t, c))?;
                columns.push(qualified_col_name(t, c));
                types.push(mt.col_types.get(cidx).copied().unwrap_or(ColumnType::Text));
            }
            if let Some(flag) = &level.flag {
                columns.push(flag.clone());
                types.push(ColumnType::Boolean);
            }
        }
    }
    let first_extension = columns.len();
    columns.extend(extensions.iter().map(|(n, _, _)| n.clone()));
    let all_ignored = extensions.iter().all(|(_, _, ignored)| *ignored);

    let mut out: Vec<Vec<DaxValue>> = Vec::new();
    // With no group-by and no measure there is nothing to return.
    let sets = if group_cols.is_empty() && extensions.is_empty() { Vec::new() } else { grouping_sets(&blocks) };
    for set in sets {
        let active: Vec<Column> = blocks
            .iter()
            .zip(&set)
            .flat_map(|(b, &d)| b.levels[..d].iter().flat_map(|l| l.columns.iter().cloned()))
            .collect();
        let names: Vec<String> = active.iter().map(|(t, c)| qualified_col_name(t, c)).collect();
        let active_types: Vec<ColumnType> = active
            .iter()
            .filter_map(|(t, c)| model.get_table(t).and_then(|mt| mt.get_col_idx(c).and_then(|i| mt.col_types.get(i).copied())))
            .collect();
        let groups = table_of(&names, &active_types, combinations(model, &eval_ctx, &active)?, "SUMMARIZECOLUMNS");
        for g_idx in 0..groups.rows.len() {
            let mut values = Vec::with_capacity(extensions.len());
            if !active.is_empty() {
                let rc = RowContext { table: &groups, row_idx: g_idx };
                let group_ctx = apply_lineage_transition(model, &eval_ctx, &rc);
                let mut stack = row_stack.to_vec();
                stack.push(rc);
                for (_, e, _) in &extensions {
                    values.push(evaluate_ast(e, model, &group_ctx, &stack, vars)?);
                }
            } else {
                for (_, e, _) in &extensions {
                    values.push(evaluate_ast(e, model, &eval_ctx, row_stack, vars)?);
                }
            }
            let has_value = values.iter().zip(&extensions).any(|(v, (_, _, ignored))| (all_ignored || !ignored) && !v.is_blank());
            if !extensions.is_empty() && !has_value {
                continue;
            }
            let mut row = Vec::with_capacity(columns.len());
            let mut group_value = groups.rows[g_idx].iter();
            for (block, &depth) in blocks.iter().zip(&set) {
                for (i, level) in block.levels.iter().enumerate() {
                    for _ in &level.columns {
                        let value = if i < depth { group_value.next().cloned() } else { None };
                        row.push(value.unwrap_or(DaxValue::Blank));
                    }
                    if level.flag.is_some() {
                        row.push(DaxValue::Boolean(i >= depth));
                    }
                }
            }
            row.extend(values);
            out.push(row);
        }
    }
    types.extend((first_extension..columns.len()).map(|c| value_type(out.iter().map(|r| r[c].clone()))));
    let n = out.len();
    Ok((TableEval::Owned(table_of(&columns, &types, out, "SUMMARIZECOLUMNS")), (0..n).collect(), eval_ctx))
}

/// GROUPBY may only aggregate with X functions over CURRENTGROUP().
fn check_current_group(expr: &Expr, model: &DaxModel) -> Result<(), String> {
    let error = || "GROUPBY: agregue com SUMX/AVERAGEX/MINX/MAXX/COUNTX(CURRENTGROUP(), ...).".to_string();
    match expr {
        Expr::Call { name, args } => {
            let upper = name.to_uppercase();
            if upper.ends_with('X') || upper.ends_with("X.S") || upper.ends_with("X.P") {
                if let Some(first) = args.first() {
                    if call_named(first, "CURRENTGROUP").is_some() {
                        return Ok(());
                    }
                }
            }
            if !is_row_function(&upper) {
                return Err(error());
            }
            args.iter().try_for_each(|a| check_current_group(a, model))
        }
        Expr::BracketRef(name) if model.get_measure(name).is_some() => Err(error()),
        Expr::Unary { expr, .. } => check_current_group(expr, model),
        Expr::Binary { left, right, .. } => {
            check_current_group(left, model)?;
            check_current_group(right, model)
        }
        _ => Ok(()),
    }
}

/// `GROUPBY(table, groupBy_col..., ["name", expr]...)`: groups without context
/// transition; the expressions iterate CURRENTGROUP().
pub(super) fn eval_groupby<'a>(
    args: &[Expr],
    model: &'a DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> TableResult<'a> {
    let (base, base_indices, base_ctx) = eval_table_expr(&args[0], model, ctx, row_stack, vars)?;
    let base_t = base.as_ref();
    // Some(column of the base table), or None + a column of a related table.
    let mut keys: Vec<(Option<usize>, Column)> = Vec::new();
    let mut columns = Vec::new();
    let mut pos = 1;
    while let Some(expr) = args.get(pos) {
        match expr {
            Expr::TableColRef { table, column } => {
                let index = row_col_idx(base_t, table, column);
                if index.is_none() && model.get_table(table).and_then(|t| t.get_col_idx(column)).is_none() {
                    return Err(format!("GROUPBY: coluna '{table}[{column}]' não encontrada"));
                }
                keys.push((index, (table.clone(), column.clone())));
                columns.push(qualified_col_name(table, column));
            }
            Expr::BracketRef(column) => {
                let index = bare_col_idx(base_t, column)
                    .ok_or_else(|| format!("GROUPBY: coluna '[{column}]' não encontrada na tabela"))?;
                keys.push((Some(index), (String::new(), column.clone())));
                columns.push(base_t.columns[index].clone());
            }
            _ => break,
        }
        pos += 1;
    }
    let extensions = parse_name_expr_pairs("GROUPBY", &args[pos..])?;
    for (_, e) in &extensions {
        check_current_group(e, model)?;
    }

    let mut order: Vec<(Vec<DaxValue>, Vec<usize>)> = Vec::new();
    let mut groups: HashMap<String, usize> = HashMap::new();
    for &r_idx in &base_indices {
        let rc = RowContext { table: base_t, row_idx: r_idx };
        let values: Vec<DaxValue> = keys
            .iter()
            .map(|(index, (t, c))| match index {
                Some(i) => base_t.rows[r_idx][*i].clone(),
                None => resolve_related(model, &rc, t, c).unwrap_or(DaxValue::Blank),
            })
            .collect();
        let key = values.iter().map(|v| v.canonical_key()).collect::<Vec<_>>().join("\u{1}");
        let group = *groups.entry(key).or_insert_with(|| {
            order.push((values, Vec::new()));
            order.len() - 1
        });
        order[group].1.push(r_idx);
    }

    let mut out = Vec::with_capacity(order.len());
    for (mut row, members) in order {
        let mut group = synth_table(
            base_t.name.clone(),
            base_t.columns.clone(),
            members.iter().map(|&i| base_t.rows[i].clone()).collect(),
        );
        group.col_types = base_t.col_types.clone();
        let _group = Pushed::new(&CURRENT_GROUP, group);
        for (_, e) in &extensions {
            row.push(evaluate_ast(e, model, &base_ctx, row_stack, vars)?);
        }
        out.push(row);
    }
    columns.extend(extensions.iter().map(|(n, _)| n.clone()));
    let types = infer_types(columns.len(), &out);
    let n = out.len();
    Ok((TableEval::Owned(table_of(&columns, &types, out, "GROUPBY")), (0..n).collect(), base_ctx))
}

/// `CURRENTGROUP()`: the rows of the GROUPBY group being aggregated.
pub(super) fn eval_current_group<'a>(ctx: &FilterContext) -> TableResult<'a> {
    let group = CURRENT_GROUP
        .with(|g| g.borrow().last().cloned())
        .ok_or_else(|| "CURRENTGROUP só pode ser usada dentro de GROUPBY.".to_string())?;
    let n = group.rows.len();
    Ok((TableEval::Owned(group), (0..n).collect(), ctx.clone()))
}
