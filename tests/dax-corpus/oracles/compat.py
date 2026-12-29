# SPDX-License-Identifier: 0BSD
"""Independent oracle for tests/dax-corpus/cases/compat*.json.

Writes the case files. Values come from plain Python over models/vendas.json,
scipy (distributions) and documented examples; never from the engine.

    ~/Projects/.venv-media/bin/python tests/dax-corpus/oracles/compat.py
"""

import json
import math
from collections import defaultdict
from datetime import date, timedelta
from pathlib import Path

from scipy import stats

ROOT = Path(__file__).resolve().parent.parent
MODEL = json.loads((ROOT / "models" / "vendas.json").read_text(encoding="utf-8"))


def rows(name):
    table = next(t for t in MODEL["tables"] if t["name"] == name)
    cols = [c["name"] for c in table["columns"]]
    return [dict(zip(cols, r)) for r in table["rows"]]


sales = rows("f_Vendas")
products = {p["ProdutoID"]: p for p in rows("d_Produto")}
clients = {c["ClienteID"]: c for c in rows("d_Cliente")}
categories = sorted({p["Categoria"] for p in products.values()})
cities = sorted({c["Cidade"] for c in clients.values()})


def total(where=lambda s: True, field="Valor"):
    return sum(s[field] or 0 for s in sales if where(s))


def cat(s):
    return products[s["ProdutoID"]]["Categoria"]


def city(s):
    return clients[s["ClienteID"]]["Cidade"]


def case(id_, expr, expected, source, **extra):
    return {"id": f"compat.{id_}", "expr": expr, "expected": expected, "source": source, **extra}


HAND = "derivação à mão sobre models/vendas.json (oracles/compat.py)"
PY = "oracles/compat.py"
SCIPY = "oracles/compat.py (scipy.stats)"


def ms(text):
    return f"learn.microsoft.com/dax/{text}-function-dax"


cases = []
add = cases.append

# ---------------------------------------------------------------- CALCULATE
add(case("calculate.two_filters_same_column_intersect",
         "CALCULATE([Total Vendas], f_Vendas[Valor] > 30, f_Vendas[Valor] < 100)",
         total(lambda s: 30 < s["Valor"] < 100), PY,
         notes="dax.guide/CALCULATE: os filtros de um mesmo CALCULATE se somam (AND)."))
add(case("calculate.boolean_filter_inside_function", 'CALCULATE([Total Vendas], NOT(d_Produto[Categoria] = "Papelaria"))',
         total(lambda s: cat(s) != "Papelaria"), PY))
add(case("calculate.multi_column_predicate",
         'CALCULATE([Total Vendas], d_Produto[Categoria] = "Informatica" || d_Produto[Preco] < 5)',
         total(lambda s: cat(s) == "Informatica" or products[s["ProdutoID"]]["Preco"] < 5), PY))
add(case("calculate.all_fact_removes_dimension_filters", "CALCULATE([Total Vendas], ALL(f_Vendas))", total(),
         "sqlbi.com/articles/expanded-tables-in-dax",
         filters=[{"table": "d_Produto", "column": "Categoria", "values": ["Papelaria"]}]))
add(case("calculate.allexcept_keeps_listed_column", "CALCULATE([Total Vendas], ALLEXCEPT(f_Vendas, d_Cliente[Cidade]))",
         total(lambda s: city(s) == "Londrina"), PY,
         filters=[{"table": "d_Produto", "column": "Categoria", "values": ["Papelaria"]},
                  {"table": "d_Cliente", "column": "Cidade", "values": ["Londrina"]}]))
add(case("calculate.allcrossfiltered", "CALCULATE([Total Vendas], ALLCROSSFILTERED(f_Vendas))", total(),
         ms("allcrossfiltered"), filters=[{"table": "d_Cliente", "column": "Cidade", "values": ["Londrina"]}]))
add(case("calculate.allnoblankrow_modifier", "CALCULATE([Total Vendas], ALLNOBLANKROW(d_Produto))", total(),
         ms("allnoblankrow"), filters=[{"table": "d_Produto", "column": "Categoria", "values": ["Papelaria"]}],
         notes="Sem membro em branco, ALLNOBLANKROW como modificador equivale a ALL."))
add(case("calculate.unknown_filter_function_is_error", "CALCULATE([Total Vendas], NOPE(d_Produto[Categoria]))",
         {"error": True}, "função inexistente"))
add(case("calculate.unsupported_argument_is_error", "CALCULATE([Total Vendas], 1)", {"error": True},
         "dax.guide/CALCULATE: o filtro precisa testar uma coluna"))
