import { Table } from '../types/bi';
import { ExportPbipPayload } from '../bridge/tauriBridge';

/**
 * Fix (v0.14 lossless .pbip export): pure, testable builder for the
 * `tables` slice of the export payload. Extracted out of
 * `Ribbon.tsx::handleExportPbip` so the metadata carry-through (the real
 * bug: `lineageTag`/`rawTmdl` getting dropped, which made the Rust writer
 * regenerate TMDL from scratch and lose `sourceColumn`/`summarizeBy`/
 * annotations/exact types) has a unit test that doesn't need to render
 * the Ribbon component.
 */
export function buildExportTables(
  tables: Table[],
  mScriptByTableId: Map<string, string>
): ExportPbipPayload['tables'] {
  return tables.map(t => ({
    name: t.name,
    isHidden: t.isHidden,
    mScript: mScriptByTableId.get(t.id) ?? t.sourceConfig?.mScript ?? null,
    columns: t.columns.map(c => ({
      name: c.name,
      dataType: c.dataType,
      formatString: c.format,
      sortByColumn: c.sortByColumn,
      isHidden: c.isHidden,
      isCalculated: c.isCalculated,
      expression: c.expression,
    })),
    calculationGroup: t.calculationGroup,
    // The whole point of this fix: these two must survive from import to
    // export so the Rust writer (`pbi::tmdl_patch`) can patch the original
    // TMDL instead of regenerating it (which dropped sourceColumn,
    // lineageTag, summarizeBy, annotations and exact types).
    lineageTag: t.lineageTag ?? null,
    rawTmdl: t.rawTmdl ?? null,
  }));
}
