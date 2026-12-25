// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: importação TMSL (`model.bim` / `DataModelSchema` do .pbix).
//! `fromCardinality`/`toCardinality`: TOM `SingleColumnRelationship`
//! (padrões: many / one).

use crate::pbi::parse_tmsl_model_json;

#[test]
fn relationship_cardinality_comes_from_the_model() {
    let rel = |to: &str, extra: &str| {
        format!(r#"{{"fromTable":"f","fromColumn":"a","toTable":"{to}","toColumn":"b"{extra}}}"#)
    };
    let json = format!(
        r#"{{"model":{{"tables":[],"relationships":[{},{},{},{}]}}}}"#,
        rel("d1", ""),
        rel("d2", r#","fromCardinality":"one""#),
        rel("d3", r#","toCardinality":"many""#),
        rel("d4", r#","fromCardinality":"one","toCardinality":"many","isActive":false,"crossFilteringBehavior":"bothDirections""#),
    );
    let (_, rels) = parse_tmsl_model_json(&json).unwrap();
    let got: Vec<(&str, &str, &str, bool)> = rels
        .iter()
        .map(|r| (r.to_table.as_str(), r.cardinality.as_str(), r.cross_filter_direction.as_str(), r.is_active))
        .collect();
    assert_eq!(
        got,
        vec![
            ("d1", "N:1", "single", true),
            ("d2", "1:1", "single", true),
            ("d3", "N:N", "single", true),
            ("d4", "1:N", "both", false),
        ]
    );
}