add(case("iserror.no_argument_is_error", "ISERROR()", {"error": True}, "dax.guide/ISERROR: um argumento"))

# ---------------------------------------------------------------- time
add(case("time.hour", "HOUR(TIME(14, 5, 9))", 14, ms("time")))
add(case("time.minute", "MINUTE(TIME(14, 5, 9))", 5, ms("minute")))
add(case("time.second", "SECOND(TIME(14, 5, 9))", 9, ms("second")))
add(case("time.hour_overflow_wraps", "HOUR(TIME(27, 0, 0))", 27 % 24, ms("time"),
         notes="Learn: hora acima de 23 é dividida por 24 e o resto é a hora."))
add(case("time.minute_overflow", "MINUTE(TIME(0, 750, 0))", 750 % 60, ms("time"),
         notes="Learn, exemplo TIME(0,750,0) = 12:30."))
add(case("time.fraction_of_day", "TIME(6, 0, 0) * 1", 0.25, ms("time")))
add(case("time.date_plus_time", "(DATE(2024, 1, 1) + TIME(12, 0, 0)) * 1",
         (date(2024, 1, 1) - date(1899, 12, 30)).days + 0.5, PY))
add(case("time.timevalue_ampm", 'HOUR(TIMEVALUE("2:30 PM"))', 14, ms("timevalue")))
add(case("time.timevalue_ignores_date", 'MINUTE(TIMEVALUE("2024-03-05 08:45:00"))', 45, ms("timevalue")))
add(case("time.hour_of_text", 'HOUR("17:45:30")', 17, ms("hour")))
add(case("time.utcnow_is_recent", "YEAR(UTCNOW()) >= 2026", True, ms("utcnow")))
add(case("time.utctoday_is_a_date", "DATEDIFF(UTCTODAY(), UTCNOW(), DAY)", 0, ms("utctoday")))

# ---------------------------------------------------------------- table functions
months_2024 = sorted({s["Data"][:7] for s in sales})
add(case("table.constructor_sum", "SUMX({1, 2, 3}, [Value])", 6, "dax.guide/op/table-constructor"))
add(case("table.constructor_tuples", "SUMX({(1, 10), (2, 20)}, [Value1] * [Value2])", 50,
         "dax.guide/op/table-constructor"))
add(case("table.constructor_treatas", 'CALCULATE([Total Vendas], TREATAS({"Papelaria"}, d_Produto[Categoria]))',
         total(lambda s: cat(s) == "Papelaria"), PY))
add(case("table.in_table_expression", "CALCULATE([Total Vendas], d_Produto[Categoria] IN VALUES(d_Produto[Categoria]))",
         total(), PY))
add(case("table.datesmtd_as_table", "COUNTROWS(DATESMTD(d_Calendario[Data]))", 14, ms("datesmtd"),
         filters=[{"table": "d_Calendario", "column": "Data", "values": ["2025-02-14"]}]))
add(case("table.datesbetween_as_table",
         "COUNTROWS(DATESBETWEEN(d_Calendario[Data], DATE(2024, 1, 10), DATE(2024, 1, 19)))", 10, ms("datesbetween")))
add(case("table.row", 'SUMX(ROW("a", 2, "b", 3), [a] * [b])', 6, ms("row")))
add(case("table.generate",
         "COUNTROWS(GENERATE(VALUES(d_Cliente[Cidade]), CALCULATETABLE(VALUES(d_Cliente[Cliente]))))",
         len(clients), ms("generate"),
         notes="Uma linha por (cidade, cliente da cidade)."))
add(case("table.generate_drops_empty",
         "COUNTROWS(GENERATE(VALUES(d_Cliente[ClienteID]), FILTER({1, 2}, [Value] < d_Cliente[ClienteID])))",
         sum(len([v for v in (1, 2) if v < i]) for i in clients), PY))
add(case("table.generateall_keeps_empty",
         "COUNTROWS(GENERATEALL(VALUES(d_Cliente[ClienteID]), FILTER({1, 2}, [Value] < d_Cliente[ClienteID])))",
         sum(max(1, len([v for v in (1, 2) if v < i])) for i in clients), ms("generateall")))
by_cat_qty = defaultdict(int)
for s in sales:
    by_cat_qty[cat(s)] += s["Valor"]
add(case("table.groupby_currentgroup",
         'MAXX(GROUPBY(f_Vendas, d_Produto[Categoria], "t", SUMX(CURRENTGROUP(), f_Vendas[Valor])), [t])',
         max(by_cat_qty.values()), ms("groupby")))
