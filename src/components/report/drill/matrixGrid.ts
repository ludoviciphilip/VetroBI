/**
 * v0.14 Rodada 1, Frente I (docs/V014.md §I): monta a ÁRVORE/GRADE da matriz
 * hierárquica em funções PURAS, compartilhadas pela renderização
 * (`HierarchicalMatrix.tsx`) e pela exportação (`visualExport.ts` via
 * `useVisualDrill.tsx`), para as duas nunca divergirem — mesma ordem de
 * linhas/colunas, mesmos rótulos (inclusive membro em branco) e mesma
 * posição de subtotal/total.
 *
 * Extraído de `HierarchicalMatrix.tsx` (v0.10-v0.13): o comportamento é
 * idêntico, só a localização do código mudou (ver testes existentes, que
 * continuam passando sem edição).
 */
import { Visual, Table, Measure } from '../../../types/bi';
import { applyVisualSort, buildVisualSortSpec, VisualSortSpec } from '../../../lib/visualSort';
import { DrillLevel } from '../../../lib/drill';
import { MatrixColumnNode, MatrixNode, MatrixQueryResult } from './engineQuery';

export interface FlatRow {
  node: MatrixNode;
  depth: number;
  path: unknown[];
  /** Rótulo LOCALIZADO (membro em branco já resolvido) de cada nível, da
   * raiz até `depth` — usado pela exportação para preencher as colunas de
   * nível de linha sem recalcular a localização num segundo lugar. */
  labels: string[];
}

export interface ColumnLeaf {
  node: MatrixColumnNode;
  path: unknown[];
  /** Mesma ideia de `FlatRow.labels`, mas para a cadeia de ancestrais da
   * COLUNA (ex.: `["2024", "Jan"]`) — usada no cabeçalho "Ano › Mês" do CSV. */
  labels: string[];
}

export interface HeaderCell {
  node: MatrixColumnNode;
  path: unknown[];
  colSpan: number;
  /** Quantas linhas de cabeçalho esta célula ocupa para baixo (nó recolhido = até o fim). */
  rowSpan: number;
}

/** Ordena os irmãos com as mesmas regras de classificação do visual (cabeçalho/menu "Classificar por"). */
export function sortSiblings(nodes: MatrixNode[], seriesNames: string[], spec: VisualSortSpec): MatrixNode[] {
  if (nodes.length < 2) return nodes;
  const byLabel = new Map(nodes.map(n => [n.label, n]));
  const sorted = applyVisualSort(
    { categories: nodes.map(n => n.label), series: seriesNames.map((name, i) => ({ name, data: nodes.map(n => n.values[i] ?? 0) })) },
    spec
  );
  return sorted.categories.map(c => byLabel.get(c)!).filter(Boolean);
}

/** Achata (DFS) as colunas VISÍVEIS (folha ou subtotal recolhido), e a coluna
 * de SUBTOTAL de um grupo expandido, DEPOIS dos filhos, quando
 * `node.showSubtotal`. O valor dessa coluna extra já está alinhado em
 * `rows[].values`/`columnTotals` pelo motor (mesma ordem desta função) —
 * nunca somado aqui, para contagem distinta e média saírem certas. */
export function flattenVisibleColumns(
  nodes: MatrixColumnNode[],
  subtotalLabel: (n: MatrixColumnNode) => string,
  localizeLabel: (n: { key: unknown; label: string }) => string,
  path: unknown[] = [],
  labels: string[] = []
): ColumnLeaf[] {
  const out: ColumnLeaf[] = [];
  for (const n of nodes) {
    const p = [...path, n.key];
    const lbl = [...labels, localizeLabel(n)];
    if (n.expanded) {
      out.push(...flattenVisibleColumns(n.children, subtotalLabel, localizeLabel, p, lbl));
      if (n.showSubtotal) {
        const subLabel = subtotalLabel(n);
        out.push({ node: { ...n, label: subLabel, hasChildren: false, expanded: false, children: [] }, path: p, labels: [...labels, subLabel] });
      }
    } else {
      out.push({ node: n, path: p, labels: lbl });
    }
  }
  return out;
}

export function countVisibleLeaves(node: MatrixColumnNode): number {
  if (!node.expanded || node.children.length === 0) return 1;
  const childCount = node.children.reduce((s, c) => s + countVisibleLeaves(c), 0);
  // Coluna de subtotal do grupo (+1), quando ligada.
  return (childCount + (node.showSubtotal ? 1 : 0)) || 1;
}

