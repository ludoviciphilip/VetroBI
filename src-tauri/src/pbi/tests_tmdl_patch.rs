// SPDX-License-Identifier: 0BSD
//! v0.15 Frente N: editar UM objeto no VetroBI não pode apagar as
//! propriedades dele que o VetroBI não modela. Nomes TMDL: TOM
//! `Column`/`Measure`/`SingleColumnRelationship` (Microsoft Learn, "TMDL
//! overview").

use crate::pbi::pbip_writer::{ExportColumnPayload, ExportMeasurePayload, ExportRelationshipPayload, ExportTablePayload};
use crate::pbi::tmdl_patch::{render_relationships_patched, render_table_patched};

const TABLE: &str = "table T\r\n\tlineageTag: t\r\n\r\n\tmeasure Total =\r\n\t\t\t```\r\n\t\t\tSUM(T[Foto])\r\n\t\t\t```\r\n\t\tformatString: 0\r\n\t\tisHidden\r\n\t\tlineageTag: m1\r\n\r\n\t\tchangedProperty = IsHidden\r\n\r\n\t\tannotation PBI_FormatHint = {\"isGeneralNumber\":true}\r\n\r\n\tcolumn Foto\r\n\t\tdataType: string\r\n\t\tlineageTag: c1\r\n\t\tdataCategory: ImageUrl\r\n\t\tdisplayFolder: Midia\r\n\t\tsummarizeBy: none\r\n\t\tsourceColumn: Foto Original\r\n\r\n\t\tannotation SummarizationSetBy = Automatic\r\n\r\n";

fn table(columns: Vec<ExportColumnPayload>) -> ExportTablePayload {
    ExportTablePayload {
        name: "T".into(),
        is_hidden: None,
        m_script: None,
        columns,
        is_calculated: None,
        calculated_expression: None,
        calculation_group: None,
        lineage_tag: None,
        raw_tmdl: Some(TABLE.into()),
    }
}

fn column(format: Option<&str>) -> ExportColumnPayload {
    ExportColumnPayload {
        name: "Foto".into(),
        data_type: "text".into(),
        format_string: format.map(str::to_string),
        ..Default::default()
    }
}

fn measure(formula: &str, format: &str) -> ExportMeasurePayload {
    ExportMeasurePayload {
        name: "Total".into(),
        table_name: "T".into(),
        formula: formula.into(),
        format_string: Some(format.into()),
        display_folder: None,
        description: None,
        lineage_tag: None,
    }
}

#[test]
fn editing_a_measure_formula_changes_only_its_expression() {
    let out = render_table_patched(&table(vec![column(None)]), &[measure("SUM(T[Foto]) + 1", "0")], TABLE).unwrap();
    assert_eq!(out, TABLE.replace("SUM(T[Foto])", "SUM(T[Foto]) + 1"));
}

#[test]
fn changing_a_column_format_keeps_the_other_properties() {
    let out = render_table_patched(&table(vec![column(Some("@"))]), &[measure("SUM(T[Foto])", "0")], TABLE).unwrap();
    for kept in ["dataCategory: ImageUrl", "displayFolder: Midia", "sourceColumn: Foto Original", "annotation SummarizationSetBy"] {
        assert!(out.contains(kept), "perdeu {kept}:\n{out}");
    }
    assert!(out.contains("\t\tformatString: @\r\n"), "{out}");
    assert_eq!(out.len(), TABLE.len() + "\t\tformatString: @\r\n".len(), "{out}");
}

#[test]
fn changing_a_relationship_keeps_its_name_and_unmodelled_properties() {
    let raw = "relationship 6c1b\r\n\tjoinOnDateBehavior: datePartOnly\r\n\tsecurityFilteringBehavior: bothDirections\r\n\tfromColumn: f.a\r\n\ttoColumn: d.b\r\n\r\n";
    let rel = ExportRelationshipPayload {
        from_table: "f".into(),
        from_column: "a".into(),
        to_table: "d".into(),
        to_column: "b".into(),
        cross_filter_direction: "both".into(),
        is_active: false,
        cardinality: Some("N:1".into()),
        lineage_tag: None,
    };
    let out = render_relationships_patched(std::slice::from_ref(&rel), raw).unwrap();
    // O nome é a identidade (as `variation` das tabelas de data apontam para ele).
    assert!(out.starts_with("relationship 6c1b\r\n"), "{out}");
    for kept in ["joinOnDateBehavior: datePartOnly", "securityFilteringBehavior: bothDirections", "crossFilteringBehavior: bothDirections", "isActive: false"] {
        assert!(out.contains(kept), "perdeu {kept}:\n{out}");
    }
    // Reativar volta ao original.
    let back = ExportRelationshipPayload { is_active: true, cross_filter_direction: "single".into(), ..rel };
    assert_eq!(render_relationships_patched(&[back], &out).unwrap(), raw);
}
