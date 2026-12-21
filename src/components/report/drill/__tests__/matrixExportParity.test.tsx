// @vitest-environment jsdom
/**
 * v0.14 Rodada 1 (Frente I, docs/V014.md §I): a exportação da matriz
 * (CSV/Excel) usa a MESMA grade (`buildMatrixGrid`) que `HierarchicalMatrix`
 * desenha na tela — este teste prova a paridade: rótulos, subtotais e total
 * geral da tabela exportada batem com o texto renderizado no DOM.
 */
import React from 'react';
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { HierarchicalMatrix } from '../HierarchicalMatrix';
import { buildMatrixGrid } from '../matrixGrid';
import { buildExportFromMatrix } from '../../../../lib/visualExport';
import { COLLAPSED_MATRIX, DrillLevel } from '../../../../lib/drill';
import { MatrixColumnNode, MatrixQueryResult } from '../engineQuery';
import { Visual } from '../../../../types/bi';

afterEach(() => cleanup());

const rowLevels: DrillLevel[] = [
  { field: 'dCategoria.Nome', caption: 'Categoria' },
  { field: 'dRegiao.Nome', caption: 'Regiao' },
];

function baseVisual(matrixFormat?: any): Visual {
  return {
    id: 'mx1',
    type: 'matrix',
    title: 'Matriz',
    x: 0,
    y: 0,
    w: 400,
    h: 300,
    dataConfig: {
      tableId: 'fVendas',
      xAxisField: 'dCategoria.Nome',
      yAxisFields: ['Valor'],
      matrixRowFields: ['dCategoria.Nome', 'dRegiao.Nome'],
      matrixFormat,
    },
    formatConfig: { showTitle: true },
  };
}

/** A (subtotal, expandido) -> Norte (folha), Sul (folha); B igual. Membro em
 * branco em Sul(B) para cobrir a localização "(Em branco)" na exportação. */
function data(): MatrixQueryResult {
  return {
    seriesNames: ['Valor'],
    rows: [
      {
        key: 'A',
        label: 'A',
        values: [15],
        rowTotal: null,
        hasChildren: true,
        expanded: true,
        children: [
          { key: 'Norte', label: 'Norte', values: [10], rowTotal: null, hasChildren: false, expanded: false, children: [] },
          { key: 'Sul', label: 'Sul', values: [5], rowTotal: null, hasChildren: false, expanded: false, children: [] },
        ],
      },
      {
        key: 'B',
        label: 'B',
        values: [150],
        rowTotal: null,
        hasChildren: true,
        expanded: true,
        children: [
          { key: 'Norte', label: 'Norte', values: [100], rowTotal: null, hasChildren: false, expanded: false, children: [] },
          { key: null, label: 'Sem dados', values: [50], rowTotal: null, hasChildren: false, expanded: false, children: [] },
        ],
      },
    ],
    columnTotals: [165],
    grandTotal: 165,
  };
}

const tables: Visual['dataConfig'] extends never ? never : any[] = [];
const measures: any[] = [];