/** Monta, por profundidade, as células de cabeçalho (com colSpan/rowSpan) — mesma técnica de célula mesclada do Power BI Desktop. */
export function buildHeaderRows(
  nodes: MatrixColumnNode[],
  depth: number,
  maxDepth: number,
  path: unknown[],
  rows: HeaderCell[][],
  subtotalLabel: (n: MatrixColumnNode) => string
): void {
  rows[depth] = rows[depth] || [];
  for (const n of nodes) {
    const p = [...path, n.key];
    rows[depth].push({ node: n, path: p, colSpan: countVisibleLeaves(n), rowSpan: n.expanded ? 1 : maxDepth - depth });
    if (n.expanded) {
      buildHeaderRows(n.children, depth + 1, maxDepth, p, rows, subtotalLabel);
      // Cabeçalho "Total <grupo>" ao lado dos filhos, na linha seguinte
      // (mesma posição vertical de uma folha), com rowSpan até o fundo.
      if (n.showSubtotal) {
        rows[depth + 1] = rows[depth + 1] || [];
        rows[depth + 1].push({
          node: { ...n, label: subtotalLabel(n), hasChildren: false, expanded: false, children: [] },
          path: p,
          colSpan: 1,
          rowSpan: maxDepth - (depth + 1),
        });
      }
    }
  }
}

export interface MatrixRowsInput {
  data: MatrixQueryResult | null;
  levels: DrillLevel[];
  seriesNames: string[];
  visual: Visual;
  tables: Table[];
  measures: Measure[];
  rowSubtotalsOn: (depth: number) => boolean;
  rowTotalPosition: 'first' | 'last';
  localizeNodeLabel: (node: { key: unknown; label: string }) => string;
}

/** Achata (DFS) as linhas VISÍVEIS da matriz, com o subtotal de cada grupo
 * expandido na posição configurada (`first`/`last`) — mesma lógica usada
 * pelo `useMemo` de `HierarchicalMatrix` desde a v0.10, agora pura. */
export function buildMatrixRows(input: MatrixRowsInput): FlatRow[] {
  const { data, levels, seriesNames, visual, tables, measures, rowSubtotalsOn, rowTotalPosition, localizeNodeLabel } = input;
  if (!data) return [];
  const dc = visual.dataConfig;
  const base = buildVisualSortSpec(visual, tables, measures);
  const specFor = (depth: number, nodes: MatrixNode[]): VisualSortSpec => {
    const lv = levels[depth];
    const indexKeys = new Map<string, unknown>(nodes.map((n, i) => [n.label, i]));
    return {
      sortField: dc.sortField,
      sortOrder: dc.sortOrder,
      limit: depth === 0 ? dc.limit : undefined,
      categoryFields: [...(base?.categoryFields ?? []), ...levels.map(l => l.field)],
      valueFields: [...(base?.valueFields ?? dc.yAxisFields ?? []), ...seriesNames],
      categorySortKeys: depth === 0 && !lv?.datePart ? base?.categorySortKeys : indexKeys,
    };
  };
  const out: FlatRow[] = [];
  const walk = (nodes: MatrixNode[], depth: number, path: unknown[], labels: string[]) => {
    for (const n of sortSiblings(nodes, seriesNames, specFor(depth, nodes))) {
      const p = [...path, n.key];
      const lbl = [...labels, localizeNodeLabel(n)];
      if (!n.expanded) {
        // Recolhido: única representação do grupo, sempre visível.
        out.push({ node: n, depth, path: p, labels: lbl });
        continue;
      }
      const pushSubtotal = () => {
        if (rowSubtotalsOn(depth)) out.push({ node: n, depth, path: p, labels: lbl });
      };
      if (rowTotalPosition === 'first') pushSubtotal();
      walk(n.children, depth + 1, p, lbl);
      if (rowTotalPosition === 'last') pushSubtotal();
    }
  };
  walk(data.rows, 0, [], []);
  return out;
}

function sumNullable(vals: (number | null | undefined)[]): number | null {
  let acc = 0;
  let any = false;
  for (const v of vals) {
    if (v !== null && v !== undefined && Number.isFinite(v)) {
      acc += v;
      any = true;
    }
  }
  return any ? acc : null;
}

