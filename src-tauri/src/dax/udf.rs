//! v0.13 Frente B: DAX user-defined functions (`DEFINE FUNCTION` / TMDL
//! `function 'Nome' = (...) => ...`), parsed from the UDF library
//! (`udfManager.ts` -> sync payload / TMDL `functions.tmdl`) and callable
//! from measures, calculated columns and the DAX Query View.
//!
//! Syntax reference (cited per contract, `docs/V013.md` Frente B):
//! - Microsoft Learn, "Use DAX user-defined functions"
//!   <https://learn.microsoft.com/en-us/dax/best-practices/dax-user-defined-functions>
//! - Microsoft Learn, "FUNCTION keyword (DAX)"
//!   <https://learn.microsoft.com/en-us/dax/function-statement-dax>
//!
//! Grammar (both sources agree):
//! `FUNCTION <Name> = ( [<Param> [: [<Type>] [<Subtype>] [<Mode>]] [= <Default>], ...] ) => <Body>`
//! - Type: `ANYVAL` (default), `SCALAR`, `TABLE`, `ANYREF`, `CALENDARREF`,
//!   `COLUMNREF`, `MEASUREREF`, `TABLEREF`. `ANYVAL` is abstract for
//!   scalar-or-table; the four `*REF` types are abstract-reference types.
//! - Subtype: only for `SCALAR` (`BOOLEAN`, `DATETIME`, `DECIMAL`,
//!   `DOUBLE`, `INT64`, `NUMERIC`, `STRING`, `VARIANT`). Parsed but not
//!   enforced at runtime (DaxValue is dynamically typed already) —
//!   conservative choice: a subtype mismatch is not a parse/runtime error.
//! - Mode: `VAL` (eager, evaluated once in the caller's context, like a
//!   `VAR`) or `EXPR` (lazy, substituted unevaluated into the body — a
//!   macro — so it can see context changes made *inside* the body, e.g. by
//!   `CALCULATE`). Default mode per the official table: unspecified /
//!   `ANYVAL` / `SCALAR` / `TABLE` -> `VAL`; the four `*REF` types -> always
//!   `EXPR` (`VAL` is documented as "not allowed" for them).
//!
//! Known, documented simplifications (conservative choices where the
//! public docs don't fully pin down engine-internal behavior; see
//! `docs/V013.md` report for the merge-risk writeup):
//! - `TABLE VAL` is NOT materialized eagerly before the call; it is
//!   substituted the same way as `TABLE EXPR` (unevaluated AST). A true
//!   eager table snapshot would need a new `Expr` variant threaded through
//!   every table-consuming function, which the corpus does not require
//!   (its one table-parameter case only exercises passing a table, not the
//!   VAL/EXPR split at the table level — that split IS exercised for
//!   `SCALAR` parameters, where it matters and is implemented for real).
//! - The four `*REF` types (`ANYREF`/`CALENDARREF`/`COLUMNREF`/`MEASUREREF`/
//!   `TABLEREF`) are parsed (so a signature using them is accepted) but
//!   evaluated as plain `EXPR` substitution, with no special metadata
//!   resolution (e.g. `COLUMNREF` doesn't validate that the argument is
//!   literally a column reference). Out of scope for this round.
//! - Parameter shadowing (an inner `VAR` or nested UDF call reusing a
//!   parameter's name) is not specially protected against; substitution is
//!   a straightforward recursive AST walk. Not hit by the corpus.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::dax::ast::Expr;
use crate::dax::evaluator::{evaluate_ast, RowContext};
use crate::dax::parser::parse_dax;
use crate::dax::{DaxModel, DaxValue, FilterContext};

