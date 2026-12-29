// SPDX-License-Identifier: 0BSD
/**
 * Gráfico de faixa de opções (`ribbonChart`): colunas empilhadas em que, em
 * cada categoria, a série de maior valor fica no topo, com faixas ligando a
 * mesma série entre categorias vizinhas. Desenhado com uma série `custom` por
 * série de dados (um item por categoria, então o clique mantém o `dataIndex`
 * da categoria, como nos outros cartesianos).
 */
import { formatCurrency, formatNumber } from '../../../../lib/formatter';
import { baseGrid, yAxisValueFormatter } from './shared';
import type { CartesianBuildParams, Series } from './cartesian';

/** `[base, topo]` de cada série em cada categoria; `null` sem valor. */
export function ribbonLayout(series: Series[], categoryCount: number): ([number, number] | null)[][] {
  const out: ([number, number] | null)[][] = series.map(() => Array(categoryCount).fill(null));
  for (let c = 0; c < categoryCount; c++) {
    let base = 0;
    series
      .map((s, i) => ({ i, v: s.data[c] }))
      .filter((e): e is { i: number; v: number } => typeof e.v === 'number')
      .sort((a, b) => a.v - b.v)
      .forEach(({ i, v }) => {
        out[i][c] = [base, base + v];
        base += v;
      });
  }
  return out;
}

export function buildRibbonOption(p: CartesianBuildParams): Record<string, unknown> {
  const { visual, categories, series, colors, isYCurrency, currSymbol, theme, baseTooltip, axisCategoryLabel, isCurrencyField } = p;
  const layout = ribbonLayout(series, categories.length);
  const fmt = (name: string, v: number) => (isYCurrency || isCurrencyField(name) ? formatCurrency(v) : formatNumber(v));

  return {
    animation: false,
    color: colors,
    grid: baseGrid,
    legend: { show: visual.formatConfig.showLegend ?? true, bottom: 2, textStyle: { fontSize: 11, color: theme.axisColor } },
    tooltip: {
      ...baseTooltip,
      trigger: 'item',
      formatter: (q: any) =>
        `<div style="font-weight:600;color:${theme.tooltipTitleColor}">${axisCategoryLabel(q.name, q.dataIndex)}</div>` +
        `<div style="color:${theme.tooltipValueColor}">${q.seriesName}: <b>${fmt(q.seriesName, series[q.seriesIndex].data[q.dataIndex] as number)}</b></div>`,
    },
    xAxis: {
      type: 'category',
      data: categories,
      axisLabel: { fontSize: 11, color: theme.axisColor, formatter: axisCategoryLabel },
      axisLine: { lineStyle: { color: theme.axisBorderColor } },
    },
    yAxis: {
      type: 'value',
      min: 0,
      axisLabel: { fontSize: 10, color: theme.axisColor, formatter: yAxisValueFormatter(isYCurrency, currSymbol) },
      splitLine: { lineStyle: { type: 'dashed', color: theme.splitLineBorderColor } },
    },
    series: series.map((s, si) => ({
      name: s.name,
      type: 'custom',
      itemStyle: { color: colors[si % colors.length] },
      encode: { x: 0, y: [1, 2] },
      data: categories.map((name, c) => ({ name, value: [c, ...(layout[si][c] ?? ['-', '-'])] })),
      renderItem: (params: any, api: any) => {
        const c: number = params.dataIndex;
        const seg = layout[si][c];
        if (!seg) return undefined;
        const half = api.size([1, 0])[0] * 0.25;
        const color = colors[si % colors.length];
        const [x, yBase] = api.coord([c, seg[0]]);
        const yTop = api.coord([c, seg[1]])[1];
        const children: unknown[] = [
          { type: 'rect', shape: { x: x - half, y: yTop, width: half * 2, height: yBase - yTop }, style: { fill: color } },
        ];
        const next = layout[si][c + 1];
        if (next) {
          const [nx, nBase] = api.coord([c + 1, next[0]]);
          const nTop = api.coord([c + 1, next[1]])[1];
          children.push({
            type: 'polygon',
            shape: { points: [[x + half, yTop], [nx - half, nTop], [nx - half, nBase], [x + half, yBase]] },
            style: { fill: color, opacity: 0.4 },
          });
        }
        return { type: 'group', children };
      },
    })),
  };
}