add(case("table.groupby_rejects_plain_aggregate",
         'COUNTROWS(GROUPBY(f_Vendas, d_Produto[Categoria], "t", SUM(f_Vendas[Valor])))', {"error": True},
         ms("groupby")))
ids_sold = {s["ProdutoID"] for s in sales}
add(case("table.naturalinnerjoin",
         "COUNTROWS(NATURALINNERJOIN(SELECTCOLUMNS({1, 2, 3}, \"k\", [Value]), SELECTCOLUMNS({2, 3, 4}, \"k\", [Value])))",
         2, ms("naturalinnerjoin")))
add(case("table.naturalleftouterjoin",
         "COUNTROWS(NATURALLEFTOUTERJOIN(SELECTCOLUMNS({1, 2, 3}, \"k\", [Value]), SELECTCOLUMNS({2, 3, 4}, \"k\", [Value])))",
         3, ms("naturalleftouterjoin")))
add(case("table.filters_of_filtered_column", "COUNTROWS(FILTERS(d_Produto[Categoria]))", 1, ms("filters"),
         filters=[{"table": "d_Produto", "column": "Categoria", "values": ["Papelaria"]}]))
add(case("table.filters_of_unfiltered_column", "COUNTROWS(FILTERS(d_Produto[Categoria]))", len(categories),
         ms("filters")))
add(case("table.allnoblankrow", "COUNTROWS(ALLNOBLANKROW(d_Produto[Categoria]))", len(categories),
         ms("allnoblankrow"), filters=[{"table": "d_Produto", "column": "Categoria", "values": ["Papelaria"]}]))
add(case("table.evaluateandlog", 'EVALUATEANDLOG([Total Vendas], "x")', total(), ms("evaluateandlog")))

# ---------------------------------------------------------------- CONTAINS / ISAFTER / *NONBLANKVALUE
add(case("info.contains_true", 'CONTAINS(d_Cliente, d_Cliente[Cliente], "Ana", d_Cliente[Cidade], "Curitiba")', True,
         ms("contains")))
add(case("info.contains_false", 'CONTAINS(d_Cliente, d_Cliente[Cliente], "Ana", d_Cliente[Cidade], "Londrina")', False,
         ms("contains")))
add(case("info.isafter_asc", "ISAFTER(2, 1, ASC)", True, ms("isafter")))
add(case("info.isafter_equal", "ISAFTER(1, 1)", False, ms("isafter")))
add(case("info.isonorafter_equal", "ISONORAFTER(1, 1)", True, ms("isonorafter")))
add(case("info.isafter_desc_second_key", "ISAFTER(1, 1, ASC, 2, 5, DESC)", True, ms("isafter")))
add(case("info.customdata_blank", "CUSTOMDATA()", None, ms("customdata"),
         notes="Learn: BLANK quando CustomData não foi informado."))
dates_sold = sorted(s["Data"] for s in sales)
value_on = lambda d: total(lambda s: s["Data"] == d)  # noqa: E731
add(case("time.firstnonblankvalue", "FIRSTNONBLANKVALUE(d_Calendario[Data], [Total Vendas])", value_on(dates_sold[0]),
         ms("firstnonblankvalue")))
add(case("time.lastnonblankvalue", "LASTNONBLANKVALUE(d_Calendario[Data], [Total Vendas])", value_on(dates_sold[-1]),
         ms("lastnonblankvalue")))

# ---------------------------------------------------------------- ROLLUP
q_cat = 'SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(d_Produto[Categoria], "t"), "v", [Total Vendas])'
add(case("rollup.addissubtotal_rows", f"COUNTROWS({q_cat})", len(categories) + 1, ms("rollupaddissubtotal")))
add(case("rollup.addissubtotal_total_row", f"SUMX(FILTER({q_cat}, [t]), [v])", total(), ms("rollupaddissubtotal")))
add(case("rollup.addissubtotal_detail_rows", f"SUMX(FILTER({q_cat}, NOT([t])), [v])", total(),
         ms("rollupaddissubtotal")))
q2 = ('SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(d_Produto[Categoria], "tc", d_Cliente[Cidade], "ty"), '
      '"v", [Total Vendas])')
pairs = {(cat(s), city(s)) for s in sales}
add(case("rollup.two_levels_rows", f"COUNTROWS({q2})", len(pairs) + len(categories) + 1, ms("rollupaddissubtotal")))
add(case("rollup.two_levels_category_subtotals", f"SUMX(FILTER({q2}, [ty] && NOT([tc])), [v])", total(),
         ms("rollupaddissubtotal")))
