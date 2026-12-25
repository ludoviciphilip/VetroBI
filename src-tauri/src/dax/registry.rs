// SPDX-License-Identifier: 0BSD
//! The single list of DAX functions the engine executes. The evaluator refuses
//! anything that is not here (so a name can never be half-dispatched), checks
//! the argument count from it (so no function indexes past its arguments), and
//! the UI catalog (`src/data/daxEngineFunctions.json`) is generated from it.

/// Usable where a scalar value is expected.
pub const SCALAR: u8 = 1;
/// Returns a table.
pub const TABLE: u8 = 2;
/// Filter modifier/argument of CALCULATE.
pub const MODIFIER: u8 = 4;
/// Clause that only exists inside another function (ORDERBY, ROLLUPGROUP...).
pub const CLAUSE: u8 = 8;
/// Visual calculation (`dax::visual_calcs`).
pub const VISUAL: u8 = 16;

/// Unbounded maximum argument count.
pub const N: usize = usize::MAX;

#[derive(Debug, Clone, Copy)]
pub struct Function {
    pub name: &'static str,
    pub kind: u8,
    pub min_args: usize,
    pub max_args: usize,
    /// `Some` when only part of the official function is supported.
    pub limitation: Option<&'static str>,
}

const fn f(name: &'static str, kind: u8, min_args: usize, max_args: usize) -> Function {
    Function { name, kind, min_args, max_args, limitation: None }
}

const fn partial(name: &'static str, kind: u8, min_args: usize, max_args: usize, limitation: &'static str) -> Function {
    Function { name, kind, min_args, max_args, limitation: Some(limitation) }
}

const S: u8 = SCALAR;
const T: u8 = TABLE;
const M: u8 = MODIFIER;
const C: u8 = CLAUSE;
const V: u8 = VISUAL;

