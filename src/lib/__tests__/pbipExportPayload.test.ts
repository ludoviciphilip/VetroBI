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
});
