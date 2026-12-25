// @vitest-environment jsdom
// SPDX-License-Identifier: 0BSD
import React from 'react';
import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, render } from '@testing-library/react';
import { buildEChartsOption } from '../visuals/chartOptions/buildEChartsOption';
import { ribbonLayout } from '../visuals/chartOptions/ribbon';
import { StaticVisual } from '../visuals/StaticVisuals';
import type { Visual, VisualType } from '../../../types/bi';

const visual = (type: VisualType, extra: Partial<Visual> = {}): Visual => ({
  id: 'v', type, title: 't', x: 0, y: 0, w: 100, h: 100,
  dataConfig: { tableId: 'T', xAxisField: 'c', yAxisFields: ['m'] },
  formatConfig: { showTitle: true },
  ...extra,
});

const option = (type: VisualType, series: { name: string; data: (number | null)[] }[]) =>
  buildEChartsOption({
    visual: visual(type),
    queryResult: { categories: ['a', 'b'], series, rawRows: [] },
    isDarkMode: false,
    currSymbol: 'R$',
    t: { blank: '(Em branco)', uncategorized: '-', noDataToDisplay: '-', value: 'Valor' },
    isCurrencyField: () => false,
  }) as any;

const two = [
  { name: 'x', data: [30, null] },
  { name: 'y', data: [10, 5] },
];

afterEach(cleanup);

describe('100% empilhado', () => {
  it('cada categoria soma 100 e o BLANK continua vazio', () => {
    const o = option('hundred-stacked-column', two);
    expect(o.series.map((s: any) => s.data)).toEqual([[75, null], [25, 100]]);
    expect(o.series.every((s: any) => s.stack === 'total')).toBe(true);
    expect(o.yAxis.max).toBe(100);
    // O tooltip mostra o valor real junto da fatia.
    const html = o.tooltip.formatter([{ name: 'a', dataIndex: 0, seriesIndex: 0, seriesName: 'x', value: 75, color: '#000' }]);
    expect(html).toContain('30');
    expect(html).toContain('75%');
  });

  it('barras usam o eixo horizontal', () => {
    const o = option('hundred-stacked-bar', two);
    expect(o.xAxis.max).toBe(100);
    expect(o.yAxis.data).toEqual(['a', 'b']);
  });
});

describe('faixa de opções', () => {
  it('o maior valor de cada categoria fica no topo', () => {
    expect(ribbonLayout([{ name: 'x', data: [30, 1] }, { name: 'y', data: [10, 5] }], 2)).toEqual([
      [[10, 40], [0, 1]],
      [[0, 10], [1, 6]],
    ]);
  });

  it('desenha a coluna e a faixa até a categoria seguinte; sem valor não desenha', () => {
    const o = option('ribbon', two);
    const api = { coord: ([c, v]: number[]) => [c * 100, 200 - v], size: () => [100, 0] };
    const first = o.series[1].renderItem({ dataIndex: 0 }, api);
    expect(first.children.map((c: any) => c.type)).toEqual(['rect', 'polygon']);
    expect(first.children[0].shape).toEqual({ x: -25, y: 190, width: 50, height: 10 });
    expect(o.series[0].renderItem({ dataIndex: 1 }, api)).toBeUndefined();
    // O clique usa o índice da categoria.
    expect(o.series[0].data.map((d: any) => d.name)).toEqual(['a', 'b']);
  });

  it('com valor negativo mostra colunas em vez de uma pilha errada', () => {
    const o = option('ribbon', [{ name: 'x', data: [-3, 2] }]);
    expect(o.series[0].type).toBe('bar');
    expect(o.series[0].data).toEqual([-3, 2]);
  });
});

describe('visuais sem dados', () => {
  it('não suportado mostra o nome do tipo original', () => {
    const view = render(<StaticVisual visual={visual('unsupported', { pbi: { visualType: 'decompositionTreeVisual' } })} />);
    expect(view.getByRole('note').textContent).toContain('decompositionTreeVisual');
  });

  it('forma e imagem', () => {
    const shape = render(<StaticVisual visual={visual('shape', { pbi: { visualType: 'shape', shapeKind: 'oval', shapeFill: '#118DFF' } })} />);
    expect(shape.getByTestId('static-shape').style.borderRadius).toBe('50%');
    cleanup();
    const img = render(<StaticVisual visual={visual('image', { pbi: { visualType: 'image', imageDataUrl: 'data:image/png;base64,AA==' } })} />);
    expect(img.container.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,AA==');
  });
});
