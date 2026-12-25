/**
 * v0.12 Rodada 3, Frente F: opções puras do ECharts para os gráficos
 * cartesianos (colunas/barras, incl. empilhado, linha/área e combo) —
 * movidas do `switch (visual.type)` dentro do `useMemo` de `VisualCard.tsx`.
 * Mesmo comportamento, só parametrizado (nada de store/contexto aqui).
 */
import { formatCurrency, formatNumber } from '../../../../lib/formatter';
import { activeFormats, buildBarSeriesData } from '../../conditionalFormat/apply';
import type { ConditionalFormat, Visual } from '../../../../types/bi';
import { baseGrid, yAxisValueFormatter, type ChartThemeColors } from './shared';

export type Series = { name: string; data: (number | null)[] };

export interface CartesianBuildParams {
  visual: Visual;
  categories: string[];
  series: Series[];
  colors: string[];
  isYCurrency: boolean;
  currSymbol: string;
  theme: ChartThemeColors;
  baseTooltip: Record<string, unknown>;
  axisCategoryLabel: (val: string, idx?: number) => string;
  isCurrencyField: (field: string) => boolean;
  /** Formatos condicionais ativos do visual (`activeFormats(visual)`); exposto
   * para permitir injeção direta em testes sem montar um `Visual` completo. */
  conditionalFormats?: ConditionalFormat[];
}

function tooltipRowsHtml(
  params: any[],
  theme: ChartThemeColors,
  isYCurrency: boolean,
  isCurrencyField: (field: string) => boolean
): string {
  let html = '';
  params.forEach(p => {
    const formattedVal = isYCurrency || isCurrencyField(p.seriesName) ? formatCurrency(p.value) : formatNumber(p.value);
    html += `<div class="flex justify-between items-center gap-4 text-xs" style="color:${theme.tooltipValueColor}">
      <span style="color:${p.color}">● ${p.seriesName}:</span>
      <span class="font-bold" style="color:${theme.tooltipTitleColor}">${formattedVal}</span>
    </div>`;
  });
  return html;
}

/** `column`/`stacked-column`/`bar`/`stacked-bar`. */
export function buildColumnBarOption(p: CartesianBuildParams): Record<string, unknown> {
  const { visual, categories, series, colors, isYCurrency, currSymbol, theme, baseTooltip, axisCategoryLabel, isCurrencyField } = p;
  const formats = p.conditionalFormats ?? activeFormats(visual);
  const isPercent = visual.type === 'hundred-stacked-column' || visual.type === 'hundred-stacked-bar';
  const isHorizontalBar = visual.type === 'bar' || visual.type === 'stacked-bar' || visual.type === 'hundred-stacked-bar';
  const isStacked = isPercent || visual.type === 'stacked-column' || visual.type === 'stacked-bar';

  // 100% empilhado: cada ponto vira a fatia da categoria (negativos entram
  // pelo valor absoluto no total, para as fatias somarem 100%).
  const totals = categories.map((_, i) => series.reduce((acc, s) => acc + Math.abs(s.data[i] ?? 0), 0));
  const share = (v: number | null | undefined, i: number) => (v == null || !totals[i] ? null : (v / totals[i]) * 100);
  const percentLabel = (v: number) => `${v.toLocaleString('pt-BR', { maximumFractionDigits: 1 })}%`;

  const seriesData = series.map(s => ({
    name: s.name,
    type: 'bar',
    stack: isStacked ? 'total' : undefined,
    data: isPercent
      ? buildBarSeriesData(formats, s.name, s.data).map((item: any, i: number) =>
          item !== null && typeof item === 'object' ? { ...item, value: share(item.value, i) } : share(item, i)
        )
      : buildBarSeriesData(formats, s.name, s.data),
    itemStyle: { borderRadius: isHorizontalBar ? [0, 4, 4, 0] : [4, 4, 0, 0] },
    label: isPercent
      ? {
          show: visual.formatConfig.showDataLabels ?? false,
          position: 'inside',
          fontSize: 10,
          formatter: (p: any) => (p.value === null || p.value === undefined ? '' : percentLabel(p.value)),
        }
      : isHorizontalBar
      ? {
          show: visual.formatConfig.showDataLabels ?? false,
          position: 'right',
          fontSize: 10,
          color: theme.axisColor,
        }
      : {
          show: visual.formatConfig.showDataLabels ?? false,
          position: 'top',
          fontSize: 10,
          color: theme.axisColor,
          textBorderWidth: 0,
          formatter: (p: any) =>
            p.value === null || p.value === undefined
              ? ''
              : isYCurrency
              ? formatCurrency(p.value)
              : p.value >= 1000
              ? `${(p.value / 1000).toFixed(0)}k`
              : p.value,
        },
  }));

  const valueAxis = {
    type: 'value',
    ...(isPercent ? { max: 100 } : {}),
    axisLabel: { fontSize: 10, color: theme.axisColor, formatter: isPercent ? percentLabel : yAxisValueFormatter(isYCurrency, currSymbol) },
    splitLine: { lineStyle: { type: 'dashed', color: theme.splitLineBorderColor } },
  };
  const categoryAxis = {
    type: 'category',
    data: categories,
    axisLabel: { rotate: categories.length > 5 ? 25 : 0, fontSize: 11, color: theme.axisColor, formatter: axisCategoryLabel },
    axisLine: { lineStyle: { color: theme.axisBorderColor } },
  };

  return {
    animation: false,
    color: colors,
    grid: baseGrid,
    tooltip: {
      ...baseTooltip,
      trigger: 'axis',
      axisPointer: { type: 'shadow' },
      formatter: (params: any[]) => {
        if (!params || !params[0]) return '';
        const cat = axisCategoryLabel(params[0].name, params[0].dataIndex);
        const titleHtml = isHorizontalBar
          ? `<div class="font-semibold mb-1" style="color:${theme.tooltipTitleColor}">${cat}</div>`
          : `<div style="font-weight:600;color:${theme.tooltipTitleColor};margin-bottom:4px;">${cat}</div>`;
        if (!isPercent) return titleHtml + tooltipRowsHtml(params, theme, isYCurrency, isCurrencyField);
        // Valor real e a fatia, como no Power BI.
        const rows = params.map(q => {
          const raw = series[q.seriesIndex]?.data[q.dataIndex];
          if (raw == null || q.value == null) return '';
          const value = isYCurrency || isCurrencyField(q.seriesName) ? formatCurrency(raw) : formatNumber(raw);
          return `<div class="text-xs" style="color:${theme.tooltipValueColor}"><span style="color:${q.color}">● ${q.seriesName}:</span> <b>${value}</b> (${percentLabel(q.value)})</div>`;
        });
        return titleHtml + rows.join('');
      },
    },
    ...(isHorizontalBar
      ? {
          xAxis: valueAxis,
          yAxis: {
            type: 'category',
            data: categories,
            inverse: true,
            axisLabel: { fontSize: 11, color: theme.axisColor, formatter: axisCategoryLabel },
            axisLine: { lineStyle: { color: theme.axisBorderColor } },
          },
        }
      : { xAxis: categoryAxis, yAxis: valueAxis }),
    series: seriesData,
  };
}

