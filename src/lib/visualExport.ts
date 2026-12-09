// v0.13 Rodada 2, Frente D (docs/V013.md §D): monta as colunas/linhas que
// vão para o Rust (`export_visual_csv`/`export_visual_xlsx`) a partir dos
// dados JÁ FILTRADOS E AGREGADOS que o `VisualCard` usa para desenhar o
// visual (categorias+séries da consulta nativa, ou as linhas brutas da
// tabela/matriz). Este arquivo não fala com o Tauri — só decide TIPO e
// FORMATO de cada coluna (número com o formato da medida, data, texto)
// e empilha os valores na ordem das colunas, para o Rust escrever o
// xlsx com `write_number_with_format`/`write_datetime_with_format`.
import { Column, DataType, Measure, Table } from '../types/bi';
import { ExportColumn as BridgeExportColumn } from '../bridge/tauriBridge';
import { FlatRow, ColumnLeaf, HeaderCell } from '../components/report/drill/matrixGrid';
import { MatrixNode } from '../components/report/drill/engineQuery';

export type ExportCellType = 'number' | 'date' | 'text' | 'bool';

export interface ExportTable {
  columns: BridgeExportColumn[];
  rows: unknown[][];
}

/** Formato de número padrão por `Measure.format`, quando a medida não tem
 * `formatString` explícito — usado também para colunas cruas do tipo
 * `currency`/`percentage`/`number`. */
function defaultNumFormat(kind: Measure['format'] | DataType | undefined): string | undefined {
  switch (kind) {
    case 'currency':
      return '#,##0.00';
    case 'percentage':
      return '0.0%';
    case 'integer':
      return '#,##0';
    case 'number':
      return '#,##0.############';
    default:
      return undefined;
  }
}

/** Resolve o tipo/formato de exportação de um campo "Tabela.Coluna" ou
 * "Σ Medida" a partir do modelo. Um campo não encontrado vira texto (não
 * quebra a exportação, só perde o formato especial). */
export function resolveExportColumn(fieldLabel: string, tables: Table[], measures: Measure[]): BridgeExportColumn {
  const bareName = fieldLabel.replace(/^Σ\s*/, '').trim();
  const measure = measures.find(m => m.name.toLowerCase() === bareName.toLowerCase());
  if (measure) {
    return {
      name: fieldLabel,
      dataType: measure.format === 'percentage' || measure.format === 'currency' || measure.format === 'integer' || measure.format === 'number'
        ? 'number'
        : 'text',
      numFormat: measure.formatString || defaultNumFormat(measure.format),
    };
  }
  let column: Column | undefined;
  if (bareName.includes('.')) {
    const [tableRef, colName] = bareName.split('.', 2);
    const table = tables.find(t => t.id === tableRef || t.name === tableRef);
    column = table?.columns.find(c => c.name.toLowerCase() === colName.toLowerCase());
  } else {
    for (const table of tables) {
      column = table.columns.find(c => c.name.toLowerCase() === bareName.toLowerCase());
      if (column) break;
    }
  }
  if (!column) return { name: fieldLabel, dataType: 'text' };
  switch (column.dataType) {
    case 'number':
    case 'currency':
    case 'percentage':
      return { name: fieldLabel, dataType: 'number', numFormat: column.format || defaultNumFormat(column.dataType) };
    case 'date':
      return { name: fieldLabel, dataType: 'date' };
    case 'boolean':
      return { name: fieldLabel, dataType: 'bool' };
    default:
      return { name: fieldLabel, dataType: 'text' };
  }
}

/** Visuais de categoria+série (barra/linha/pizza/rosca/cascata/funil/
 * cartão múltiplo/segmentação/matriz simples de 1 nível): uma linha por
 * categoria, uma coluna por série — exatamente como o visual mostra. */