/// Function names reserved by the native engine (`evaluator::eval_call`'s
/// match arms + `functions::try_eval_scalar_fn`'s table). A UDF whose name
/// collides (case-insensitively) is rejected at parse time ("colisão com
/// função nativa recusada", per contract). Kept as an explicit list (not
/// derived from the match arms themselves) because Rust can't enumerate a
/// `match`'s string patterns at compile time; this list must be extended
/// whenever a new native function name is added to `eval_call`.
const NATIVE_FUNCTION_NAMES: &[&str] = &[
    "BLANK", "TRUE", "FALSE", "ISBLANK", "NOT", "AND", "OR", "IF", "IF.EAGER", "SWITCH",
    "DIVIDE", "COALESCE", "IFERROR", "ISERROR", "ABS", "ROUND", "ROUNDUP", "ROUNDDOWN", "TRUNC",
    "INT", "SQRT", "POWER", "MOD", "EXP", "LN", "LOG", "LOG10", "SIGN",
    "TOTALYTD", "TOTALMTD", "TOTALQTD",
    "OPENINGBALANCEMONTH", "CLOSINGBALANCEMONTH", "OPENINGBALANCEQUARTER", "CLOSINGBALANCEQUARTER",
    "OPENINGBALANCEYEAR", "CLOSINGBALANCEYEAR",
    "FIRSTDATE", "LASTDATE", "STARTOFMONTH", "ENDOFMONTH", "STARTOFQUARTER", "ENDOFQUARTER",
    "STARTOFYEAR", "ENDOFYEAR", "DATESYTD", "DATESMTD", "DATESQTD", "SAMEPERIODLASTYEAR",
    "PARALLELPERIOD", "DATEADD", "DATESBETWEEN", "DATESINPERIOD",
    "RANKX", "RANK", "ROWNUMBER",
    "SUM", "SUMX", "AVERAGE", "AVERAGEX", "AVERAGEA", "MIN", "MINX", "MINA", "MAX", "MAXX", "MAXA",
    "COUNT", "COUNTX", "COUNTA", "COUNTBLANK", "DISTINCTCOUNT", "DISTINCTCOUNTNOBLANK",
    "MEDIAN", "STDEV.S", "STDEV.P", "VAR.S", "VAR.P", "PRODUCT", "PRODUCTX", "GEOMEAN",
    "PERCENTILE.INC", "PERCENTILE.EXC", "COUNTROWS", "ISEMPTY",
    "CALCULATE", "CALCULATETABLE", "FILTER", "ALL", "ALLEXCEPT", "ALLSELECTED", "ALLNOBLANKROW",
    "VALUES", "DISTINCT", "RELATED", "RELATEDTABLE", "USERELATIONSHIP", "KEEPFILTERS",
    "REMOVEFILTERS", "CROSSFILTER", "TREATAS", "SUMMARIZE", "SUMMARIZECOLUMNS", "ADDCOLUMNS",
    "SELECTCOLUMNS", "GENERATE", "GENERATEALL", "UNION", "INTERSECT", "EXCEPT", "TOPN",
    "CALENDAR", "CALENDARAUTO", "EARLIER", "EARLIEST", "UPPER", "LOWER", "LEN", "CONCATENATE",
    "CONCATENATEX", "LEFT", "RIGHT", "MID", "TRIM", "SUBSTITUTE", "REPLACE", "FIND", "SEARCH",
    "YEAR", "MONTH", "DAY", "HOUR", "MINUTE", "SECOND", "WEEKDAY", "WEEKNUM", "DATE", "DATEVALUE",
    "TIME", "NOW", "TODAY", "EOMONTH", "EDATE", "DATEDIFF", "YEARFRAC",
    "HASONEVALUE", "HASONEFILTER", "ISFILTERED", "ISCROSSFILTERED", "ISINSCOPE", "ISATLEVEL",
    "ISSUBTOTAL", "FIRSTNONBLANK", "LASTNONBLANK", "XNPV", "XIRR", "USERPRINCIPALNAME",
    "USERNAME", "SELECTEDMEASURE", "SELECTEDMEASUREFORMATSTRING", "ISSELECTEDMEASURE",
    "SELECTEDVALUE", "NAMEOF", "CONTAINS", "LOOKUPVALUE", "VAR", "RETURN", "EVALUATE", "DEFINE",
    "MEASURE", "FUNCTION", "ORDER", "BY", "START", "AT",
];

