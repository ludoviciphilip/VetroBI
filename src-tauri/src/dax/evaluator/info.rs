// SPDX-License-Identifier: 0BSD
//! `INFO.*` / `INFO.VIEW.*`: model metadata as tables. Only the columns whose
//! values the engine actually knows are returned, with the names documented on
//! Microsoft Learn; asking for any other column is a "not found" error. IDs are
//! positions in name order (Power BI's internal ids cannot be reproduced).

use super::*;

pub(super) fn eval_info<'a>(
    name: &str,
    model: &'a DaxModel,
    ctx: &FilterContext,
) -> Result<(TableEval<'a>, Vec<usize>, FilterContext), String> {
    let text = |s: &str| DaxValue::Text(s.to_string());
    let int = |i: usize| DaxValue::Integer(i as i64 + 1);

    let mut tables: Vec<&DaxTableData> = model.tables.values().collect();
    tables.sort_by_key(|t| t.name.to_lowercase());
    let table_id = |name: &str| tables.iter().position(|t| t.name.eq_ignore_ascii_case(name));
    let column_list: Vec<(usize, &str, &str)> = tables
        .iter()
        .enumerate()
        .flat_map(|(t, table)| table.columns.iter().map(move |c| (t, table.name.as_str(), c.as_str())))
        .collect();
    let column_id = |table: &str, column: &str| {
        column_list.iter().position(|(_, t, c)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column))
    };
    let mut measures: Vec<_> = model.measures.values().collect();
    measures.sort_by_key(|m| (m.table_name.to_lowercase(), m.name.to_lowercase()));
    let id_or_blank = |id: Option<usize>| id.map_or(DaxValue::Blank, int);

    let (columns, rows): (&[&str], Vec<Vec<DaxValue>>) = match name {
        "INFO.TABLES" | "INFO.VIEW.TABLES" => {
            (&["ID", "Name"], tables.iter().enumerate().map(|(i, t)| vec![int(i), text(&t.name)]).collect())
        }
        "INFO.COLUMNS" => (
            &["ID", "TableID", "ExplicitName"],
            column_list.iter().enumerate().map(|(i, (t, _, c))| vec![int(i), int(*t), text(c)]).collect(),
        ),
        "INFO.VIEW.COLUMNS" => (
            &["ID", "Name", "Table"],
            column_list.iter().enumerate().map(|(i, (_, t, c))| vec![int(i), text(c), text(t)]).collect(),
        ),
        "INFO.MEASURES" | "INFO.VIEW.MEASURES" => {
            let view = name == "INFO.VIEW.MEASURES";
            let rows = measures
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let format = m.format_string.as_deref().map_or(DaxValue::Blank, text);
                    if view {
                        vec![int(i), text(&m.name), text(&m.table_name), text(&m.formula), format]
                    } else {
                        vec![int(i), id_or_blank(table_id(&m.table_name)), text(&m.name), text(&m.formula), format]
                    }
                })
                .collect();
            if view {
                (&["ID", "Name", "Table", "Expression", "FormatString"], rows)
            } else {
                (&["ID", "TableID", "Name", "Expression", "FormatString"], rows)
            }
        }
        "INFO.RELATIONSHIPS" => (
            &["ID", "FromTableID", "FromColumnID", "ToTableID", "ToColumnID", "IsActive"],
            model
                .relationships
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    vec![
                        int(i),
                        id_or_blank(table_id(&r.from_table)),
                        id_or_blank(column_id(&r.from_table, &r.from_column)),
                        id_or_blank(table_id(&r.to_table)),
                        id_or_blank(column_id(&r.to_table, &r.to_column)),
                        DaxValue::Boolean(r.is_active),
                    ]
                })
                .collect(),
        ),
        "INFO.VIEW.RELATIONSHIPS" => (
            &["ID", "FromTable", "FromColumn", "ToTable", "ToColumn", "IsActive"],
            model
                .relationships
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    vec![
                        int(i),
                        text(&r.from_table),
                        text(&r.from_column),
                        text(&r.to_table),
                        text(&r.to_column),
                        DaxValue::Boolean(r.is_active),
                    ]
                })
                .collect(),
        ),
        other => return Err(super::not_implemented(other)),
    };
    let mut table = synth_table(name.to_string(), columns.iter().map(|c| c.to_string()).collect(), rows);
    table.col_types = infer_types(table.columns.len(), &table.rows);
    let n = table.rows.len();
    Ok((TableEval::Owned(table), (0..n).collect(), ctx.clone()))
}