export function buildExportFromCategorySeries(
  xFieldLabel: string,
  categories: string[],
  series: { name: string; data: (number | null)[] }[],
  tables: Table[],
  measures: Measure[]
): ExportTable {
  const columns: BridgeExportColumn[] = [
    resolveExportColumn(xFieldLabel || 'Categoria', tables, measures),
    ...series.map(s => resolveExportColumn(s.name, tables, measures)),
  ];
  const rows: unknown[][] = categories.map((cat, i) => [cat, ...series.map(s => s.data[i] ?? null)]);
  return { columns, rows };
}

/** Visual tabela/linhas brutas: uma coluna por campo bruto, na ordem em
 * que aparecem nas linhas (já filtradas pelo chamador). */
export function buildExportFromRawRows(
  fieldOrder: string[],
  rows: Record<string, unknown>[],
  tables: Table[],
  measures: Measure[]
): ExportTable {
  const columns = fieldOrder.map(f => resolveExportColumn(f, tables, measures));
  const dataRows = rows.map(r => fieldOrder.map(f => r[f] ?? null));
  return { columns, rows: dataRows };
}

// ---------------------------------------------------------------------------
// v0.14 Rodada 1, Frente I (docs/V014.md §I): exportação da MATRIZ com
// todos os níveis, subtotais e total, como aparece na tela. A grade (linhas
// visíveis, colunas visíveis, cabeçalho multinível) vem de `buildMatrixGrid`
// (`drill/matrixGrid.ts`) — a MESMA função que `HierarchicalMatrix` usa para
// desenhar — para a exportação nunca divergir do que o usuário vê.
// ---------------------------------------------------------------------------

export interface MatrixExportHeaderCell {
  /** Linha do cabeçalho (0 = topo), relativa às colunas de VALOR (depois das de nível de linha). */
  rowIdx: number;
  /** Coluna inicial, relativa às colunas de VALOR (0 = primeira coluna de valor). */
  colIdx: number;
  rowSpan: number;
  colSpan: number;
  label: string;
}

export interface MatrixExportRowMeta {
  /** Profundidade do nível (0 = topo); -1 para a linha de Total geral. */
  level: number;
  /** Subtotal/Total geral: negrito no Excel. */
  bold: boolean;
}

export interface MatrixExportTable extends ExportTable {
  /** Quantas colunas, da esquerda, são os NÍVEIS de linha (sempre texto). */
  rowLevelColumnCount: number;
  /** Metadado por linha de DADOS (mesma ordem de `rows`, inclusive o Total geral). */
  rowMeta: MatrixExportRowMeta[];
  /** Quantas linhas de cabeçalho de coluna (1 quando não há N níveis nas colunas). */
  headerRowCount: number;
  /** Células a mesclar no cabeçalho de colunas (xlsx) — vazio quando não há N níveis nas colunas. */
  headerCells: MatrixExportHeaderCell[];
}

export interface MatrixExportParams {
  /** Captions dos níveis de LINHA (`levels.map(l => l.caption)`), uma coluna de texto cada. */
  rowLevelCaptions: string[];
  rows: FlatRow[];
  columns: { label: string; idx: number; path: unknown[] }[];
  columnLeaves: ColumnLeaf[];
  headerRows: HeaderCell[][];
  hasPivotColumns: boolean;
  rowTotalOf: (n: MatrixNode) => number | null;
  grandTotal: number | null;
  columnTotals: (number | null)[];
  showTotalCol: boolean;
  columnTotalsOn: boolean;
  totalColLabel: string;
  grandTotalLabel: string;
  lastDepth: number;
  tables: Table[];
  measures: Measure[];
  /** Campo (medida) para resolver tipo/formato das colunas de valor: `primaryYField`
   * quando há N níveis nas colunas (1 medida só); `col.label` nos outros casos. */
  primaryYField: string;
  /** Localiza o rótulo de uma célula de cabeçalho — MESMA função usada no render
   * (`localizeNodeLabel`), para nunca divergir (inclusive membro em branco). */
  localizeHeaderLabel: (node: { key: unknown; label: string }) => string;
}

