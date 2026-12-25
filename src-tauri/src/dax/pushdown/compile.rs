// SPDX-License-Identifier: 0BSD
//! Measure compiler. The DAX expression is rewritten so that every
//! aggregation becomes a variable filled by SQL (a "leaf"); measure
//! references become bindings and `CALCULATE` only changes the
//! `FilterContext` its argument's leaves are built from. What is left
//! (arithmetic, `VAR`, `IF`, `SWITCH`, `DIVIDE`...) is evaluated by the DAX
//! engine itself, so those semantics can't diverge. Leaves are deduplicated,
//! so a deeply expanded measure never grows the SQL.

use super::super::ast::{BinaryOp, Expr};
use super::super::evaluator::{calculate_context, evaluate_ast, RowContext};
use super::super::filter_context::{FilterContext, ValueKey};
use super::super::query_planner::eval_field_opt;
use super::super::{parser, ColumnType, DaxModel, DaxValue};
use super::filters::{self, FactSource};
use super::keys;
use super::row::{Kind, RowCompiler};
use super::schema::{self, Class};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_DEPTH: usize = 64;

/// Aggregation of a leaf's row values. `bool` = Currency (scaled BIGINT rows).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Agg {
    Sum(bool),
    Avg(bool),
    Min(bool),
    Max(bool),
    /// `COUNTX`: BLANK when nothing to count.
    CountValues,
    /// `COUNT`/`COUNTA`: BLANK only when there are no rows.
    Count,
    CountRows,
    Distinct,
}

/// Type the engine gives the aggregate's result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Out {
    Smart,
    Currency,
    Integer,
    Decimal,
}