describe('Exportação da matriz: paridade com a tela (v0.14 §I)', () => {
  it('rótulos de nível, subtotais e total geral batem com o texto renderizado', () => {
    const visual = baseVisual();
    const d = data();
    render(
      <HierarchicalMatrix
        visual={visual}
        levels={rowLevels}
        data={d}
        error={null}
        expansion={COLLAPSED_MATRIX}
        onExpansionChange={() => {}}
        isCurrencyField={() => false}
      />
    );
    // DOM: labels visíveis na tela, nesta ordem (A, Norte, Sul, B, Norte, "(Em branco)").
    expect(screen.getByText('A')).toBeTruthy();
    expect(screen.getByText('B')).toBeTruthy();
    expect(screen.getByText('(Em branco)')).toBeTruthy();
    expect(screen.getByText('Total Geral')).toBeTruthy();

    // Exportação: MESMA grade (`buildMatrixGrid`), nunca recalculada à parte.
    const grid = buildMatrixGrid({ visual, levels: rowLevels, columnLevels: [], data: d, tables, measures, totalLabel: 'Total', blankLabel: '(Em branco)' });
    const table = buildExportFromMatrix({
      rowLevelCaptions: rowLevels.map(l => l.caption),
      rows: grid.rows,
      columns: grid.columns,
      columnLeaves: grid.columnLeaves,
      headerRows: grid.headerRows,
      hasPivotColumns: grid.hasPivotColumns,
      rowTotalOf: grid.rowTotalOf,
      grandTotal: grid.grandTotal,
      columnTotals: grid.columnTotals,
      showTotalCol: grid.showTotalCol,
      columnTotalsOn: grid.columnTotalsOn,
      totalColLabel: grid.totalColLabel,
      grandTotalLabel: 'Total Geral',
      lastDepth: grid.lastDepth,
      tables,
      measures,
      primaryYField: 'Valor',
      localizeHeaderLabel: n => (n.key === null ? '(Em branco)' : n.label),
    });

    // 2 colunas de nível ("Categoria", "Regiao") + 1 de valor ("Valor") = 3.
    expect(table.columns.map(c => c.name)).toEqual(['Categoria', 'Regiao', 'Valor']);
    expect(table.rowLevelColumnCount).toBe(2);
    // Linhas: A(subtotal) [Categoria=A, Regiao=null, Valor=15], Norte [A, Norte, 10],
    // Sul [A, Sul, 5], B(subtotal) [B, null, 150], Norte [B, Norte, 100],
    // "(Em branco)" [B, "(Em branco)", 50], Total geral [Total Geral, null, 165].
    expect(table.rows).toEqual([
      ['A', null, 15],
      ['A', 'Norte', 10],
      ['A', 'Sul', 5],
      ['B', null, 150],
      ['B', 'Norte', 100],
      ['B', '(Em branco)', 50],
      ['Total Geral', null, 165],
    ]);
    // Subtotais (A, B) e o Total geral em negrito; as folhas não.
    expect(table.rowMeta.map(m => m.bold)).toEqual([true, false, false, true, false, false, true]);
    expect(table.headerCells).toEqual([]);
    expect(table.headerRowCount).toBe(1);
  });

  it('coluna pivotada (N níveis): cabeçalho "Ano › Mês"-like e célula de mesclagem batem com a tela', () => {
    const columnLevels: DrillLevel[] = [
      { field: 'dAno.Nome', caption: 'Ano' },
      { field: 'dMes.Nome', caption: 'Mes' },
    ];
    const columnHeader: MatrixColumnNode[] = [
      {
        key: '2024',
        label: '2024',
        value: null,
        hasChildren: true,
        expanded: true,
        showSubtotal: false,
        children: [
          { key: 'Jan', label: 'Jan', value: null, hasChildren: false, expanded: false, children: [] },
          { key: 'Fev', label: 'Fev', value: null, hasChildren: false, expanded: false, children: [] },
        ],
      },
    ];
    const visual: Visual = {
      ...baseVisual(),
      dataConfig: {
        ...baseVisual().dataConfig,
        matrixRowFields: ['dCategoria.Nome'],
        matrixColumnFields: ['dAno.Nome', 'dMes.Nome'],
        yAxisFields: ['Valor'],
      },
    };
    const d: MatrixQueryResult = {
      seriesNames: [],
      rows: [{ key: 'A', label: 'A', values: [10, 20], rowTotal: 30, hasChildren: false, expanded: false, children: [] }],
      columnTotals: [10, 20],
      grandTotal: 30,
      columnHeader,
    };
    render(
      <HierarchicalMatrix
        visual={visual}
        levels={[{ field: 'dCategoria.Nome', caption: 'Categoria' }]}
        data={d}
        error={null}
        expansion={COLLAPSED_MATRIX}
        onExpansionChange={() => {}}
        isCurrencyField={() => false}
        columnLevels={columnLevels}
      />
    );
    // DOM mostra "2024" (mesclado por 2 colunas) e "Jan"/"Fev" abaixo.
    expect(screen.getByText('2024')).toBeTruthy();
    expect(screen.getByText('Jan')).toBeTruthy();
    expect(screen.getByText('Fev')).toBeTruthy();

    const grid = buildMatrixGrid({
      visual,
      levels: [{ field: 'dCategoria.Nome', caption: 'Categoria' }],
      columnLevels,
      data: d,
      tables,
      measures,
      totalLabel: 'Total',
      blankLabel: '(Em branco)',
    });
    const table = buildExportFromMatrix({
      rowLevelCaptions: ['Categoria'],
      rows: grid.rows,
      columns: grid.columns,
      columnLeaves: grid.columnLeaves,
      headerRows: grid.headerRows,
      hasPivotColumns: grid.hasPivotColumns,
      rowTotalOf: grid.rowTotalOf,
      grandTotal: grid.grandTotal,
      columnTotals: grid.columnTotals,
      showTotalCol: grid.showTotalCol,
      columnTotalsOn: grid.columnTotalsOn,
      totalColLabel: grid.totalColLabel,
      grandTotalLabel: 'Total Geral',
      lastDepth: grid.lastDepth,
      tables,
      measures,
      primaryYField: 'Valor',
      localizeHeaderLabel: n => (n.key === null ? '(Em branco)' : n.label),
    });

    // CSV: cabeçalho "2024 › Jan" / "2024 › Fev" (ancestral + folha).
    expect(table.columns.map(c => c.name)).toEqual(['Categoria', '2024 › Jan', '2024 › Fev', 'Total']);
    // Excel: 2 linhas de cabeçalho, com "2024" mesclado nas 2 colunas de valor.
    expect(table.headerRowCount).toBe(2);
    expect(table.headerCells).toEqual([
      { rowIdx: 0, colIdx: 0, rowSpan: 1, colSpan: 2, label: '2024' },
      { rowIdx: 1, colIdx: 0, rowSpan: 1, colSpan: 1, label: 'Jan' },
      { rowIdx: 1, colIdx: 1, rowSpan: 1, colSpan: 1, label: 'Fev' },
    ]);
    expect(table.rows).toEqual([
      ['A', 10, 20, 30],
      ['Total Geral', 10, 20, 30],
    ]);
  });
});