add(case("rollup.rollupgroup", 'COUNTROWS(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(ROLLUPGROUP(d_Produto[Categoria], '
         'd_Cliente[Cidade]), "t"), "v", [Total Vendas]))', len({(c, y) for c in categories for y in cities
                                                               if (c, y) in pairs}) + 1, ms("rollupgroup")))
q_sum = ('SUMMARIZE(f_Vendas, ROLLUP(d_Produto[Categoria]), "v", [Total Vendas], '
         '"t", ISSUBTOTAL(d_Produto[Categoria]))')
add(case("rollup.summarize_rows", f"COUNTROWS({q_sum})", len(categories) + 1, ms("summarize")))
add(case("rollup.summarize_issubtotal", f"SUMX(FILTER({q_sum}, [t]), [v])", total(), ms("issubtotal")))
add(case("rollup.ignore_measure",
         'COUNTROWS(SUMMARIZECOLUMNS(d_Calendario[Ano], "v", CALCULATE([Total Vendas], d_Calendario[Ano] = 1900), '
         '"c", IGNORE(1)))', None, ms("ignore"),
         notes="Todas as expressões não ignoradas são BLANK, então nenhuma linha sobra."))

# ---------------------------------------------------------------- INFO
tables = [t["name"] for t in MODEL["tables"]]
add(case("info.tables_rows", "COUNTROWS(INFO.TABLES())", len(tables), ms("info-tables")))
add(case("info.view_columns_of_table", 'COUNTROWS(FILTER(INFO.VIEW.COLUMNS(), [Table] = "f_Vendas"))',
         len(sales[0]), ms("info-view-columns")))
add(case("info.view_measures_rows", "COUNTROWS(INFO.VIEW.MEASURES())", len(MODEL["measures"]),
         ms("info-view-measures")))
add(case("info.measures_rows", "COUNTROWS(INFO.MEASURES())", len(MODEL["measures"]), ms("info-measures")))
add(case("info.relationships_rows", "COUNTROWS(INFO.RELATIONSHIPS())", len(MODEL["relationships"]),
         ms("info-relationships")))
add(case("info.view_relationships_from",
         'COUNTROWS(FILTER(INFO.VIEW.RELATIONSHIPS(), [FromTable] = "f_Vendas"))',
         sum(r["from"].startswith("f_Vendas[") for r in MODEL["relationships"]), ms("info-view-relationships")))
add(case("info.columns_join_tables",
         'COUNTROWS(NATURALLEFTOUTERJOIN(SELECTCOLUMNS(INFO.COLUMNS(), "TableID", [TableID]), '
         'SELECTCOLUMNS(INFO.TABLES(), "TableID", [ID])))',
         sum(len(t["columns"]) for t in MODEL["tables"]), ms("info-columns")))

# ---------------------------------------------------------------- trig and distributions
def dist(id_, expr, value):
    add(case(f"stat.{id_}", expr, float(value), SCIPY, tolerance=1e-9))


