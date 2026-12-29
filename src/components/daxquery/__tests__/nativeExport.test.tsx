// SPDX-License-Identifier: 0BSD
// @vitest-environment jsdom
// v0.15 Frente N: `<a download>`/Blob não grava nada no webview do Tauri. O
// CSV da consulta DAX e o JSON da biblioteca de UDFs precisam ir pelo diálogo
// nativo + `save_text_file`.
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, cleanup, waitFor } from '@testing-library/react';
import React from 'react';

const bridge = vi.hoisted(() => ({
  pickSaveTextDialog: vi.fn(),
  saveTextFile: vi.fn(),
}));

vi.mock('../../../bridge/tauriBridge', async () => {
  const actual = await vi.importActual<any>('../../../bridge/tauriBridge');
  return {
    ...actual,
    ...bridge,
    isTauriRuntime: () => true,
    daxQueryExecuteNative: vi.fn(async () => ({
      resultSets: [
        {
          columns: [{ name: 'd[Nome, curto]' }, { name: 'T' }],
          rows: [['a "b"', 1.5], [null, 0]],
          displayRows: [['a "b"', '1.5'], ['', '0']],
          rowCount: 2,
          truncated: false,
        },
      ],
      elapsedMs: 1,
      error: null,
    })),
  };
});

import { useBiStore } from '../../../store/useBiStore';
import { DaxQueryView } from '../DaxQueryView';
import { UdfLibraryModal } from '../UdfLibraryModal';

beforeEach(() => {
  bridge.pickSaveTextDialog.mockReset().mockResolvedValue('/saida/arquivo');
  bridge.saveTextFile.mockReset().mockResolvedValue('/saida/arquivo');
  useBiStore.setState({
    daxQueries: [{ id: 'q', title: 'Consulta 1', query: 'EVALUATE d' }],
    activeDaxQueryTabId: 'q',
  } as any);
});
afterEach(() => cleanup());

async function runAndExport() {
  render(<DaxQueryView />);
  fireEvent.click(screen.getByText('Executar'));
  await waitFor(() => expect(screen.getByText('T')).toBeTruthy());
  fireEvent.click(screen.getByTitle('Exportar resultado atual para CSV'));
}

describe('exportações pelo diálogo nativo', () => {
  it('CSV da consulta DAX: cabeçalho e células escapados, BLANK vazio', async () => {
    await runAndExport();
    await waitFor(() => expect(bridge.saveTextFile).toHaveBeenCalledTimes(1));
    expect(bridge.pickSaveTextDialog.mock.calls[0][0]).toMatch(/^dax-query-result-.*\.csv$/);
    expect(bridge.saveTextFile).toHaveBeenCalledWith(
      '/saida/arquivo',
      '"d[Nome, curto]","T"\n"a ""b""","1.5"\n,"0"',
    );
  });

  it('CSV: erro de gravação aparece na tela', async () => {
    bridge.saveTextFile.mockRejectedValue('Permissão negada');
    await runAndExport();
    await waitFor(() => expect(screen.getByText(/Permissão negada/)).toBeTruthy());
  });

  it('CSV: cancelar o diálogo não grava nada', async () => {
    bridge.pickSaveTextDialog.mockResolvedValue(null);
    await runAndExport();
    await waitFor(() => expect(bridge.pickSaveTextDialog).toHaveBeenCalled());
    expect(bridge.saveTextFile).not.toHaveBeenCalled();
  });

  it('JSON da biblioteca de UDFs', async () => {
    render(<UdfLibraryModal isOpen onClose={() => {}} />);
    fireEvent.click(screen.getByText('Exportar JSON'));
    await waitFor(() => expect(bridge.saveTextFile).toHaveBeenCalledTimes(1));
    const [path, content] = bridge.saveTextFile.mock.calls[0];
    expect(path).toBe('/saida/arquivo');
    expect(JSON.parse(content).version).toBe('1.0');
    await waitFor(() => expect(screen.getByText(/exportada com sucesso/)).toBeTruthy());
  });
});