pub const FUNCTIONS: &[Function] = &[
    // Logical
    f("AND", S, 2, 2),
    f("BLANK", S, 0, 0),
    f("COALESCE", S, 1, N),
    f("FALSE", S, 0, 0),
    f("IF", S, 2, 3),
    f("IF.EAGER", S, 2, 3),
    f("IFERROR", S, 2, 2),
    f("NOT", S, 1, 1),
    f("OR", S, 2, 2),
    f("SWITCH", S, 3, N),
    f("TRUE", S, 0, 0),
    f("BITAND", S, 2, 2),
    f("BITLSHIFT", S, 2, 2),
    f("BITOR", S, 2, 2),
    f("BITRSHIFT", S, 2, 2),
    f("BITXOR", S, 2, 2),
    // Information
    f("CONTAINSROW", S, 2, 2),
    f("CONTAINSSTRING", S, 2, 2),
    f("CONTAINSSTRINGEXACT", S, 2, 2),
    f("HASONEFILTER", S, 1, 1),
    f("HASONEVALUE", S, 1, 1),
    f("ISATLEVEL", S, 1, 1),
    f("ISBLANK", S, 1, 1),
    f("ISBOOLEAN", S, 1, 1),
    f("ISCROSSFILTERED", S, 1, 1),
    f("ISCURRENCY", S, 1, 1),
    f("ISDATETIME", S, 1, 1),
    f("ISDOUBLE", S, 1, 1),
    f("ISEMPTY", S, 1, 1),
    f("ISERROR", S, 1, 1),
    f("ISEVEN", S, 1, 1),
    f("ISFILTERED", S, 1, 1),
    f("ISINSCOPE", S, 1, 1),
    f("ISINT64", S, 1, 1),
    f("ISLOGICAL", S, 1, 1),
    f("ISNONTEXT", S, 1, 1),
    f("ISNUMBER", S, 1, 1),
    f("ISNUMERIC", S, 1, 1),
    f("ISODD", S, 1, 1),
    f("ISSELECTEDMEASURE", S, 1, N),
    f("ISSTRING", S, 1, 1),
    f("ISSUBTOTAL", S, 1, 1),
    f("ISTEXT", S, 1, 1),
    f("NAMEOF", S, 1, 1),
    f("SELECTEDMEASURE", S, 0, 0),
    f("SELECTEDMEASUREFORMATSTRING", S, 0, 0),
    f("SELECTEDMEASURENAME", S, 0, 0),
    f("SELECTEDVALUE", S, 1, 2),
    f("USERNAME", S, 0, 0),
    f("USERPRINCIPALNAME", S, 0, 0),
    // Aggregation
    f("AVERAGE", S, 1, 1),
    f("AVERAGEA", S, 1, 1),
    f("AVERAGEX", S, 2, 2),
    f("CONCATENATEX", S, 2, N),
    f("COUNT", S, 1, 1),
    f("COUNTA", S, 1, 1),
    f("COUNTAX", S, 2, 2),
    f("COUNTBLANK", S, 1, 1),
    f("COUNTROWS", S, 0, 1),
    f("COUNTX", S, 2, 2),
    f("DISTINCTCOUNT", S, 1, 1),
    f("DISTINCTCOUNTNOBLANK", S, 1, 1),
    f("GEOMEAN", S, 1, 1),
    f("GEOMEANX", S, 2, 2),
    f("MAX", S, 1, 2),
    f("MAXA", S, 1, 1),
    f("MAXX", S, 2, 2),
    f("MEDIAN", S, 1, 1),
    f("MEDIANX", S, 2, 2),
    f("MIN", S, 1, 2),
    f("MINA", S, 1, 1),
    f("MINX", S, 2, 2),
    f("PERCENTILE.EXC", S, 2, 2),
    f("PERCENTILE.INC", S, 2, 2),
    f("PERCENTILEX.EXC", S, 3, 3),
    f("PERCENTILEX.INC", S, 3, 3),
    f("PRODUCT", S, 1, 1),
    f("PRODUCTX", S, 2, 2),
    f("STDEV.P", S, 1, 1),
    f("STDEV.S", S, 1, 1),
    f("STDEVX.P", S, 2, 2),
    f("STDEVX.S", S, 2, 2),
    f("SUM", S, 1, 1),
    f("SUMX", S, 2, 2),
    f("VAR.P", S, 1, 1),
    f("VAR.S", S, 1, 1),
    f("VARX.P", S, 2, 2),
    f("VARX.S", S, 2, 2),
    // Filter / context
    f("CALCULATE", S, 1, N),
    f("CALCULATETABLE", T, 1, N),
    f("EARLIER", S, 1, 2),
    f("EARLIEST", S, 1, 1),
    f("FILTER", T, 2, 2),
    f("LOOKUPVALUE", S, 3, N),
    f("ALL", T | M, 0, N),
    f("ALLEXCEPT", M, 2, N),
    f("ALLSELECTED", T | M, 0, N),
    f("KEEPFILTERS", M, 1, 1),
    f("REMOVEFILTERS", M, 0, N),
    f("USERELATIONSHIP", M, 2, 2),
    f("CROSSFILTER", M, 3, 3),
    // Relationship
    f("RELATED", S, 1, 1),
    f("RELATEDTABLE", T, 1, 1),
    f("TREATAS", M, 2, N),
    // Table manipulation
    f("ADDCOLUMNS", T, 1, N),
    f("CALENDAR", T, 2, 2),
    f("CALENDARAUTO", T, 0, 1),
    f("CROSSJOIN", T, 2, N),
    f("DISTINCT", T, 1, N),
    f("EXCEPT", T, 2, 2),
    f("GENERATESERIES", T, 2, 3),
    f("INTERSECT", T, 2, 2),
    f("SELECTCOLUMNS", T, 1, N),
    f("SUMMARIZE", T, 1, N),
    f("SUMMARIZECOLUMNS", T, 0, N),
    f("TOPN", T, 2, N),
    f("UNION", T, 2, N),
    f("VALUES", T, 1, N),
    // Time intelligence
    f("CLOSINGBALANCEMONTH", S, 2, 3),
    f("CLOSINGBALANCEQUARTER", S, 2, 3),
    f("CLOSINGBALANCEYEAR", S, 2, 3),
    f("OPENINGBALANCEMONTH", S, 2, 3),
    f("OPENINGBALANCEQUARTER", S, 2, 3),
    f("OPENINGBALANCEYEAR", S, 2, 3),
    f("TOTALMTD", S, 2, 3),
    f("TOTALQTD", S, 2, 3),
    f("TOTALYTD", S, 2, 4),
    f("DATEADD", T | M, 3, 3),
    f("DATESBETWEEN", T | M, 3, 3),
    f("DATESINPERIOD", T | M, 4, 4),
    f("DATESMTD", T | M, 1, 1),
    f("DATESQTD", T | M, 1, 1),
    f("DATESYTD", T | M, 1, 2),
    f("ENDOFMONTH", S | T | M, 1, 1),
    f("ENDOFQUARTER", S | T | M, 1, 1),
    f("ENDOFYEAR", S | T | M, 1, 1),
    f("FIRSTDATE", S | T | M, 1, 1),
    f("LASTDATE", S | T | M, 1, 1),
    f("STARTOFMONTH", S | T | M, 1, 1),
    f("STARTOFQUARTER", S | T | M, 1, 1),
    f("STARTOFYEAR", S | T | M, 1, 1),
    f("FIRSTNONBLANK", S | M, 2, 2),
    f("LASTNONBLANK", S | M, 2, 2),
    f("NEXTDAY", T | M, 1, 1),
    f("NEXTMONTH", T | M, 1, 1),
    f("NEXTQUARTER", T | M, 1, 1),
    f("NEXTYEAR", T | M, 1, 1),
    f("PARALLELPERIOD", T | M, 3, 3),
    f("PREVIOUSDAY", T | M, 1, 1),
    f("PREVIOUSMONTH", T | M, 1, 1),
    f("PREVIOUSQUARTER", T | M, 1, 1),
    f("PREVIOUSYEAR", T | M, 1, 1),
    f("SAMEPERIODLASTYEAR", T | M, 1, 1),
    // Window and ranking
    f("INDEX", T, 1, N),
    f("MATCHBY", C, 1, N),
    f("OFFSET", T, 1, N),
    f("ORDERBY", C, 1, N),
    f("PARTITIONBY", C, 1, N),
    f("RANK", S, 0, N),
    f("RANKX", S, 2, 5),
    f("ROWNUMBER", S, 0, N),
    f("WINDOW", T, 1, N),
    // Math and trig
    f("ABS", S, 1, 1),
    f("ACOS", S, 1, 1),
    f("ACOSH", S, 1, 1),
    f("ASIN", S, 1, 1),
    f("ASINH", S, 1, 1),
    f("ATAN", S, 1, 1),
    f("ATANH", S, 1, 1),
    f("CEILING", S, 2, 2),
    f("COMBIN", S, 2, 2),
    f("COMBINA", S, 2, 2),
    f("CONVERT", S, 2, 2),
    f("COS", S, 1, 1),
    f("COSH", S, 1, 1),
    f("CURRENCY", S, 1, 1),
    f("DEGREES", S, 1, 1),
    f("DIVIDE", S, 2, 3),
    f("EVEN", S, 1, 1),
    f("EXP", S, 1, 1),
    f("FACT", S, 1, 1),
    f("FLOOR", S, 2, 2),
    f("GCD", S, 2, 2),
    f("INT", S, 1, 1),
    f("ISO.CEILING", S, 1, 2),
    f("LCM", S, 2, 2),
    f("LN", S, 1, 1),
    f("LOG", S, 1, 2),
    f("LOG10", S, 1, 1),
    f("MOD", S, 2, 2),
    f("MROUND", S, 2, 2),
    f("ODD", S, 1, 1),
    f("PERMUT", S, 2, 2),
    f("PI", S, 0, 0),
    f("POWER", S, 2, 2),
    f("QUOTIENT", S, 2, 2),
    f("RADIANS", S, 1, 1),
    f("RAND", S, 0, 0),
    f("RANDBETWEEN", S, 2, 2),
    f("ROUND", S, 2, 2),
    f("ROUNDDOWN", S, 2, 2),
    f("ROUNDUP", S, 2, 2),
    f("SIGN", S, 1, 1),
    f("SIN", S, 1, 1),
    f("SINH", S, 1, 1),
    f("SQRT", S, 1, 1),
    f("SQRTPI", S, 1, 1),
    f("TAN", S, 1, 1),
    f("TANH", S, 1, 1),
    f("TRUNC", S, 1, 2),
    // Text
    f("COMBINEVALUES", S, 2, N),
    f("CONCATENATE", S, 2, 2),
    f("EXACT", S, 2, 2),
    f("FIND", S, 2, 4),
    f("FIXED", S, 1, 3),
    f("FORMAT", S, 2, 3),
    f("LEFT", S, 1, 2),
    f("LEN", S, 1, 1),
    f("LOWER", S, 1, 1),
    f("MID", S, 3, 3),
    f("REPLACE", S, 4, 4),
    f("REPT", S, 2, 2),
    f("RIGHT", S, 1, 2),
    f("SEARCH", S, 2, 4),
    f("SUBSTITUTE", S, 3, 4),
    f("TRIM", S, 1, 1),
    f("UNICHAR", S, 1, 1),
    f("UNICODE", S, 1, 1),
    f("UPPER", S, 1, 1),
    f("VALUE", S, 1, 1),
    // Parent-child
    f("PATHCONTAINS", S, 2, 2),
    f("PATHITEM", S, 2, 3),
    f("PATHITEMREVERSE", S, 2, 3),
    f("PATHLENGTH", S, 1, 1),
    // Date and time
    f("DATE", S, 3, 3),
    f("DATEDIFF", S, 3, 3),
    f("DATEVALUE", S, 1, 1),
    f("DAY", S, 1, 1),
    f("EDATE", S, 2, 2),
    f("EOMONTH", S, 2, 2),
    f("MONTH", S, 1, 1),
    f("NETWORKDAYS", S, 2, 4),
    f("NOW", S, 0, 0),
    f("QUARTER", S, 1, 1),
    f("TODAY", S, 0, 0),
    f("WEEKDAY", S, 1, 2),
    f("WEEKNUM", S, 1, 2),
    f("YEAR", S, 1, 1),
    f("YEARFRAC", S, 2, 3),
    // Financial
    f("DB", S, 4, 5),
    f("DDB", S, 4, 5),
    f("EFFECT", S, 2, 2),
    f("FV", S, 3, 5),
    f("IPMT", S, 4, 6),
    f("NOMINAL", S, 2, 2),
    f("NPER", S, 3, 5),
    f("PMT", S, 3, 5),
    f("PPMT", S, 4, 6),
    f("PV", S, 3, 5),
    f("RATE", S, 3, 6),
    f("SLN", S, 3, 3),
    f("SYD", S, 4, 4),
    f("XIRR", S, 3, 5),
    f("XNPV", S, 4, 4),
    // Visual calculations
    f("COLLAPSE", V, 1, N),
    f("COLLAPSEALL", V, 1, N),
    f("EXPAND", V, 1, N),
    f("EXPANDALL", V, 1, N),
    f("FIRST", V, 1, N),
    f("LAST", V, 1, N),
    f("MOVINGAVERAGE", V, 2, N),
    f("NEXT", V, 1, N),
    f("PREVIOUS", V, 1, N),
    f("RUNNINGSUM", V, 1, N),
];

/// Looks a function up by name (case-insensitive).
pub fn lookup(name: &str) -> Option<&'static Function> {
    static INDEX: std::sync::LazyLock<std::collections::HashMap<&'static str, &'static Function>> =
        std::sync::LazyLock::new(|| FUNCTIONS.iter().map(|f| (f.name, f)).collect());
    INDEX.get(name.trim().to_uppercase().as_str()).copied()
}

/// Checks the argument count of a supported function.
pub fn check_args(function: &Function, got: usize) -> Result<(), String> {
    if got >= function.min_args && got <= function.max_args {
        return Ok(());
    }
    let expected = match (function.min_args, function.max_args) {
        (a, b) if a == b => format!("{a}"),
        (a, N) => format!("ao menos {a}"),
        (a, b) => format!("entre {a} e {b}"),
    };
    Err(format!("{}: espera {} argumento(s), recebeu {}.", function.name, expected, got))
}
