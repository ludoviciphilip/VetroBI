import { describe, it, expect } from 'vitest';
import { buildExportTables } from '../pbipExportPayload';
import type { Table } from '../../types/bi';

/**
 * Fix (v0.14 lossless .pbip export) — vitest: the export payload built
 * from the store, right after a real import, must carry the metadata the
 * Rust writer needs to patch the original TMDL instead of regenerating it
 * from scratch (the real bug: `sourceColumn`/`lineageTag`/`summarizeBy`/
 * annotations/exact types silently dropped on "Exportar .pbip").
 *
 * RED on the old code: before this fix, `Table` had no `lineageTag`/
 * `rawTmdl` fields at all and `Ribbon.tsx` never sent them — this same
 * table object (as `PowerBiImportModal.tsx` would have built it from a
 * real `.pbip` import) produced a payload table with `rawTmdl: undefined`,
 * which made `pbip_writer.rs` fall back to the lossy from-scratch
 * generator. This test fails if that carry-through regresses.
 */
function realImportedTable(): Table {
  return {
    id: 'fLancamentos',
    name: 'fLançamentos',
    originalName: 'fLançamentos',
    columns: [
      { id: 'c1', name: 'Valor', originalName: 'Valor', dataType: 'number', format: '"R$" #,0.00' },
    ],
    rows: [],
    isHidden: false,
    // Exactly what PowerBiImportModal.tsx sets after a real .pbip import
    // (see `t.lineageTag`/`t.rawTmdl` there, mirroring `PbiTableMeta`).
    lineageTag: '33c910b5-ea1c-4b96-a651-d2a37ba8c631',
    rawTmdl:
      'table fLançamentos\r\n\tlineageTag: 33c910b5-ea1c-4b96-a651-d2a37ba8c631\r\n\t...\r\n',
  };
}

describe('buildExportTables (fix v0.14 lossless .pbip export)', () => {
  it('carries lineageTag and rawTmdl from an imported table into the export payload', () => {
    const table = realImportedTable();
    const payload = buildExportTables([table], new Map());

    expect(payload).toHaveLength(1);
    expect(payload[0].lineageTag).toBe('33c910b5-ea1c-4b96-a651-d2a37ba8c631');
    expect(payload[0].rawTmdl).toContain('table fLançamentos');
    expect(payload[0].rawTmdl).toContain('\r\n');
  });

  it('degrades gracefully (null, not a crash) for a table with no rawTmdl — brand-new table or pre-fix project', () => {
    const table: Table = {
      id: 't2',
      name: 'Nova',
      originalName: 'Nova',
      columns: [],
      rows: [],
    };
    const payload = buildExportTables([table], new Map());
    expect(payload[0].rawTmdl).toBeNull();
    expect(payload[0].lineageTag).toBeNull();
  });

  /**
   * Review item 4: a project saved BEFORE this fix (no `lineageTag`/
   * `rawTmdl`/`modelTmdlRaw`/`relationshipsTmdlRaw` keys at all — this is
   * Luis's own project today) must still build a full export payload
   * without throwing. The `?? null` defaulting already in
   * `projectSlice.ts::loadStateFromProject` (lines 271-273) and
   * `Ribbon.tsx::handleExportPbip` (lines 447-448) is mirrored here with
   * a plain object to avoid pulling in the whole zustand store.
   */
  it('builds a full export payload from an old saved project with none of the new fields, without throwing', () => {
    const oldSavedProject: Record<string, unknown> = {
      projectName: 'Rhino Bip',
      tables: [
        { id: 't1', name: 'fLançamentos', originalName: 'fLançamentos', columns: [
          { id: 'c1', name: 'Valor', originalName: 'Valor', dataType: 'number' },
        ], rows: [] },
      ],
      relationships: [],
      measures: [],
      // modelTmdlRaw / relationshipsTmdlRaw intentionally absent, like a
      // project saved by a version before these fields existed.
    };

    expect(() => {
      const modelTmdlRaw = (oldSavedProject.modelTmdlRaw as string | null | undefined) ?? null;
      const relationshipsTmdlRaw = (oldSavedProject.relationshipsTmdlRaw as string | null | undefined) ?? null;
      const tables = buildExportTables(oldSavedProject.tables as Table[], new Map());
      return { projectName: oldSavedProject.projectName, tables, modelTmdlRaw, relationshipsTmdlRaw };
    }).not.toThrow();

    const modelTmdlRaw = (oldSavedProject.modelTmdlRaw as string | null | undefined) ?? null;
    const relationshipsTmdlRaw = (oldSavedProject.relationshipsTmdlRaw as string | null | undefined) ?? null;
    const tables = buildExportTables(oldSavedProject.tables as Table[], new Map());
    expect(modelTmdlRaw).toBeNull();
    expect(relationshipsTmdlRaw).toBeNull();
    expect(tables[0].lineageTag).toBeNull();
    expect(tables[0].rawTmdl).toBeNull();
  });
});