pub fn is_native_function_name(name: &str) -> bool {
    let up = name.trim().to_uppercase();
    NATIVE_FUNCTION_NAMES.iter().any(|n| *n == up)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UdfParamType {
    AnyVal,
    Scalar,
    Table,
    AnyRef,
    CalendarRef,
    ColumnRef,
    MeasureRef,
    TableRef,
}

impl UdfParamType {
    fn from_keyword(s: &str) -> Option<Self> {
        match s.to_uppercase().as_str() {
            "ANYVAL" => Some(Self::AnyVal),
            "SCALAR" => Some(Self::Scalar),
            "TABLE" => Some(Self::Table),
            "ANYREF" => Some(Self::AnyRef),
            "CALENDARREF" => Some(Self::CalendarRef),
            "COLUMNREF" => Some(Self::ColumnRef),
            "MEASUREREF" => Some(Self::MeasureRef),
            "TABLEREF" => Some(Self::TableRef),
            _ => None,
        }
    }

    fn is_ref_type(&self) -> bool {
        matches!(
            self,
            Self::AnyRef | Self::CalendarRef | Self::ColumnRef | Self::MeasureRef | Self::TableRef
        )
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            Self::AnyVal => "ANYVAL",
            Self::Scalar => "SCALAR",
            Self::Table => "TABLE",
            Self::AnyRef => "ANYREF",
            Self::CalendarRef => "CALENDARREF",
            Self::ColumnRef => "COLUMNREF",
            Self::MeasureRef => "MEASUREREF",
            Self::TableRef => "TABLEREF",
        }
    }
}

const SCALAR_SUBTYPES: &[&str] = &[
    "BOOLEAN", "DATETIME", "DECIMAL", "DOUBLE", "INT64", "NUMERIC", "STRING", "VARIANT",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UdfParamMode {
    Val,
    Expr,
}

#[derive(Debug, Clone)]
pub struct UdfParam {
    pub name: String,
    pub param_type: UdfParamType,
    pub subtype: Option<String>,
    pub mode: UdfParamMode,
    pub default_expr: Option<Expr>,
}

#[derive(Debug, Clone)]
pub struct UdfDef {
    pub name: String,
    pub params: Vec<UdfParam>,
    pub body_src: String,
    pub body: Expr,
}

impl UdfDef {
    /// Rebuilds a signature string for display (autocomplete, UI badge,
    /// TMDL round-trip), e.g. `(x: SCALAR VAL, t: TABLE)`.
    pub fn signature(&self) -> String {
        let params = self
            .params
            .iter()
            .map(|p| {
                let mut s = format!("{}: {}", p.name, p.param_type.keyword());
                if let Some(st) = &p.subtype {
                    s.push(' ');
                    s.push_str(st);
                }
                s.push(' ');
                s.push_str(match p.mode {
                    UdfParamMode::Val => "VAL",
                    UdfParamMode::Expr => "EXPR",
                });
                s
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("({})", params)
    }
}

/// Splits `s` on top-level commas (ignoring commas inside `()`/`[]`/`{}`,
/// so a default expression like `MAX(1, 2)` isn't split in the middle).
fn split_top_level(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                current.push(c);
            }
            c if c == sep && depth == 0 => {
                parts.push(current.clone());
                current.clear();
            }
            c => current.push(c),
        }
    }
    if !current.trim().is_empty() || !parts.is_empty() {
        parts.push(current);
    }
    parts
}

