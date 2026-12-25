// SPDX-License-Identifier: 0BSD
import { beforeAll, describe, expect, it } from 'vitest';
import { loadProjectFromStorage, saveProjectToStorage, type ProjectState } from '../storage';

/** IndexedDB mínimo em memória: só o que `storage.ts` usa. */
function fakeIndexedDb() {
  const stores = new Map<string, Map<unknown, unknown>>();
  const req = <T>(result: T) => {
    const r: any = { result };
    queueMicrotask(() => r.onsuccess?.());
    return r;
  };
  const store = (name: string) => {
    const data = stores.get(name)!;
    return {
      put: (value: any, key?: unknown) => data.set(key ?? value.id, structuredClone(value)),
      get: (key: unknown) => req(structuredClone(data.get(key))),
      getAll: () => req(structuredClone([...data.values()])),
      clear: () => data.clear(),
    };
  };
  const db = {
    objectStoreNames: { contains: (n: string) => stores.has(n) },
    createObjectStore: (n: string) => stores.set(n, new Map()),
    transaction: () => {
      const tx: any = { objectStore: store };
      setTimeout(() => tx.oncomplete?.(), 0);
      return tx;
    },
  };
  return {
    open: () => {
      const r: any = { result: db };
      queueMicrotask(() => {
        r.onupgradeneeded?.({ oldVersion: 0 });
        r.onsuccess?.();
      });
      return r;
    },
  };
}

beforeAll(() => {
  (globalThis as any).indexedDB = fakeIndexedDb();
});

describe('autosave -> reabrir', () => {
  it('não perde o que a exportação .pbip e o motor precisam', async () => {
    const table = {
      id: 'Calc',
      name: 'Calc',
      originalName: 'Calc',
      columns: [{ id: 'c1', name: 'A', originalName: 'A', dataType: 'number' as const, isCalculated: false }],
      rows: [{ A: 1 }, { A: 2 }],
      isCalculated: true,
      expression: 'GENERATESERIES(1, 2)',
      calculationGroup: { precedence: 1, items: [{ name: 'YTD', expression: 'TOTALYTD(SELECTEDMEASURE(), d[D])' }] },
      lineageTag: 'abc-123',
      rawTmdl: 'table Calc\r\n\tlineageTag: abc-123\r\n',
      calendarDateColumn: 'A',
      fiscalYearEndMonth: 6,
    };
    const state = {
      version: '2.2.0',
      projectName: 'P',
      sourcePbipPath: '/x/P.pbip',
      modelTmdlRaw: 'model Model\r\n',
      relationshipsTmdlRaw: 'relationship r\r\n',
      tables: [table],
      relationships: [],
      measures: [],
      pages: [{ id: 'p', name: 'p', order: 0, visuals: [], pbi: { rawText: '{}', visualIds: ['v'] } }],
      activePageId: 'p',
      filters: [],
      bookmarks: [],
      dashboardTiles: [],
      goals: [],
      rlsRoles: [],
      whatIfParameters: [],
      theme: 'powerbi-light',
      updatedAt: '2026-01-01T00:00:00Z',
    } as unknown as ProjectState;

    expect((await saveProjectToStorage(state)).success).toBe(true);
    const loaded = (await loadProjectFromStorage())!;

    expect(loaded.tables[0]).toMatchObject(table);
    expect(loaded.sourcePbipPath).toBe('/x/P.pbip');
    expect(loaded.modelTmdlRaw).toBe('model Model\r\n');
    expect(loaded.relationshipsTmdlRaw).toBe('relationship r\r\n');
    expect(loaded.pages[0].pbi).toEqual({ rawText: '{}', visualIds: ['v'] });
  });
});
