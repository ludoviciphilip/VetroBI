// SPDX-License-Identifier: 0BSD
// v0.15 Frente N: a assinatura do cache colunar precisa mudar quando o schema
// ou a fonte mudam, senão reabrir mostra dados velhos.
import { describe, it, expect } from 'vitest';
import { buildTableCacheMetas, ensureProjectId } from '../storage';
import type { Table } from '../../types/bi';

const base = {
  id: 'f',
  name: 'f',
  duckdbTable: 'f',
  totalRows: 9000,
  rows: [{}],
  columns: [{ name: 'b', dataType: 'number' }, { name: 'a', dataType: 'string' }],
  sourceConfig: { type: 'xlsx', filePath: '/d/x.xlsx', sheetName: 'S1', mScript: 'let a = 1 in a' },
} as unknown as Table;

const meta = (patch: object) => buildTableCacheMetas([{ ...base, ...patch } as Table])[0];
const source = (patch: object) => meta({ sourceConfig: { ...base.sourceConfig, ...patch } }).sourceSignature;

describe('buildTableCacheMetas', () => {
  it('usa o total de linhas, não a prévia, e ignora a ordem das colunas', () => {
    expect(meta({}).rowCount).toBe(9000);
    expect(meta({ columns: [...base.columns].reverse() }).columnsSignature).toBe(meta({}).columnsSignature);
  });

  it('muda com tipo de coluna, arquivo, aba e script M', () => {
    expect(meta({ columns: [base.columns[0], { name: 'a', dataType: 'number' }] }).columnsSignature)
      .not.toBe(meta({}).columnsSignature);
    for (const patch of [{ filePath: '/d/y.xlsx' }, { sheetName: 'S2' }, { mScript: 'let a = 2 in a' }]) {
      expect(source(patch)).not.toBe(meta({}).sourceSignature);
    }
  });

  it('tabela fora do DuckDB não entra no cache', () => {
    expect(buildTableCacheMetas([{ ...base, duckdbTable: undefined } as Table])).toEqual([]);
  });

  it('projectId é criado uma vez só', () => {
    const first = ensureProjectId({} as any);
    expect(first.projectId).toBeTruthy();
    expect(ensureProjectId(first)).toBe(first);
  });
});