/// Finds the index of the first top-level `=` (default-expression
/// separator), skipping `==` (strict equality, valid inside a default
/// expression) and respecting bracket depth.
fn find_default_separator(s: &str) -> Option<usize> {
    let chars: Vec<char> = s.chars().collect();
    let mut depth = 0i32;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                if chars.get(i + 1) == Some(&'=') {
                    i += 2;
                    continue;
                }
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Parses one parameter declaration:
/// `name [: [Type] [Subtype] [Mode]] [= default]`.
fn parse_one_param(raw: &str) -> Result<UdfParam, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Parâmetro vazio na assinatura da UDF.".to_string());
    }
    let (before_default, default_src) = match find_default_separator(raw) {
        Some(idx) => (raw[..idx].to_string(), Some(raw[idx + 1..].trim().to_string())),
        None => (raw.to_string(), None),
    };
    let (name_part, type_part) = match before_default.find(':') {
        Some(idx) => (before_default[..idx].to_string(), Some(before_default[idx + 1..].to_string())),
        None => (before_default.clone(), None),
    };
    let name = name_part.trim().to_string();
    if name.is_empty() {
        return Err("Parâmetro sem nome na assinatura da UDF.".to_string());
    }
    if !name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
        || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
    {
        return Err(format!("Nome de parâmetro inválido: '{}'.", name));
    }
    if name.eq_ignore_ascii_case("measure") {
        return Err("'measure' é uma palavra reservada e não pode nomear um parâmetro.".to_string());
    }

    let mut param_type = UdfParamType::AnyVal;
    let mut subtype: Option<String> = None;
    let mut mode: Option<UdfParamMode> = None;

    if let Some(spec) = type_part {
        let tokens: Vec<&str> = spec.split_whitespace().collect();
        let mut idx = 0;
        if let Some(tok) = tokens.first() {
            if let Some(t) = UdfParamType::from_keyword(tok) {
                param_type = t;
                idx = 1;
            }
        }
        if idx < tokens.len() {
            let tok_up = tokens[idx].to_uppercase();
            if param_type == UdfParamType::Scalar && SCALAR_SUBTYPES.contains(&tok_up.as_str()) {
                subtype = Some(tok_up);
                idx += 1;
            }
        }
        if idx < tokens.len() {
            match tokens[idx].to_uppercase().as_str() {
                "VAL" => {
                    mode = Some(UdfParamMode::Val);
                    idx += 1;
                }
                "EXPR" => {
                    mode = Some(UdfParamMode::Expr);
                    idx += 1;
                }
                other => {
                    return Err(format!(
                        "Modo de parâmetro desconhecido '{}' em '{}' (esperado VAL ou EXPR).",
                        other, name
                    ));
                }
            }
        }
        if idx < tokens.len() {
            return Err(format!(
                "Tokens inesperados na declaração do parâmetro '{}': '{}'.",
                name,
                tokens[idx..].join(" ")
            ));
        }
    }

    let resolved_mode = match mode {
        Some(m) => {
            if m == UdfParamMode::Val && param_type.is_ref_type() {
                return Err(format!(
                    "Parâmetro '{}': modo VAL não é permitido para o tipo {} (apenas EXPR).",
                    name,
                    param_type.keyword()
                ));
            }
            m
        }
        None => {
            if param_type.is_ref_type() {
                UdfParamMode::Expr
            } else {
                UdfParamMode::Val
            }
        }
    };

    let default_expr = match default_src {
        Some(src) if !src.is_empty() => Some(parse_dax(&src).map_err(|e| {
            format!("Expressão padrão inválida para o parâmetro '{}': {}", name, e)
        })?),
        _ => None,
    };

    Ok(UdfParam {
        name,
        param_type,
        subtype,
        mode: resolved_mode,
        default_expr,
    })
}

/// Parses the full parameter list text (without the surrounding
/// parentheses), e.g. `"x: SCALAR VAL, y: TABLE"` or legacy bare names
/// `"receita, custo"` (kept working: bare name = `ANYVAL VAL`, same as the
/// pre-v0.13 UDF library UI).
pub fn parse_param_list(params_src: &str) -> Result<Vec<UdfParam>, String> {
    let trimmed = params_src.trim().trim_start_matches('(').trim_end_matches(')');
    if trimmed.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut params = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in split_top_level(trimmed, ',') {
        if raw.trim().is_empty() {
            continue;
        }
        let p = parse_one_param(&raw)?;
        let key = p.name.to_lowercase();
        if !seen.insert(key) {
            return Err(format!("Parâmetro repetido na assinatura: '{}'.", p.name));
        }
        params.push(p);
    }
    Ok(params)
}

