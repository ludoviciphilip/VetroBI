// @vitest-environment jsdom
// SPDX-License-Identifier: 0BSD
/** Importar pela tela e exportar sem editar: o escritor recebe `baseline`
 * igual ao payload atual, então o `.pbip` volta byte a byte. */
import React from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react';

const summary = vi.hoisted(() => {
  const visual = (id: string, visualType: string, originalVisualType: string, extra = {}) => ({
    id, visualType, originalVisualType, title: id, x: 10.4, y: 20, w: 300, h: 4,
    tableHint: 'Vendas', categoryField: 'Vendas.Cidade', valueFields: ['Total'],
    rawText: `{"name":"${id}"}`, ...extra,
  });
  return {
    sourceType: 'pbip', projectName: 'Vendas', rootPath: '/p', relationships: [], powerQueryScripts: [],
    loadedTables: [], warnings: ["Página 'P': o visual 'map' não é suportado"],
    tables: [{ name: 'Vendas', isHidden: false, isCalculated: false, partitions: [], measures: [], columns: [{ name: 'Cidade', dataType: 'text', isHidden: false, isCalculated: false }] }],
    pages: [{
      id: 'pg', name: 'P', width: 1280, height: 720, rawText: '{"name":"pg"}',
      filters: [{ table: 'Vendas', column: 'Cidade', values: ['Lins'] }],
      visuals: [
        visual('vmap', 'unsupported', 'map'),
        visual('vshape', 'shape', 'shape', { shapeKind: 'oval', valueFields: [] }),
        visual('vslicer', 'slicer', 'slicer', { valueFields: [] }),
      ],
    }],
  };
});

vi.mock('../../../bridge/tauriBridge', async orig => ({
  ...(await orig<typeof import('../../../bridge/tauriBridge')>()),
  isTauriRuntime: () => true,
  openPbipProject: vi.fn(async () => summary),
}));

import { PowerBiImportModal } from '../PowerBiImportModal';
import { useBiStore } from '../../../store/useBiStore';
import { buildExportPages } from '../../../lib/pbipExportPayload';

afterEach(cleanup);

describe('importar .pbip pela tela', () => {
  it('guarda o original e uma baseline idêntica ao payload de exportação', async () => {
    const view = render(<PowerBiImportModal isOpen onClose={() => {}} initialPath="/p/Vendas.pbip" />);
    const apply = await waitFor(() => view.getByRole('button', { name: /carregar|importar para|aplicar/i }));
    fireEvent.click(apply);

    const s = useBiStore.getState();
    expect(s.sourcePbipPath).toBe('/p/Vendas.pbip');
    const page = s.pages[0];
    expect(page.visuals.map(v => v.type)).toEqual(['unsupported', 'shape', 'slicer']);
    expect(page.visuals[0].pbi).toMatchObject({ visualType: 'map', rawText: '{"name":"vmap"}' });
    // Divisória fina não é esticada para a altura mínima de gráfico.
    expect(page.visuals[1].h).toBe(4);

    const [out] = buildExportPages(s.pages, s.filters, s.tables);
    const strip = ({ rawText, baseline, importedVisualIds, pbiVisualType, projections, ...rest }: any) => rest;
    expect(out.importedVisualIds).toEqual(['vmap', 'vshape', 'vslicer']);
    expect({ ...strip(out), visuals: [] }).toEqual(out.baseline);
    for (const v of out.visuals) expect(strip(v)).toEqual(v.baseline);

    // Uma edição muda só o campo editado em relação à baseline.
    useBiStore.getState().updateVisual(page.visuals[0].id, { x: 99 });
    const s2 = useBiStore.getState();
    const moved = buildExportPages(s2.pages, s2.filters, s2.tables)[0].visuals[0] as any;
    const diff = Object.keys(moved.baseline).filter(k => JSON.stringify(moved[k]) !== JSON.stringify(moved.baseline[k]));
    expect(diff).toEqual(['x']);
  });
});