impl Out {
    pub(super) fn value(self, v: Option<f64>) -> DaxValue {
        match v {
            None => DaxValue::Blank,
            Some(v) => match self {
                Out::Smart => DaxValue::number_smart(v),
                Out::Currency => DaxValue::Currency((v * 10_000.0).round() as i64),
                Out::Integer => DaxValue::Integer(v as i64),
                Out::Decimal => DaxValue::Decimal(v),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Leaf {
    pub table: String,
    pub value: Option<String>,
    /// Empty = every row.
    pub cond: String,
    pub agg: Agg,
    /// A plain visual column: a zero count is BLANK.
    pub zero_is_blank: bool,
    pub out: Out,
}

#[derive(Debug, Default)]
pub(super) struct Program {
    consts: Vec<(String, DaxValue)>,
    bindings: Vec<(String, Expr)>,
    root: Option<Expr>,
    leaves: HashSet<usize>,
}

impl Program {
    pub(super) fn eval(&self, model: &DaxModel, leaf: &dyn Fn(usize) -> DaxValue) -> Result<Option<f64>, String> {
        let mut vars: HashMap<String, DaxValue> = self.leaves.iter().map(|&i| (leaf_name(i), leaf(i))).collect();
        vars.extend(self.consts.iter().cloned());
        let ctx = FilterContext::default();
        for (name, expr) in &self.bindings {
            let v = evaluate_ast(expr, model, &ctx, &[], &vars)?;
            vars.insert(name.clone(), v);
        }
        let root = self.root.as_ref().ok_or_else(|| "medida vazia".to_string())?;
        let v = evaluate_ast(root, model, &ctx, &[], &vars)?;
        Ok(Some(v).filter(|v| !v.is_blank()).and_then(|v| v.as_f64()))
    }
}

fn leaf_name(i: usize) -> String {
    format!("__vbl{i}")
}

/// Column of an axis of the visual, lowercase.
pub(super) type Axis = (String, String);

pub(super) struct Compiler<'a> {
    pub model: &'a DaxModel,
    pub dims: DaxModel,
    conn: &'a duckdb::Connection,
    pub sources: BTreeMap<String, FactSource>,
    pub leaves: Vec<Leaf>,
    leaf_index: HashMap<String, usize>,
    predicates: HashMap<String, (String, String, HashSet<ValueKey>)>,
    conditions: HashMap<(String, String), String>,
    parsed: HashMap<String, Expr>,
    pub axes: Vec<Axis>,
    /// Something in this query can only be answered context by context.
    pub per_context: bool,
    // State of the program being compiled.
    program: Program,
    memo: HashMap<(String, String), String>,
    stack: Vec<String>,
}

/// Canonical text of the parts of a context that leaves depend on.
fn signature(ctx: &FilterContext) -> String {
    let mut parts = Vec::new();
    for (t, cols) in &ctx.filters {
        if cols.is_empty() {
            parts.push(format!("{t}."));
        }
        for (c, set) in cols {
            let mut keys: Vec<&ValueKey> = set.iter().collect();
            keys.sort();
            parts.push(format!("{t}.{c}={keys:?}"));
        }
    }
    for (t, cols) in &ctx.range_filters {
        for (c, r) in cols {
            parts.push(format!("{t}.{c}~{r:?}"));
        }
    }
    parts.sort();
    parts.join(";")
}

fn is_time_modifier(name: &str) -> bool {
    matches!(
        name,
        "DATEADD" | "SAMEPERIODLASTYEAR" | "PARALLELPERIOD" | "DATESYTD" | "DATESQTD" | "DATESMTD"
            | "PREVIOUSDAY" | "NEXTDAY" | "PREVIOUSMONTH" | "NEXTMONTH" | "PREVIOUSQUARTER" | "NEXTQUARTER"
            | "PREVIOUSYEAR" | "NEXTYEAR"
    )
}

/// The only column a row predicate reads; refuses anything that could depend
/// on the context (measures, aggregations, variables).
fn predicate_column(e: &Expr, found: &mut Option<(String, String)>) -> Result<(), String> {
    match e {
        Expr::Blank | Expr::Number(_) | Expr::Text(_) | Expr::Boolean(_) => Ok(()),
        Expr::TableColRef { table, column } => {
            let col = (table.to_lowercase(), column.to_lowercase());
            match found {
                Some(c) if *c != col => Err("predicado do CALCULATE usa mais de uma coluna".to_string()),
                _ => {
                    *found = Some(col);
                    Ok(())
                }
            }
        }
        Expr::Unary { expr, .. } => predicate_column(expr, found),
        Expr::Binary { left, right, .. } => {
            predicate_column(left, found)?;
            predicate_column(right, found)
        }
        Expr::InList { expr, list } => {
            predicate_column(expr, found)?;
            list.iter().try_for_each(|i| predicate_column(i, found))
        }
        Expr::Call { name, args }
            if matches!(name.to_uppercase().as_str(), "NOT" | "AND" | "OR" | "ISBLANK" | "TRUE" | "FALSE" | "BLANK") =>
        {
            args.iter().try_for_each(|i| predicate_column(i, found))
        }
        _ => Err("filtro do CALCULATE não é um predicado simples de coluna".to_string()),
    }
}

impl<'a> Compiler<'a> {
    pub(super) fn new(model: &'a DaxModel, conn: &'a duckdb::Connection, axes: Vec<Axis>) -> Self {
        Compiler {
            model,
            dims: schema::dimension_model(model),
            conn,
            sources: BTreeMap::new(),
            leaves: Vec::new(),
            leaf_index: HashMap::new(),
            predicates: HashMap::new(),
            conditions: HashMap::new(),
            parsed: HashMap::new(),
            axes,
            per_context: false,
            program: Program::default(),
            memo: HashMap::new(),
            stack: Vec::new(),
        }
    }

    /// Program for one y field (measure, or column + aggregation) under `ctx`.
    pub(super) fn field(
        &mut self,
        default_table: &str,
        field: &str,
        agg: &str,
        ctx: &FilterContext,
    ) -> Result<Program, String> {
        self.program = Program::default();
        self.memo.clear();
        self.stack.clear();
        let clean = field.trim().trim_start_matches('Σ').trim();
        let root = if self.model.get_measure(clean).is_some() {
            self.measure(clean, ctx).map_err(|e| format!("medida '{clean}': {e}"))?
        } else {
            self.plain(default_table, clean, agg, ctx).map_err(|e| format!("campo '{clean}': {e}"))?
        };
        self.program.root = Some(root);
        Ok(std::mem::take(&mut self.program))
    }

    fn constant(&mut self, v: DaxValue) -> Expr {
        let name = format!("__vbc{}", self.program.consts.len());
        self.program.consts.push((name.clone(), v));
        Expr::Ident(name)
    }

    /// The `FROM` of a fact table, after checking it can be mirrored in SQL.
    fn source(&mut self, table: &str) -> Result<(), String> {
        if self.sources.contains_key(table) {
            return Ok(());
        }
        let dims = match schema::classify(self.model, table) {
            Class::Fact(d) => d,
            Class::Dimension => {
                return Err(format!("agregação de coluna de dimensão ('{table}') não suportada no pushdown"))
            }
            Class::Complex(reason) => return Err(reason),
        };
        let duckdb = self
            .model
            .duckdb_table_name(table)
            .ok_or_else(|| format!("tabela '{table}' sem tabela DuckDB (dados de amostra?)"))?
            .to_string();
        self.check_types(table, &duckdb)?;
        for d in &dims {
            let duck = self
                .model
                .duckdb_table_name(&d.table)
                .ok_or_else(|| format!("tabela '{}' sem tabela DuckDB", d.table))?
                .to_string();
            self.check_types(&d.table, &duck)?;
            if !schema::key_is_unique(self.model, d) {
                return Err(format!("chave repetida em '{}[{}]'", d.table, d.pk));
            }
        }
        self.sources.insert(
            table.to_string(),
            FactSource { table: table.to_string(), duckdb, dims, used: Default::default() },
        );
        Ok(())
    }

    fn check_types(&self, table: &str, duckdb: &str) -> Result<(), String> {
        let physical = schema::physical_types(self.conn, duckdb)?;
        let tbl = self.model.get_table(table).ok_or_else(|| format!("tabela '{table}' não encontrada"))?;
        for (i, col) in tbl.columns.iter().enumerate() {
            // Calculated columns don't exist in DuckDB: SQL would fail and fall back.
            if let Some(p) = physical.get(&col.to_lowercase()) {
                if !schema::physical_matches(tbl.col_types[i], p) {
                    return Err(format!(
                        "coluna '{table}[{col}]' é {:?} no modelo mas {p} no DuckDB",
                        tbl.col_types[i]
                    ));
                }
            }
        }
        Ok(())
    }

    fn condition(&mut self, table: &str, ctx: &FilterContext) -> Result<String, String> {
        let key = (table.to_string(), signature(ctx));
        if let Some(c) = self.conditions.get(&key) {
            return Ok(c.clone());
        }
        let source = self.sources.get_mut(table).ok_or_else(|| "fonte não preparada".to_string())?;
        let cond = filters::condition(self.model, &self.dims, source, ctx)?;
        self.conditions.insert(key, cond.clone());
        Ok(cond)
    }

    /// Condition for `table` under `ctx`, preparing its source if needed.
    pub(super) fn fact_condition(&mut self, table: &str, ctx: &FilterContext) -> Result<String, String> {
        self.source(table)?;
        self.condition(table, ctx)
    }

    #[allow(clippy::too_many_arguments)]
    fn leaf(
        &mut self,
        table: &str,
        value: Option<String>,
        agg: Agg,
        out: Out,
        zero_is_blank: bool,
        ctx: &FilterContext,
    ) -> Result<Expr, String> {
        let cond = self.condition(table, ctx)?;
        let key = format!("{table}|{agg:?}|{out:?}|{zero_is_blank}|{value:?}|{cond}");
        let i = match self.leaf_index.get(&key) {
            Some(&i) => i,
            None => {
                self.leaves.push(Leaf { table: table.to_string(), value, cond, agg, zero_is_blank, out });
                self.leaf_index.insert(key, self.leaves.len() - 1);
                self.leaves.len() - 1
            }
        };
        self.program.leaves.insert(i);
        Ok(Expr::Ident(leaf_name(i)))
    }

    /// Tables SQL can't mirror (two-way / 1:1) but small enough for the engine
    /// to aggregate itself inside an otherwise SQL query.
    fn engine_table(&self, table: &str) -> bool {
        matches!(schema::classify(self.model, table), Class::Complex(_))
            && self.model.get_table(table).is_some_and(|t| t.rows.len() <= schema::SMALL_TABLE_ROWS)
    }

    /// Aggregation of one column (visual field or `SUM(T[c])` & co.).
    fn column_agg(
        &mut self,
        table: &str,
        column: &str,
        func: &str,
        plain: bool,
        ctx: &FilterContext,
    ) -> Result<Expr, String> {
        let key = schema::lname(self.model, table)?;
        self.source(&key)?;
        let source = self.sources.get_mut(&key).expect("prepared above");
        let (col, ct) = source.column(self.model, &key, column)?;
        let numeric = matches!(ct, ColumnType::Integer | ColumnType::Decimal | ColumnType::Currency);
        let cur = ct == ColumnType::Currency;
        let number = || {
            if cur {
                Ok(format!("CAST(ROUND(CAST({col} AS DOUBLE) * 10000.0) AS BIGINT)"))
            } else if numeric {
                Ok(col.clone())
            } else {
                Err(format!("{func} de coluna não numérica"))
            }
        };
        let (value, agg, out) = match func {
            "SUM" => (number()?, Agg::Sum(cur), Out::Smart),
            "AVERAGE" | "AVG" => (number()?, Agg::Avg(cur), Out::Smart),
            "MIN" | "MAX" => {
                let out = match (plain, ct) {
                    (true, _) => Out::Smart,
                    (_, ColumnType::Currency) => Out::Currency,
                    (_, ColumnType::Integer) => Out::Integer,
                    _ => Out::Decimal,
                };
                let agg = if func == "MIN" { Agg::Min(cur) } else { Agg::Max(cur) };
                (number()?, agg, out)
            }
            "COUNT" | "COUNTA" => (col.clone(), Agg::Count, Out::Smart),
            "DISTINCTCOUNT" => {
                // Same identity as `canonical_key()`: text trimmed and
                // lowercased ('' differs from BLANK), dates by day.
                let value = match ct {
                    ColumnType::Text => format!("LOWER(TRIM({col}))"),
                    ColumnType::Date => format!("CAST({col} AS DATE)"),
                    _ => keys::key_sql(&col, ct),
                };
                (value, Agg::Distinct, Out::Smart)
            }
            _ => return Err(format!("agregação '{func}' não suportada no pushdown")),
        };
        self.leaf(&key, Some(value), agg, out, plain && matches!(agg, Agg::Count | Agg::Distinct), ctx)
    }

    fn plain(&mut self, default_table: &str, field: &str, agg: &str, ctx: &FilterContext) -> Result<Expr, String> {
        let (table, column) = super::super::query_planner::resolve_table_and_col(self.model, default_table, field);
        let tbl = self.model.get_table(&table).ok_or_else(|| format!("tabela '{table}' não encontrada"))?;
        if tbl.get_col_idx(&column).is_none() {
            return Err(format!("coluna '{column}' não encontrada em '{table}'"));
        }
        let key = tbl.name.to_lowercase();
        if self.engine_table(&key) {
            self.per_context = true;
            let v = eval_field_opt(self.model, ctx, default_table, field, agg);
            return Ok(self.constant(v.map(DaxValue::Decimal).unwrap_or(DaxValue::Blank)));
        }
        // Same mapping as `eval_field_opt`: anything unknown sums.
        let func = match agg.to_uppercase().as_str() {
            "COUNT" => "COUNT",
            "DISTINCTCOUNT" => "DISTINCTCOUNT",
            "AVG" | "AVERAGE" => "AVERAGE",
            "MIN" => "MIN",
            "MAX" => "MAX",
            _ => "SUM",
        };
        self.column_agg(&key, &column, func, true, ctx)
    }

    fn measure(&mut self, name: &str, ctx: &FilterContext) -> Result<Expr, String> {
        if !self.model.calc_groups.is_empty() {
            return Err("modelo com grupos de cálculo".to_string());
        }
        let measure = self.model.get_measure(name).ok_or_else(|| format!("medida '{name}' não encontrada"))?;
        let lower = measure.name.to_lowercase();
        let memo_key = (lower.clone(), signature(ctx));
        if let Some(var) = self.memo.get(&memo_key) {
            return Ok(Expr::Ident(var.clone()));
        }
        if self.stack.contains(&lower) || self.stack.len() >= MAX_DEPTH {
            return Err(format!("dependência circular na medida '{name}'"));
        }
        let ast = match self.parsed.get(&lower) {
            Some(a) => a.clone(),
            None => {
                let a = parser::parse_dax(&measure.formula).map_err(|e| format!("erro de parse em '{name}': {e}"))?;
                self.parsed.insert(lower.clone(), a.clone());
                a
            }
        };
        self.stack.push(lower);
        let body = self.expr(&ast, ctx, &HashSet::new());
        self.stack.pop();
        let var = format!("__vbm{}", self.program.bindings.len());
        self.program.bindings.push((var.clone(), body?));
        self.memo.insert(memo_key, var.clone());
        Ok(Expr::Ident(var))
    }

    fn expr(&mut self, e: &Expr, ctx: &FilterContext, scope: &HashSet<String>) -> Result<Expr, String> {
        match e {
            Expr::Blank | Expr::Number(_) | Expr::Text(_) | Expr::Boolean(_) => Ok(e.clone()),
            Expr::Ident(n) if scope.contains(&n.to_lowercase()) || n.eq_ignore_ascii_case("BLANK") => Ok(e.clone()),
            Expr::BracketRef(n) if self.model.get_measure(n).is_some() => self.measure(n, ctx),
            Expr::Unary { op, expr } => {
                Ok(Expr::Unary { op: op.clone(), expr: Box::new(self.expr(expr, ctx, scope)?) })
            }
            Expr::Binary { op, left, right } => Ok(Expr::Binary {
                op: op.clone(),
                left: Box::new(self.expr(left, ctx, scope)?),
                right: Box::new(self.expr(right, ctx, scope)?),
            }),
            Expr::InList { expr, list } => Ok(Expr::InList {
                expr: Box::new(self.expr(expr, ctx, scope)?),
                list: list.iter().map(|i| self.expr(i, ctx, scope)).collect::<Result<_, _>>()?,
            }),
            Expr::VarBlock { bindings, body } => {
                let mut scope = scope.clone();
                let mut out = Vec::with_capacity(bindings.len());
                for (name, value) in bindings {
                    out.push((name.clone(), self.expr(value, ctx, &scope)?));
                    scope.insert(name.to_lowercase());
                }
                Ok(Expr::VarBlock { bindings: out, body: Box::new(self.expr(body, ctx, &scope)?) })
            }
            Expr::Call { name, args } => self.call(name, args, ctx, scope),
            _ => Err("referência não suportada fora de um iterador".to_string()),
        }
    }

    fn call(
        &mut self,
        name: &str,
        args: &[Expr],
        ctx: &FilterContext,
        scope: &HashSet<String>,
    ) -> Result<Expr, String> {
        let upper = name.trim().to_uppercase();
        if self.model.udfs.contains_key(&upper) {
            return Err(format!("função definida pelo usuário '{name}'"));
        }
        match upper.as_str() {
            "IF" | "IF.EAGER" | "SWITCH" | "DIVIDE" | "BLANK" | "ISBLANK" | "COALESCE" | "ABS" | "ROUND" | "INT"
            | "NOT" | "AND" | "OR" | "TRUE" | "FALSE" => Ok(Expr::Call {
                name: name.to_string(),
                args: args.iter().map(|a| self.expr(a, ctx, scope)).collect::<Result<_, _>>()?,
            }),
            "CALCULATE" => {
                let inner = args.first().ok_or_else(|| "CALCULATE sem expressão".to_string())?;
                let next = self.modified(ctx, &args[1..])?;
                self.expr(inner, &next, scope)
            }
            "SELECTEDVALUE" => self.selected_value(args, ctx),
            "SUM" | "AVERAGE" | "AVG" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "DISTINCTCOUNT" => {
                let [Expr::TableColRef { table, column }] = args else {
                    return Err(format!("{upper}: esperava Tabela[Coluna]"));
                };
                let key = schema::lname(self.model, table)?;
                if self.engine_table(&key) {
                    return self.engine_value(name, args, ctx);
                }
                self.column_agg(&key, column, &upper, false, ctx)
            }
            "COUNTROWS" => {
                let [Expr::Ident(table)] = args else {
                    return Err("COUNTROWS: esperava o nome de uma tabela".to_string());
                };
                let key = schema::lname(self.model, table)?;
                if self.engine_table(&key) {
                    return self.engine_value(name, args, ctx);
                }
                self.source(&key)?;
                self.leaf(&key, None, Agg::CountRows, Out::Smart, false, ctx)
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" => {
                let [Expr::Ident(table), body] = args else {
                    return Err(format!("{upper}: só sobre uma tabela do modelo"));
                };
                if scope.contains(&table.to_lowercase()) {
                    return Err(format!("{upper} sobre uma variável"));
                }
                let key = schema::lname(self.model, table)?;
                self.source(&key)?;
                let source = self.sources.get_mut(&key).expect("prepared above");
                let value = RowCompiler { model: self.model, source }.compile(body)?;
                // A dimension first read by the row expression changes no condition.
                let cur = value.kind == Kind::Cur;
                if matches!(value.kind, Kind::Text | Kind::Bool) {
                    return Err(format!("{upper} de expressão não numérica"));
                }
                let sql = if cur { value.sql.clone() } else { value.double() };
                let agg = match upper.as_str() {
                    "SUMX" => Agg::Sum(cur),
                    "AVERAGEX" => Agg::Avg(cur),
                    "MINX" => Agg::Min(cur),
                    "MAXX" => Agg::Max(cur),
                    _ => Agg::CountValues,
                };
                self.leaf(&key, Some(sql), agg, Out::Smart, false, ctx)
            }
            other => Err(format!("função '{other}' não suportada no pushdown")),
        }
    }

    fn engine_value(&mut self, name: &str, args: &[Expr], ctx: &FilterContext) -> Result<Expr, String> {
        self.per_context = true;
        let call = Expr::Call { name: name.to_string(), args: args.to_vec() };
        let v = evaluate_ast(&call, self.model, ctx, &[], &HashMap::new())?;
        Ok(self.constant(v))
    }

    /// Only for a disconnected table: nothing but its own filters can change it.
    fn selected_value(&mut self, args: &[Expr], ctx: &FilterContext) -> Result<Expr, String> {
        let Some(Expr::TableColRef { table, .. }) = args.first() else {
            return Err("SELECTEDVALUE requer Tabela[Coluna]".to_string());
        };
        let key = schema::lname(self.model, table)?;
        let related = self
            .model
            .relationships
            .iter()
            .any(|r| r.from_table.eq_ignore_ascii_case(&key) || r.to_table.eq_ignore_ascii_case(&key));
        if related || self.dims.get_table(&key).is_none() {
            return Err(format!("SELECTEDVALUE de tabela relacionada ('{table}')"));
        }
        if args.len() > 2
            || args
                .get(1)
                .is_some_and(|a| !matches!(a, Expr::Blank | Expr::Number(_) | Expr::Text(_) | Expr::Boolean(_)))
        {
            return Err("SELECTEDVALUE com alternativa não constante".to_string());
        }
        if self.axes.iter().any(|(t, _)| *t == key) {
            self.per_context = true;
        }
        let call = Expr::Call { name: "SELECTEDVALUE".to_string(), args: args.to_vec() };
        let v = evaluate_ast(&call, &self.dims, ctx, &[], &HashMap::new())?;
        Ok(self.constant(v))
    }

    /// Keys of the single column a predicate reads for which it holds: the
    /// engine evaluates it once per distinct value.
    fn predicate(&mut self, e: &Expr) -> Result<(String, String, HashSet<ValueKey>), String> {
        let cache_key = format!("{e:?}");
        if let Some(p) = self.predicates.get(&cache_key) {
            return Ok(p.clone());
        }
        let mut found = None;
        predicate_column(e, &mut found)?;
        let (table, column) = found.ok_or_else(|| "predicado sem coluna".to_string())?;
        let tbl = self.model.get_table(&table).ok_or_else(|| format!("tabela '{table}' não encontrada"))?;
        let cidx = tbl.get_col_idx(&column).ok_or_else(|| format!("coluna '{table}[{column}]' não encontrada"))?;
        let mut seen = HashSet::new();
        let mut allowed = HashSet::new();
        let no_vars = HashMap::new();
        let ctx = FilterContext::default();
        for row_idx in 0..tbl.rows.len() {
            let key = tbl.rows[row_idx][cidx].value_key();
            if seen.contains(&key) {
                continue;
            }
            let rc = RowContext { table: tbl, row_idx };
            if evaluate_ast(e, self.model, &ctx, &[rc], &no_vars)?.as_bool() {
                allowed.insert(key.clone());
                seen.insert(key);
            } else if !matches!(e, Expr::Binary { op: BinaryOp::StrictEq, .. }) {
                seen.insert(key);
            }
        }
        let out = (tbl.name.to_lowercase(), column, allowed);
        self.predicates.insert(cache_key, out.clone());
        Ok(out)
    }

    fn touches_axis(&mut self, table: &str, column: Option<&str>) {
        let t = table.to_lowercase();
        if self.axes.iter().any(|(at, ac)| *at == t && column.is_none_or(|c| c.eq_ignore_ascii_case(ac))) {
            self.per_context = true;
        }
    }

    /// The context `CALCULATE`'s filter arguments produce, in argument order.
    fn modified(&mut self, outer: &FilterContext, modifiers: &[Expr]) -> Result<FilterContext, String> {
        let mut next = outer.clone();
        for m in modifiers {
            if let Expr::Call { name, args } = m {
                let upper = name.trim().to_uppercase();
                if upper == "REMOVEFILTERS" || upper == "ALL" {
                    if args.is_empty() {
                        next.filters.clear();
                        next.tuple_filters.clear();
                        self.per_context |= !self.axes.is_empty();
                    }
                    for arg in args {
                        match arg {
                            Expr::Ident(t) => {
                                self.touches_axis(t, None);
                                next.clear_table(t);
                            }
                            Expr::TableColRef { table, column } => {
                                self.touches_axis(table, Some(column));
                                next.clear_column(table, column);
                            }
                            _ => return Err(format!("argumento não suportado em {upper}")),
                        }
                    }
                    continue;
                }
                if upper == "KEEPFILTERS" {
                    let [inner] = args.as_slice() else {
                        return Err("KEEPFILTERS espera um argumento".to_string());
                    };
                    let (t, c, mut allowed) = self.predicate(inner)?;
                    if let Some(existing) = outer.filters.get(&t).and_then(|cols| cols.get(&c)) {
                        allowed.retain(|k| existing.contains(k));
                    }
                    next.set_column_filter(&t, &c, allowed);
                    continue;
                }
                if is_time_modifier(&upper) {
                    let Some(Expr::TableColRef { table, .. }) = args.first() else {
                        return Err(format!("{upper} requer Tabela[Coluna]"));
                    };
                    if self.dims.get_table(table).is_none() {
                        return Err(format!("{upper} sobre coluna da própria tabela fato"));
                    }
                    self.per_context = true;
                    next = calculate_context(&self.dims, outer, next, m)?;
                    continue;
                }
            }
            let (t, c, allowed) = self.predicate(m)?;
            self.touches_axis(&t, Some(&c));
            next.set_column_filter(&t, &c, allowed);
        }
        Ok(next)
    }
}