/// Parses a full UDF declaration (name + raw params text + raw body DAX),
/// rejecting a name that collides with a native function (case-insensitive).
pub fn parse_udf_definition(name: &str, params_src: &str, body_src: &str) -> Result<UdfDef, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Nome da UDF é obrigatório.".to_string());
    }
    if !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return Err(format!(
            "Nome de UDF inválido: '{}' (use letras, números, '_' ou '.' para namespacing).",
            name
        ));
    }
    if is_native_function_name(name) {
        return Err(format!(
            "'{}' colide com uma função nativa do DAX e não pode ser usado como nome de UDF.",
            name
        ));
    }
    let params = parse_param_list(params_src)?;
    let body_src_trim = body_src.trim();
    if body_src_trim.is_empty() {
        return Err("Corpo da UDF é obrigatório.".to_string());
    }
    let body = parse_dax(body_src_trim)
        .map_err(|e| format!("Erro de sintaxe no corpo da UDF '{}': {}", name, e))?;
    Ok(UdfDef {
        name: name.to_string(),
        params,
        body_src: body_src_trim.to_string(),
        body,
    })
}

/// Recursive AST walk substituting every occurrence of the identifier
/// `name` (case-insensitive, matching DAX's own identifier rules) with
/// `repl`. Used both for `EXPR`-mode params (macro-style, unevaluated) and
/// to splice a `VAL`-mode binding's *expression* into a `VarBlock`.
fn substitute_ident(expr: &Expr, name: &str, repl: &Expr) -> Expr {
    match expr {
        Expr::Ident(id) if id.eq_ignore_ascii_case(name) => repl.clone(),
        Expr::Unary { op, expr: inner } => Expr::Unary {
            op: op.clone(),
            expr: Box::new(substitute_ident(inner, name, repl)),
        },
        Expr::Binary { op, left, right } => Expr::Binary {
            op: op.clone(),
            left: Box::new(substitute_ident(left, name, repl)),
            right: Box::new(substitute_ident(right, name, repl)),
        },
        Expr::InList { expr: inner, list } => Expr::InList {
            expr: Box::new(substitute_ident(inner, name, repl)),
            list: list.iter().map(|e| substitute_ident(e, name, repl)).collect(),
        },
        Expr::Call { name: fname, args } => Expr::Call {
            name: fname.clone(),
            args: args.iter().map(|a| substitute_ident(a, name, repl)).collect(),
        },
        Expr::VarBlock { bindings, body } => Expr::VarBlock {
            bindings: bindings
                .iter()
                .map(|(n, e)| (n.clone(), substitute_ident(e, name, repl)))
                .collect(),
            body: Box::new(substitute_ident(body, name, repl)),
        },
        other => other.clone(),
    }
}

thread_local! {
    /// Names (uppercased) of UDFs currently being evaluated on this thread,
    /// innermost last. Used to reject recursion (direct or indirect) with a
    /// clear error instead of a stack overflow — DAX UDFs have no `LOOP`/
    /// fixed-point construct, so any self-reference is a user mistake.
    static UDF_CALL_STACK: RefCell<Vec<String>> = RefCell::new(Vec::new());
}

struct UdfStackGuard;
impl Drop for UdfStackGuard {
    fn drop(&mut self) {
        UDF_CALL_STACK.with(|s| {
            s.borrow_mut().pop();
        });
    }
}