/**
 * Monta a tabela de exportação (CSV/Excel) da matriz hierárquica: uma coluna
 * de texto por NÍVEL de linha, uma coluna numérica por coluna visível (folha
 * ou subtotal de coluna), a coluna "Total" (quando ligada) e a linha "Total
 * geral" (quando ligada) — exatamente como `HierarchicalMatrix` desenha,
 * porque usa a MESMA `rows`/`columns`/`headerRows` (`buildMatrixGrid`).
 */
export function buildExportFromMatrix(params: MatrixExportParams): MatrixExportTable {
  const {
    rowLevelCaptions,
    rows,
    columns,
    columnLeaves,
    headerRows,
    hasPivotColumns,
    rowTotalOf,
    grandTotal,
    columnTotals,
    showTotalCol,
    columnTotalsOn,
    totalColLabel,
    grandTotalLabel,
    lastDepth,
    tables,
    measures,
    primaryYField,
    localizeHeaderLabel,
  } = params;

  const rowLevelCols: BridgeExportColumn[] = rowLevelCaptions.map(cap => ({ name: cap || 'Nível', dataType: 'text' }));

  const fieldForFormat = (col: { label: string }) => (hasPivotColumns ? primaryYField : col.label);
  const valueColHeaderText = (idx: number): string =>
    hasPivotColumns ? columnLeaves[idx].labels.join(' › ') : columns[idx].label;
  const valueCols: BridgeExportColumn[] = columns.map((col, i) => ({
    ...resolveExportColumn(fieldForFormat(col), tables, measures),
    name: valueColHeaderText(i),
  }));
  const totalCol: BridgeExportColumn[] = showTotalCol
    ? [{ ...resolveExportColumn(primaryYField, tables, measures), name: totalColLabel }]
    : [];

  const dataRows: unknown[][] = rows.map(r => {
    const levelCells = rowLevelCaptions.map((_, d) => (d <= r.depth ? r.labels[d] ?? null : null));
    const valueCells = columns.map(col => r.node.values[col.idx] ?? null);
    const totalCell = showTotalCol ? [rowTotalOf(r.node) ?? null] : [];
    return [...levelCells, ...valueCells, ...totalCell];
  });
  const rowMeta: MatrixExportRowMeta[] = rows.map(r => ({ level: r.depth, bold: r.depth < lastDepth }));

  if (columnTotalsOn) {
    const levelCells = rowLevelCaptions.map((_, d) => (d === 0 ? grandTotalLabel : null));
    const valueCells = columns.map(col => columnTotals[col.idx] ?? null);
    const totalCell = showTotalCol ? [grandTotal ?? null] : [];
    dataRows.push([...levelCells, ...valueCells, ...totalCell]);
    rowMeta.push({ level: -1, bold: true });
  }

  const headerCells: MatrixExportHeaderCell[] = [];
  if (hasPivotColumns) {
    headerRows.forEach((cellsRow, rIdx) => {
      let col = 0;
      for (const cell of cellsRow) {
        headerCells.push({ rowIdx: rIdx, colIdx: col, rowSpan: cell.rowSpan, colSpan: cell.colSpan, label: localizeHeaderLabel(cell.node) });
        col += cell.colSpan;
      }
    });
  }

  return {
    columns: [...rowLevelCols, ...valueCols, ...totalCol],
    rows: dataRows,
    rowLevelColumnCount: rowLevelCols.length,
    rowMeta,
    headerRowCount: hasPivotColumns ? headerRows.length : 1,
    headerCells,
  };
}

/** Nome de arquivo seguro a partir do título do visual. */
export function exportFileName(title: string, extension: string): string {
  const safe = (title || 'visual').trim().replace(/[\\/:*?"<>|]+/g, '_').replace(/\s+/g, '_');
  return `${safe || 'visual'}.${extension}`;
}