dist("cot", "COT(1.2)", 1 / math.tan(1.2))
dist("acot", "ACOT(-2)", math.pi / 2 - math.atan(-2))
dist("coth", "COTH(0.5)", 1 / math.tanh(0.5))
dist("acoth", "ACOTH(3)", math.atanh(1 / 3))
dist("norm_dist_cdf", "NORM.DIST(42, 40, 1.5, TRUE)", stats.norm.cdf(42, 40, 1.5))
dist("norm_dist_pdf", "NORM.DIST(42, 40, 1.5, FALSE)", stats.norm.pdf(42, 40, 1.5))
dist("norm_s_dist_far_tail", "NORM.S.DIST(-7, TRUE)", stats.norm.cdf(-7))
dist("norm_inv", "NORM.INV(0.908789, 40, 1.5)", stats.norm.ppf(0.908789, 40, 1.5))
dist("norm_s_inv_tail", "NORM.S.INV(0.000001)", stats.norm.ppf(1e-6))
dist("t_dist_cdf", "T.DIST(-1.3, 7, TRUE)", stats.t.cdf(-1.3, 7))
dist("t_dist_pdf", "T.DIST(1.3, 7, FALSE)", stats.t.pdf(1.3, 7))
dist("t_dist_rt", "T.DIST.RT(2.1, 12)", stats.t.sf(2.1, 12))
dist("t_dist_2t", "T.DIST.2T(1.96, 60)", 2 * stats.t.sf(1.96, 60))
dist("t_inv", "T.INV(0.75, 2)", stats.t.ppf(0.75, 2))
dist("t_inv_2t", "T.INV.2T(0.05, 10)", stats.t.ppf(0.975, 10))
dist("chisq_dist_cdf", "CHISQ.DIST(2.5, 3, TRUE)", stats.chi2.cdf(2.5, 3))
dist("chisq_dist_pdf", "CHISQ.DIST(2.5, 3, FALSE)", stats.chi2.pdf(2.5, 3))
dist("chisq_dist_rt", "CHISQ.DIST.RT(18.307, 10)", stats.chi2.sf(18.307, 10))
dist("chisq_inv", "CHISQ.INV(0.93, 5)", stats.chi2.ppf(0.93, 5))
dist("chisq_inv_rt", "CHISQ.INV.RT(0.05, 10)", stats.chi2.isf(0.05, 10))
dist("beta_dist_cdf_bounds", "BETA.DIST(2, 8, 10, TRUE, 1, 3)", stats.beta.cdf(2, 8, 10, loc=1, scale=2))
dist("beta_dist_pdf", "BETA.DIST(0.4, 2, 3, FALSE)", stats.beta.pdf(0.4, 2, 3))
dist("beta_inv", "BETA.INV(0.685, 8, 10, 1, 3)", stats.beta.ppf(0.685, 8, 10, loc=1, scale=2))
dist("expon_cdf", "EXPON.DIST(0.2, 10, TRUE)", stats.expon.cdf(0.2, scale=0.1))
dist("expon_pdf", "EXPON.DIST(0.2, 10, FALSE)", stats.expon.pdf(0.2, scale=0.1))
dist("poisson_cdf", "POISSON.DIST(2, 5, TRUE)", stats.poisson.cdf(2, 5))
dist("poisson_pmf", "POISSON.DIST(2, 5, FALSE)", stats.poisson.pmf(2, 5))
dist("confidence_norm", "CONFIDENCE.NORM(0.05, 2.5, 50)", stats.norm.ppf(0.975) * 2.5 / math.sqrt(50))
dist("confidence_t", "CONFIDENCE.T(0.05, 1, 50)", stats.t.ppf(0.975, 49) / math.sqrt(50))
add(case("stat.norm_inv_domain_error", "NORM.S.INV(1.5)", {"error": True}, ms("norm-s-inv")))

values = [s["Valor"] for s in sales]
add(case("stat.rank_eq_desc", "RANK.EQ(150, f_Vendas[Valor])", 1 + sum(v > 150 for v in values), ms("rank-eq")))
add(case("stat.rank_eq_asc", "RANK.EQ(150, f_Vendas[Valor], ASC)", 1 + sum(v < 150 for v in values), ms("rank-eq")))
add(case("stat.rank_eq_missing_is_blank", "RANK.EQ(151, f_Vendas[Valor])", None, ms("rank-eq")))


# ---------------------------------------------------------------- financial
def schedule(rate, nper, pv, kind):
    payment = -pv * rate * (1 + rate) ** nper / ((1 + rate * kind) * ((1 + rate) ** nper - 1))
    balance = pv
    for period in range(1, nper + 1):
        interest = 0.0 if kind == 1 and period == 1 else -balance * rate
        balance += payment - interest
        yield interest, payment - interest
    assert abs(balance) < 1e-6 * pv


def cum(part, rate, nper, pv, start, end, kind):
    return sum(row[part] for i, row in enumerate(schedule(rate, nper, pv, kind), 1) if start <= i <= end)


def fin(id_, expr, value, source):
    add(case(f"fin.{id_}", expr, value, source, tolerance=1e-9))


fin("cumipmt_year2", "CUMIPMT(0.09 / 12, 30 * 12, 125000, 13, 24, 0)", cum(0, 0.0075, 360, 125000, 13, 24, 0),
    ms("cumipmt"))
fin("cumipmt_advance", "CUMIPMT(0.01, 12, 1000, 1, 3, 1)", cum(0, 0.01, 12, 1000, 1, 3, 1), PY)
fin("cumprinc_first_month", "CUMPRINC(0.09 / 12, 30 * 12, 125000, 1, 1, 0)", cum(1, 0.0075, 360, 125000, 1, 1, 0),
    ms("cumprinc"))
fin("ispmt", "ISPMT(0.1 / 12, 1, 3 * 12, 8000000)", 8000000 * (0.1 / 12) * (1 / 36 - 1), ms("ispmt"))
fin("pduration", "PDURATION(0.025, 2000, 2200)", math.log(2200 / 2000) / math.log(1.025), ms("pduration"))
fin("rri", "RRI(96, 10000, 11000)", 1.1 ** (1 / 96) - 1, ms("rri"))

payload = {"model": "vendas", "category": "compat", "cases": cases}
(ROOT / "cases" / "compat.json").write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
print(len(cases), "cases")