/** `line`/`area`. */
export function buildLineAreaOption(p: CartesianBuildParams): Record<string, unknown> {
  const { visual, categories, series, colors, isYCurrency, currSymbol, theme, baseTooltip, axisCategoryLabel, isCurrencyField } = p;
  return {
    animation: false,
    color: colors,
    grid: baseGrid,
    tooltip: {
      ...baseTooltip,
      trigger: 'axis',
      formatter: (params: any[]) => {
        if (!params || !params[0]) return '';
        const cat = axisCategoryLabel(params[0].name, params[0].dataIndex);
        return `<div class="font-semibold mb-1" style="color:${theme.tooltipTitleColor}">${cat}</div>` +
          tooltipRowsHtml(params, theme, isYCurrency, isCurrencyField);
      },
    },
    xAxis: {
      type: 'category',
      data: categories,
      axisLabel: { fontSize: 11, color: theme.axisColor, formatter: axisCategoryLabel },
      axisLine: { lineStyle: { color: theme.axisBorderColor } },
    },
    yAxis: {
      type: 'value',
      axisLabel: { fontSize: 10, color: theme.axisColor, formatter: yAxisValueFormatter(isYCurrency, currSymbol) },
      splitLine: { lineStyle: { type: 'dashed', color: theme.splitLineBorderColor } },
    },
    series: series.map(s => ({
      name: s.name,
      type: 'line',
      smooth: true,
      data: s.data,
      areaStyle: visual.type === 'area' ? { opacity: 0.25 } : undefined,
      label: {
        show: visual.formatConfig.showDataLabels ?? false,
        position: 'top',
        fontSize: 10,
        color: theme.axisColor,
      },
    })),
  };
}

/** `combo`. */
export function buildComboOption(p: CartesianBuildParams): Record<string, unknown> {
  const { visual, categories, series, colors, isYCurrency, theme, baseTooltip, axisCategoryLabel } = p;
  return {
    animation: false,
    color: colors,
    grid: baseGrid,
    tooltip: { ...baseTooltip, trigger: 'axis', axisPointer: { type: 'cross' } },
    legend: {
      show: visual.formatConfig.showLegend ?? true,
      bottom: 2,
      textStyle: { fontSize: 11, color: theme.axisColor },
    },
    xAxis: {
      type: 'category',
      data: categories,
      axisLabel: { rotate: categories.length > 5 ? 25 : 0, fontSize: 11, color: theme.axisColor, formatter: axisCategoryLabel },
      axisLine: { lineStyle: { color: theme.axisBorderColor } },
    },
    yAxis: {
      type: 'value',
      axisLabel: { fontSize: 10, color: theme.axisColor, formatter: (v: number) => (isYCurrency ? formatCurrency(v) : formatNumber(v)) },
      splitLine: { lineStyle: { type: 'dashed', color: theme.splitLineBorderColor } },
    },
    series: series.map((s, idx) => ({
      name: s.name,
      type: idx === series.length - 1 && series.length > 1 ? 'line' : 'bar',
      smooth: true,
      data: s.data,
      itemStyle: { borderRadius: [4, 4, 0, 0] },
    })),
  };
}
