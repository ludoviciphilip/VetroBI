import { Filter, Page, Table, Visual } from '../types/bi';
import { conditionalFormatsToExportPayload } from './conditionalFormat';
import { ExportPbipPayload } from '../bridge/tauriBridge';

/**
 * Fix (v0.14 lossless .pbip export): pure, testable builder for the
 * `tables` slice of the export payload. Extracted out of
 * `Ribbon.tsx::handleExportPbip` so the metadata carry-through (the real
 * bug: `lineageTag`/`rawTmdl` getting dropped, which made the Rust writer
 * regenerate TMDL from scratch and lose `sourceColumn`/`summarizeBy`/
 * annotations/exact types) has a unit test that doesn't need to render
 * the Ribbon component.
 */
export function buildExportTables(
  tables: Table[],
  mScriptByTableId: Map<string, string>
): ExportPbipPayload['tables'] {
  return tables.map(t => ({
    name: t.name,
    isHidden: t.isHidden,
    mScript: mScriptByTableId.get(t.id) ?? t.sourceConfig?.mScript ?? null,
    columns: t.columns.map(c => ({
      name: c.name,
      dataType: c.dataType,
      formatString: c.format,
      sortByColumn: c.sortByColumn,
      isHidden: c.isHidden,
      isCalculated: c.isCalculated,
      expression: c.expression,
    })),
    calculationGroup: t.calculationGroup,
    // The whole point of this fix: these two must survive from import to
    // export so the Rust writer (`pbi::tmdl_patch`) can patch the original
    // TMDL instead of regenerating it (which dropped sourceColumn,
    // lineageTag, summarizeBy, annotations and exact types).
    lineageTag: t.lineageTag ?? null,
    rawTmdl: t.rawTmdl ?? null,
  }));
}

type ExportPage = ExportPbipPayload['pages'][number];
type ExportVisual = ExportPage['visuals'][number];

export function exportResolvers(tables: Table[]) {
  const resolveTableName = (tableId: string) =>
    tables.find(t => t.id === tableId || t.name === tableId)?.name || tableId;
  // "tableId.Coluna" -> "NomeDaTabela.Coluna" (PBIR entities are table names).
  const qualifyExportField = (field: string) => {
    const dot = field.indexOf('.');
    if (dot <= 0) return field;
    const prefix = field.slice(0, dot);
    const known = tables.some(t => t.id === prefix || t.name === prefix);
    return known ? `${resolveTableName(prefix)}.${field.slice(dot + 1)}` : field;
  };
  const toExportFilters = (list: Filter[]) =>
    list.map(f => ({
      table: resolveTableName(f.tableId),
      column: f.column,
      values: Array.isArray(f.value) ? f.value.map(String) : [String(f.value ?? '')],
    }));
  return { resolveTableName, qualifyExportField, toExportFilters };
}

/** O que o app sabe sobre um visual, no formato do escritor `.pbip` (sem os campos de origem). */
function visualFields(v: Visual, filters: Filter[], tables: Table[]): ExportVisual {
  const { resolveTableName, qualifyExportField, toExportFilters } = exportResolvers(tables);
  const dc = v.dataConfig;
  const mf = dc.matrixFormat;
  const slicer = dc.slicerConfig;
  return {
    id: v.id,
    visualType: v.type,
    title: v.title,
    x: v.x,
    y: v.y,
    w: v.w,
    h: v.h,
    tableId: resolveTableName(dc.tableId),
    xAxisField: dc.xAxisField || null,
    legendField: dc.legendField || null,
    yAxisFields: dc.yAxisFields || [],
    cardColumns: v.formatConfig.cardColumns ?? null,
    slicerMode: slicer?.mode ?? null,
    textContent: v.formatConfig.textContent ?? null,
    actionType: v.formatConfig.actionType ?? null,
    actionTarget: v.formatConfig.actionTargetPageId ?? null,
    showTitle: v.formatConfig.showTitle,
    backgroundColor: v.formatConfig.backgroundColor ?? null,
    borderColor: v.formatConfig.borderColor ?? null,
    filters: toExportFilters(filters.filter(f => f.level === 'visual' && f.visualId === v.id)),
    // Mapped to PBIR query.sortDefinition by the Rust writer.
    sortField: dc.sortField ? qualifyExportField(dc.sortField) : null,
    sortOrder: dc.sortOrder ?? null,
    condFormats: conditionalFormatsToExportPayload(v.formatConfig.conditionalFormats),
    slicerBetweenStart: slicer?.between?.start != null ? String(slicer.between.start) : null,
    slicerBetweenEnd: slicer?.between?.end != null ? String(slicer.between.end) : null,
    slicerRelativeAnchor: slicer?.relative?.anchor ?? null,
    slicerRelativeCount: slicer?.relative?.count ?? null,
    slicerRelativeUnit: slicer?.relative?.unit ?? null,
    slicerRelativeIncludeToday: slicer?.relative?.includeToday ?? null,
    slicerShowSearch: slicer?.showSearch ?? null,
    drillFields: dc.drillFields ?? [],
    matrixRowFields: dc.matrixRowFields ?? [],
    matrixColumnFields: dc.matrixColumnFields ?? [],
    matrixRowSubtotalsEnabled: mf?.rowSubtotalsEnabled ?? null,
    matrixColumnSubtotalsEnabled: mf?.columnSubtotalsEnabled ?? null,
    matrixRowSubtotalsPerLevel: mf?.rowSubtotals ?? [],
    matrixColumnSubtotalsPerLevel: mf?.columnSubtotals ?? [],
    matrixRowSubtotalsPosition: mf?.totalPosition === 'first' ? 'Top' : mf?.totalPosition === 'last' ? 'Bottom' : null,
    matrixSubtotalLabel: mf?.subtotalLabel ?? null,
    matrixRowTotals: mf?.rowTotals ?? null,
    matrixColumnTotals: mf?.columnTotals ?? null,
  };
}

function pageFields(p: Page, filters: Filter[], tables: Table[]): ExportPage {
  const { toExportFilters } = exportResolvers(tables);
  return {
    id: p.id,
    name: p.name,
    width: p.canvasSize?.width || 1280,
    height: p.canvasSize?.height || 720,
    filters: toExportFilters(filters.filter(f => f.level === 'page' && f.visualId === p.id)),
    visuals: [],
  };
}

export function buildExportPages(pages: Page[], filters: Filter[], tables: Table[]): ExportPage[] {
  return pages.map(p => ({
    ...pageFields(p, filters, tables),
    rawText: p.pbi?.rawText ?? null,
    baseline: (p.pbi?.baseline as ExportPage | undefined) ?? null,
    importedVisualIds: p.pbi?.visualIds ?? [],
    visuals: (p.visuals || []).map(v => ({
      ...visualFields(v, filters, tables),
      rawText: v.pbi?.rawText ?? null,
      baseline: (v.pbi?.baseline as ExportVisual | undefined) ?? null,
      pbiVisualType: v.pbi?.visualType ?? null,
      projections: v.pbi?.projections ?? [],
    })),
  }));
}

/**
 * v0.15: fotografa cada página/visual importado logo depois da importação (já
 * normalizado pelo store). O escritor Rust só reescreve o que diferir disto.
 */
export function attachPbiBaselines(pages: Page[], filters: Filter[], tables: Table[]): Page[] {
  return pages.map(p => ({
    ...p,
    pbi: p.pbi && { ...p.pbi, baseline: pageFields(p, filters, tables) },
    visuals: p.visuals.map(v => (v.pbi ? { ...v, pbi: { ...v.pbi, baseline: visualFields(v, filters, tables) } } : v)),
  }));
}