/// Evaluates a call to the user-defined function `def` with raw (unevaluated)
/// argument expressions `args`, in the caller's current context
/// (`ctx`/`row_stack`/`vars`).
///
/// Binding strategy (see module docs for the VAL/EXPR semantics and the
/// `source` cited above):
/// - `EXPR`-mode params (and, conservatively, `TABLE`-mode params
///   regardless of VAL/EXPR): the raw caller-supplied AST is substituted
///   directly into every occurrence of the parameter name in the body —
///   a macro expansion, so it is evaluated lazily, wherever and whenever
///   the body actually uses it (sees context changes made inside the body).
/// - `VAL`-mode scalar params: wrapped as a `VAR <param> = <arg> RETURN
///   <body-with-EXPR-substitutions>`, which the existing `VarBlock`
///   evaluator evaluates *before* entering the body, in the exact
///   ctx/row_stack/vars the call site had — i.e. eagerly, in the caller's
///   context, exactly like a real `VAR`.
pub fn call_udf(
    def: &UdfDef,
    args: &[Expr],
    model: &DaxModel,
    ctx: &FilterContext,
    row_stack: &[RowContext<'_>],
    vars: &HashMap<String, DaxValue>,
) -> Result<DaxValue, String> {
    let key = def.name.to_uppercase();
    let recursing = UDF_CALL_STACK.with(|s| s.borrow().iter().any(|n| *n == key));
    if recursing {
        return Err(format!(
            "Recursão não suportada em UDFs: '{}' chama a si mesma (direta ou indiretamente).",
            def.name
        ));
    }
    if args.len() > def.params.len() {
        return Err(format!(
            "UDF '{}' espera no máximo {} argumento(s), recebeu {}.",
            def.name,
            def.params.len(),
            args.len()
        ));
    }

    UDF_CALL_STACK.with(|s| s.borrow_mut().push(key));
    let _guard = UdfStackGuard;

    let mut body = def.body.clone();
    let mut val_bindings: Vec<(String, Expr)> = Vec::new();

    for (idx, param) in def.params.iter().enumerate() {
        let arg_expr: Expr = match args.get(idx) {
            Some(a) => a.clone(),
            None => match &param.default_expr {
                Some(d) => d.clone(),
                None => {
                    return Err(format!(
                        "UDF '{}': faltou o argumento obrigatório '{}'.",
                        def.name, param.name
                    ));
                }
            },
        };
        match param.mode {
            UdfParamMode::Expr => {
                body = substitute_ident(&body, &param.name, &arg_expr);
            }
            UdfParamMode::Val if param.param_type == UdfParamType::Table => {
                // Conservative choice documented at module level: TABLE VAL
                // is treated like TABLE EXPR (no eager table snapshot yet).
                body = substitute_ident(&body, &param.name, &arg_expr);
            }
            UdfParamMode::Val => {
                val_bindings.push((param.name.clone(), arg_expr));
            }
        }
    }

    if !val_bindings.is_empty() {
        body = Expr::VarBlock { bindings: val_bindings, body: Box::new(body) };
    }

    evaluate_ast(&body, model, ctx, row_stack, vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_native_name() {
        let err = parse_udf_definition("SUM", "(x)", "x").unwrap_err();
        assert!(err.contains("colide"), "{}", err);
    }

    #[test]
    fn parses_bare_params_as_anyval_val() {
        let def = parse_udf_definition("Dobro", "x", "x * 2").unwrap();
        assert_eq!(def.params.len(), 1);
        assert_eq!(def.params[0].param_type, UdfParamType::AnyVal);
        assert_eq!(def.params[0].mode, UdfParamMode::Val);
    }

    #[test]
    fn parses_typed_params_with_mode() {
        let def = parse_udf_definition(
            "Margem",
            "receita: SCALAR VAL, custo: SCALAR EXPR",
            "DIVIDE(receita - custo, receita)",
        )
        .unwrap();
        assert_eq!(def.params[0].param_type, UdfParamType::Scalar);
        assert_eq!(def.params[0].mode, UdfParamMode::Val);
        assert_eq!(def.params[1].mode, UdfParamMode::Expr);
    }

    #[test]
    fn ref_type_rejects_explicit_val() {
        let err = parse_udf_definition("F", "c: COLUMNREF VAL", "1").unwrap_err();
        assert!(err.contains("não é permitido"), "{}", err);
    }

    #[test]
    fn ref_type_defaults_to_expr() {
        let def = parse_udf_definition("F", "c: COLUMNREF", "1").unwrap();
        assert_eq!(def.params[0].mode, UdfParamMode::Expr);
    }

    #[test]
    fn rejects_duplicate_param_names() {
        let err = parse_udf_definition("F", "x, x", "x").unwrap_err();
        assert!(err.contains("repetido"), "{}", err);
    }

    #[test]
    fn signature_round_trips_text() {
        let def = parse_udf_definition("F", "x: SCALAR VAL, t: TABLE", "1").unwrap();
        assert_eq!(def.signature(), "(x: SCALAR VAL, t: TABLE VAL)");
    }
}