export interface MatrixGridOptions {
  visual: Visual;
  levels: DrillLevel[];
  columnLevels: DrillLevel[];
  data: MatrixQueryResult | null;
  tables: Table[];
  measures: Measure[];
  /** `mt.total` (rótulo padrão de subtotal, ex. "Total"). */
  totalLabel: string;
  /** `mt.blank` (rótulo do membro em branco). */
  blankLabel: string;
}

export interface MatrixGrid {
  hasPivotColumns: boolean;
  seriesNames: string[];
  columns: { label: string; idx: number; path: unknown[] }[];
  columnLeaves: ColumnLeaf[];
  headerRows: HeaderCell[][];
  rows: FlatRow[];
  rowTotalOf: (n: MatrixNode) => number | null;
  grandTotal: number | null;
  columnTotals: (number | null)[];
  /** Rótulo da coluna "Total" (prefixo de subtotal configurável, padrão "Total"). */
  totalColLabel: string;
  showTotalCol: boolean;
  rowTotalsOn: boolean;
  columnTotalsOn: boolean;
  lastDepth: number;
}

/**
 * Monta a grade INTEIRA da matriz (linhas visíveis com subtotais, colunas
 * visíveis com subtotal de coluna, cabeçalho multinível, total de linha e
 * total geral) — chamada tanto por `HierarchicalMatrix` (desenha) quanto
 * pela exportação (`buildExportFromMatrix` em `visualExport.ts`, via
 * `useVisualDrill.tsx`), com os MESMOS `visual`/`data`/`levels` — garante
 * que a planilha exportada bate com o que a tela mostra.
 */
export function buildMatrixGrid(opts: MatrixGridOptions): MatrixGrid {
  const { visual, levels, columnLevels, data, tables, measures, totalLabel, blankLabel } = opts;
  const dc = visual.dataConfig;
  const mf = dc.matrixFormat;
  const localizeNodeLabel = (node: { key: unknown; label: string }): string => (node.key === null ? blankLabel : node.label);
  const hasPivotColumns = columnLevels.length > 1 && Boolean(data?.columnHeader);
  const seriesNames = data?.seriesNames ?? [];
  const hasLegend = Boolean(dc.legendField) && !hasPivotColumns;
  const totalColLabel = mf?.subtotalLabel?.trim() || totalLabel;
  const subtotalColumnLabel = (n: MatrixColumnNode) => `${totalColLabel} ${localizeNodeLabel(n)}`;

  const columnLeaves: ColumnLeaf[] = hasPivotColumns
    ? flattenVisibleColumns(data!.columnHeader!, subtotalColumnLabel, localizeNodeLabel)
    : [];
  const headerRows: HeaderCell[][] = [];
  if (hasPivotColumns) buildHeaderRows(data!.columnHeader!, 0, columnLevels.length, [], headerRows, subtotalColumnLabel);

  const columns = hasPivotColumns
    ? columnLeaves.map((leaf, idx) => ({ label: leaf.node.label, idx, path: leaf.path }))
    : seriesNames.map((name, idx) => ({ label: name, idx, path: [] as unknown[] }));

  const rowSubtotalsMasterOn = mf?.rowSubtotalsEnabled !== false;
  const rowSubtotalsOn = (depth: number) => rowSubtotalsMasterOn && (mf?.rowSubtotals?.[depth] ?? true) !== false;
  const rowTotalPosition: 'first' | 'last' = mf?.totalPosition ?? 'first';

  const rows = buildMatrixRows({ data, levels, seriesNames, visual, tables, measures, rowSubtotalsOn, rowTotalPosition, localizeNodeLabel });

  const rowTotalsOn = mf?.rowTotals !== false;
  const columnTotalsOn = mf?.columnTotals !== false;
  const showTotalCol = rowTotalsOn && (hasPivotColumns ? true : seriesNames.length > 1);
  const rowTotalOf = (n: MatrixNode): number | null => (hasLegend || hasPivotColumns ? n.rowTotal ?? null : sumNullable(n.values));
  const grandTotal: number | null = hasLegend || hasPivotColumns ? data?.grandTotal ?? null : sumNullable(data?.columnTotals ?? []);

  return {
    hasPivotColumns,
    seriesNames,
    columns,
    columnLeaves,
    headerRows,
    rows,
    rowTotalOf,
    grandTotal,
    columnTotals: data?.columnTotals ?? [],
    totalColLabel,
    showTotalCol,
    rowTotalsOn,
    columnTotalsOn,
    lastDepth: levels.length - 1,
  };
}
