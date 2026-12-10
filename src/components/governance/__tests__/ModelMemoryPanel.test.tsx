// @vitest-environment jsdom
/**
 * @license
 * SPDX-License-Identifier: 0BSD
 */
import React from 'react';
import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup } from '@testing-library/react';

vi.mock('../../../bridge/tauriBridge', () => ({
  isTauriRuntime: () => true,
  modelMemoryReport: vi.fn(async () => ({
    tables: [
      { table: 'dCalendario', rowCount: 1096, columns: [], rowOverheadBytes: 0, estimatedBytes: 200 * 1024 },
      { table: 'fLancamentos', rowCount: 1_200_000, columns: [{ name: 'Valor', colType: 'number', estimatedBytes: 1024 }], rowOverheadBytes: 0, estimatedBytes: 300 * 1024 * 1024 },
    ],
    totalEstimatedBytes: 300 * 1024 * 1024 + 200 * 1024,
    limitBytes: 2 * 1024 * 1024 * 1024,
    overLimit: false,
  })),
}));

import { ModelMemoryPanel, formatBytes } from '../ModelMemoryPanel';

afterEach(cleanup);

describe('ModelMemoryPanel', () => {
  it('formata bytes em unidades legíveis', () => {
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(2048)).toBe('2 KB');
    expect(formatBytes(1.5 * 1024 * 1024)).toBe('1,5 MB');
  });

  it('mostra o total e as tabelas da maior para a menor', async () => {
    render(<ModelMemoryPanel />);
    expect((await screen.findByTestId('model-memory-total')).textContent).toBe('300 MB');
    const names = screen.getAllByText(/^(fLancamentos|dCalendario)$/).map(e => e.textContent);
    expect(names).toEqual(['fLancamentos', 'dCalendario']);
    expect(screen.getByText('1.200.000')).toBeTruthy();
  });
});
