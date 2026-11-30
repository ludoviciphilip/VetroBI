import React, { useMemo, useState, useRef, useCallback, useEffect } from 'react';
import ReactECharts from 'echarts-for-react';
import {
  Pin,
  Download,
  Trash2,
  Maximize2,
  Minimize2,
  Table as TableIcon,
  BarChart3,
  Filter,
  Layers,
  GripVertical,
  Target,
  ArrowLeft,
  ArrowRight,
  Calculator,
  ChevronRight,
  ChevronDown,
  ArrowUp,
  ArrowDown,
  ArrowUpDown,
  Bookmark as BookmarkIcon,
} from 'lucide-react';
import { Visual, Filter as BiFilter } from '../../types/bi';
import { useBiStore } from '../../store/useBiStore';
import { formatValue, formatCurrency, formatNumber, formatPercent, getCurrencySymbol } from '../../lib/formatter';
import { isTauriRuntime, queryVisualNative, queryTableNative, queryScatterNative, NativeVisualQueryResult, NativeTableQueryResult, NativeScatterQueryResult } from '../../bridge/tauriBridge';
import { ErrorBoundary } from '../shared/ErrorBoundary';
import { VisualCalculationModal } from '../modals/VisualCalculationModal';
import { useTranslation } from '../../i18n';
import { getEffectiveCanvasSize } from '../../lib/canvasPresets';
import { applyVisualSort, buildVisualSortSpec, fieldMatches, sortCategoryLabelsWithKeys, CategorySeriesData } from '../../lib/visualSort';
import { VisualSortMenu } from './VisualSortMenu';
import { SlicerBody } from './slicer';
import {
  sortMenuKind,
  getSortableFields,
  getEffectiveSort,
  patchForField,
  patchForOrder,
  patchForHeaderClick,
} from './visualSortOptions';
import { getFieldFormat, cellStyleFromFormat, buildBarSeriesData, resolverFromRows, resolverFromSeries, activeFormats, styleForTotalCell } from './conditionalFormat/apply';
import { FormattedCell } from './conditionalFormat/FormattedCell';
import {
  NO_DATA_PLACEHOLDER,
  isBlankKey,
  labelForKey,
  filterValueForKey,
  displayCategoryLabel,
  filterValueForCategoryLabel,
} from './blankMember';
import { resolveTooltipPage, buildTemporaryFilters, useTooltipHover, TooltipPopover } from './tooltipPage';
import { useVisualDrill } from './drill';
import { toNativeFilters } from './drill/engineQuery';
import type { DrillFilterSpec } from '../../lib/drill';

export interface SnapGuide {
  orientation: 'v' | 'h';
  position: number;
}

interface VisualCardProps {
  visual: Visual;
  isSelected: boolean;
  isMultiSelected?: boolean;
  onSelect: (id: string, additive?: boolean) => void;
  onSnapGuidesChange?: (guides: SnapGuide[]) => void;
  isMobile?: boolean;
  /** Filtros temporários injetados pela miniatura de uma página de dica de ferramenta (nunca gravados no store). */
  extraFilters?: BiFilter[];
  /** v0.10 Rodada 2 (seams F↔G): idem, via o mecanismo de drill (ancestrais + nível/caminho do ponto). */
  extraDrillFilters?: DrillFilterSpec[];
  /** Renderização dentro do popover de dica de ferramenta: sem interação e sem dica própria (evita recursão). */
  isTooltipPreview?: boolean;
}

const nativeQueryCache = new Map<string, NativeVisualQueryResult>();

function formatCompactDisplay(val: number, isCurr: boolean, currSymbol: string): string {
  const abs = Math.abs(val);
  const sign = val < 0 ? '-' : '';
  let scaled = abs;
  let suffix = '';
  if (abs >= 1_000_000_000) {
    scaled = abs / 1_000_000_000;
    suffix = ' Bi';
  } else if (abs >= 1_000_000) {
    scaled = abs / 1_000_000;
    suffix = ' Mi';
  } else if (abs >= 1_000) {
    scaled = abs / 1_000;
    suffix = ' Mil';
  } else {
    return isCurr ? formatCurrency(val) : formatNumber(val);
  }
  const numStr = scaled.toLocaleString('pt-BR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  return isCurr ? `${sign}${currSymbol} ${numStr}${suffix}` : `${sign}${numStr}${suffix}`;
}

export const VisualCard: React.FC<VisualCardProps> = React.memo(({ visual, isSelected, isMultiSelected, onSelect, onSnapGuidesChange, isMobile, extraFilters, extraDrillFilters, isTooltipPreview }) => {
  const cardRef = useRef<HTMLDivElement>(null);
  const didDragMoveRef = useRef(false);
  const storeFilters = useBiStore(s => s.filters);
  // Filtros temporários do popover de dica de ferramenta (categoria/legenda do ponto sob o mouse)
  // se somam aos filtros normais só para esta instância, sem tocar no store.
  const filters = useMemo(
    () => (extraFilters && extraFilters.length ? [...storeFilters, ...extraFilters] : storeFilters),
    [storeFilters, extraFilters]
  );
  const pages = useBiStore(s => s.pages);
  const tables = useBiStore(s => s.tables);
  const measures = useBiStore(s => s.measures);
  const setCrossFilter = useBiStore(s => s.setCrossFilter);
  const updateSlicerSelection = useBiStore(s => s.setSlicerSelection);
  const updateVisual = useBiStore(s => s.updateVisual);
  const moveVisualsDelta = useBiStore(s => s.moveVisualsDelta);
  const deleteVisual = useBiStore(s => s.deleteVisual);
  const pinVisualToDashboard = useBiStore(s => s.pinVisualToDashboard);
  const activePageId = useBiStore(s => s.activePageId);
  const executeDrillthrough = useBiStore(s => s.executeDrillthrough);
  const canvasZoom = useBiStore(s => s.canvasZoom);
  const activePalette = useBiStore(s => s.activePalette);
  const gridSize = useBiStore(s => s.gridSize);
  const snapToGrid = useBiStore(s => s.snapToGrid);
  const isDarkMode = useBiStore(s => s.isDarkMode);
  const dataVersion = useBiStore(s => s.dataVersion);

  const { t, language, currency } = useTranslation();
  const currSymbol = getCurrencySymbol(currency);

  const [isFocused, setIsFocused] = useState(false);
  const [showRawTable, setShowRawTable] = useState(false);
  const [isDragging, setIsDragging] = useState(false);
  const [isVisualCalcModalOpen, setIsVisualCalcModalOpen] = useState(false);
  const [expandedMatrixRows, setExpandedMatrixRows] = useState<Record<string, boolean>>({});

  // Currency Field Detection
  const isCurrencyField = (fieldName: string): boolean => {
    if (!fieldName) return false;
    const lower = fieldName.toLowerCase();
    if (
      lower.includes('valor') ||
      lower.includes('preco') ||
      lower.includes('preço') ||
      lower.includes('receita') ||
      lower.includes('faturamento') ||
      lower.includes('custo') ||
      lower.includes('lucro') ||
      lower.includes('ticket') ||
      lower.includes('salario') ||
      lower.includes('pagamento') ||
      lower.includes('price') ||
      lower.includes('revenue') ||
      lower.includes('cost') ||
      lower.includes('profit') ||
      lower.includes('salary') ||
      lower.includes('payment') ||
      lower.includes('precio') ||
      lower.includes('ingreso') ||
      lower.includes('sueldo') ||
      (lower.includes('total') && !lower.includes('qtd') && !lower.includes('quantidade') && !lower.includes('count'))
    ) {
      return true;
    }
    const currentTableObj = tables.find(t => t.id === visual.dataConfig.tableId || t.name === visual.dataConfig.tableId);
    const colObj = currentTableObj?.columns.find(c => c.name.toLowerCase() === lower);
    if (colObj?.dataType === 'currency') return true;
    const measureObj = measures.find(m => m.name.toLowerCase() === lower);
    if (measureObj?.format === 'currency') return true;
    return false;
  };

  // Mouse Drag to move visual (or multi-selected group) freely within canvas (DOM-driven at 60fps, commits on mouseup)
  const handleMouseDownDrag = (e: React.MouseEvent) => {
    if (e.button !== 0 || isFocused || isMobile) return;
    // Don't drag if clicking buttons, inputs, selects, or tables
    const targetEl = e.target as HTMLElement;
    if (targetEl.closest('button') || targetEl.closest('input') || targetEl.closest('select') || targetEl.closest('table')) {
      return;
    }
    e.preventDefault();
    e.stopPropagation();

    const stateSnap = useBiStore.getState();
    const additive = e.shiftKey || e.ctrlKey || e.metaKey;
    const currentlySelected = stateSnap.selectedVisualIds;
    const isAlreadyInSelection = currentlySelected.includes(visual.id);

    if (!additive && !isAlreadyInSelection) {
      onSelect(visual.id, false);
    }

    didDragMoveRef.current = false;
    const dragGroupIds = !additive && isAlreadyInSelection && currentlySelected.length > 1
      ? currentlySelected
      : [visual.id];
    const dragGroupSet = new Set(dragGroupIds);

    const activePage = stateSnap.pages.find(p => p.id === activePageId);
    const { width: canvasWidth, height: canvasHeight } = getEffectiveCanvasSize(activePage);
    const allVisuals = activePage?.visuals || [];
    const siblingVisuals = allVisuals.filter(v => !dragGroupSet.has(v.id));

    const groupElements = dragGroupIds
      .map(id => document.querySelector<HTMLElement>(`[data-visual-id="${id}"]`))
      .filter((el): el is HTMLElement => Boolean(el));

    // Precompute Snap Guide reference lines from sibling edges/centers + canvas center
    const xRefs: number[] = [canvasWidth / 2];
    const yRefs: number[] = [canvasHeight / 2];
    for (const s of siblingVisuals) {
      xRefs.push(s.x, s.x + s.w / 2, s.x + s.w);
      yRefs.push(s.y, s.y + s.h / 2, s.y + s.h);
    }

    setIsDragging(true);
    document.body.style.cursor = 'grabbing';
    document.body.style.userSelect = 'none';

    const startX = e.clientX;
    const startY = e.clientY;
    const origX = visual.x;
    const origY = visual.y;
    let lastDx = 0;
    let lastDy = 0;
    let lastGuidesKey = '';
    let rafId: number | null = null;
    const zoomScale = Math.max(0.2, (canvasZoom || 100) / 100);
    const gridStep = snapToGrid ? (gridSize || 10) : 1;
    const SNAP_THRESHOLD = 6;

    const findBestSnap = (
      anchors: number[], // [edgeStart, center, edgeEnd] relative to rawPos: [0, w/2, w]
      rawPos: number,
      refs: number[]
    ): { snappedPos: number; guidePos: number | null } => {
      let bestDist = SNAP_THRESHOLD + 1;
      let bestOffset = 0;
      let bestGuide: number | null = null;
      for (const offset of anchors) {
        const edge = rawPos + offset;
        for (const ref of refs) {
          const dist = Math.abs(edge - ref);
          if (dist < bestDist) {
            bestDist = dist;
            bestOffset = ref - offset;
            bestGuide = ref;
          }
        }
      }
      if (bestGuide !== null) {
        return { snappedPos: Math.round(bestOffset), guidePos: Math.round(bestGuide) };
      }
      return { snappedPos: Math.round(rawPos), guidePos: null };
    };

    const onMouseMove = (moveEvent: MouseEvent) => {
      const pxDist = Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY);
      if (pxDist > 3) {
        didDragMoveRef.current = true;
      }

      const deltaX = (moveEvent.clientX - startX) / zoomScale;
      const deltaY = (moveEvent.clientY - startY) / zoomScale;
      const rawX = origX + deltaX;
      const rawY = origY + deltaY;

      let targetX: number;
      let targetY: number;
      const activeGuides: SnapGuide[] = [];

      if (!moveEvent.altKey && dragGroupIds.length === 1) {
        const snapX = findBestSnap([0, visual.w / 2, visual.w], rawX, xRefs);
        const snapY = findBestSnap([0, visual.h / 2, visual.h], rawY, yRefs);

        if (snapX.guidePos !== null) {
          targetX = snapX.snappedPos;
          activeGuides.push({ orientation: 'v', position: snapX.guidePos });
        } else {
          targetX = Math.round(rawX / gridStep) * gridStep;
        }

        if (snapY.guidePos !== null) {
          targetY = snapY.snappedPos;
          activeGuides.push({ orientation: 'h', position: snapY.guidePos });
        } else {
          targetY = Math.round(rawY / gridStep) * gridStep;
        }
      } else {
        const step = moveEvent.altKey ? 1 : gridStep;
        targetX = Math.round(rawX / step) * step;
        targetY = Math.round(rawY / step) * step;
      }

      const clampedX = Math.max(0, Math.min(Math.max(0, canvasWidth - visual.w), targetX));
      const clampedY = Math.max(0, Math.min(Math.max(0, canvasHeight - visual.h), targetY));
      lastDx = clampedX - origX;
      lastDy = clampedY - origY;

      const guidesKey = activeGuides.map(g => `${g.orientation}:${g.position}`).join('|');
      if (guidesKey !== lastGuidesKey) {
        lastGuidesKey = guidesKey;
        onSnapGuidesChange?.(activeGuides);
      }

      if (rafId !== null) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        for (const el of groupElements) {
          el.style.transform = `translate3d(${lastDx}px, ${lastDy}px, 0)`;
        }
        if (groupElements.length === 0 && cardRef.current) {
          cardRef.current.style.transform = `translate3d(${lastDx}px, ${lastDy}px, 0)`;
        }
        rafId = null;
      });
    };

    const onMouseUp = () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      for (const el of groupElements) {
        el.style.transform = '';
      }
      if (cardRef.current) {
        cardRef.current.style.transform = '';
      }
      if (lastGuidesKey !== '') {
        onSnapGuidesChange?.([]);
      }
      setIsDragging(false);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      window.removeEventListener('mousemove', onMouseMove);
      window.removeEventListener('mouseup', onMouseUp);
      if (lastDx !== 0 || lastDy !== 0) {
        if (dragGroupIds.length > 1) {
          moveVisualsDelta(dragGroupIds, lastDx, lastDy);
        } else {
          updateVisual(visual.id, { x: origX + lastDx, y: origY + lastDy });
        }
      }
    };

    window.addEventListener('mousemove', onMouseMove);
    window.addEventListener('mouseup', onMouseUp);
  };

  // Mouse drag to resize visual (DOM-driven at 60fps, commits to store on mouseup)
  const handleMouseDownResize = (e: React.MouseEvent) => {
    if (e.button !== 0 || isMobile) return;
    e.preventDefault();
    e.stopPropagation();

    const activePage = useBiStore.getState().pages.find(p => p.id === activePageId);
    const { width: canvasWidth, height: canvasHeight } = getEffectiveCanvasSize(activePage);
    const zoomScale = Math.max(0.2, (canvasZoom || 100) / 100);
    const step = snapToGrid ? (gridSize || 10) : 10;

    const startX = e.clientX;
    const startY = e.clientY;
    const origW = visual.w;
    const origH = visual.h;
    let lastW = origW;
    let lastH = origH;
    let rafId: number | null = null;

    const onMouseMove = (moveEvent: MouseEvent) => {
      const deltaW = (moveEvent.clientX - startX) / zoomScale;
      const deltaH = (moveEvent.clientY - startY) / zoomScale;
      lastW = Math.max(160, Math.min(canvasWidth - visual.x, Math.round((origW + deltaW) / step) * step));
      lastH = Math.max(100, Math.min(canvasHeight - visual.y, Math.round((origH + deltaH) / step) * step));
      if (rafId !== null) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        if (cardRef.current) {
          cardRef.current.style.width = `${lastW}px`;
          cardRef.current.style.height = `${lastH}px`;
        }
        rafId = null;
      });
    };

    const onMouseUp = () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      window.removeEventListener('mousemove', onMouseMove);
      window.removeEventListener('mouseup', onMouseUp);
      if (lastW !== origW || lastH !== origH) {
        updateVisual(visual.id, { w: lastW, h: lastH });
      }
    };

    window.addEventListener('mousemove', onMouseMove);
    window.addEventListener('mouseup', onMouseUp);
  };

  // v0.12 Rodada 2 Frente D2: todo visual (exceto botão-de-ação/caixa-de-texto)
  // tem um caminho nativo (Rust) — `queryError` agora vem só de uma falha real
  // na consulta nativa, nunca de um fallback TS (que saiu com `globalDataEngine`).
  const [queryError, setQueryError] = useState<string | null>(null);
  const emptyQueryResult = useMemo(
    () => ({ categories: [] as string[], series: [] as { name: string; data: (number | null)[] }[] }),
    []
  );

  const supportsNativeRustQuery =
    isTauriRuntime() &&
    visual.type !== 'action-button' &&
    visual.type !== 'textbox' &&
    visual.type !== 'table' &&
    visual.type !== 'scatter';

  // v0.10 Frente G: drill-down hierárquico (gráficos) e matriz com N níveis.
  const drill = useVisualDrill(visual, filters, {
    onShowTable: () => setShowRawTable(true),
    onDrillthrough: (field, value) => setDrillPop({ field, value }),
    extraDrillFilters,
  });

  const nativeCacheKey = useMemo(() => {
    if (!supportsNativeRustQuery) return '';
    // Sort/limit are applied client-side after the native query, so they don't invalidate it.
    const { sortField: _sf, sortOrder: _so, limit: _lim, ...nativeDc } = visual.dataConfig;
    return `${dataVersion}|${tables.length}:${measures.length}|${visual.id}|${visual.type}|${JSON.stringify(nativeDc)}|${JSON.stringify(filters)}`;
  }, [supportsNativeRustQuery, dataVersion, tables.length, measures.length, visual.id, visual.type, visual.dataConfig, filters]);

  const [asyncNativeResult, setAsyncNativeResult] = useState<NativeVisualQueryResult | null>(() =>
    nativeCacheKey ? nativeQueryCache.get(nativeCacheKey) ?? null : null
  );

  useEffect(() => {
    if (!supportsNativeRustQuery || !nativeCacheKey) return;
    const cached = nativeQueryCache.get(nativeCacheKey);
    if (cached) {
      setAsyncNativeResult(cached);
      setQueryError(null);
      return;
    }

    let cancelled = false;
    // v0.12 (membro em branco): reusa `toNativeFilters` (mesma conversão da
    // tabela/scatter nesta tela, agora também troca o sentinela "Sem dados"
    // de volta para `null` — ver `blankMember.ts`) em vez de duplicar a
    // lógica aqui com um `values` sem essa troca.
    const nativeFilters = toNativeFilters(filters);

    queryVisualNative({
      visualId: visual.id,
      visualType: visual.type,
      tableId: visual.dataConfig.tableId,
      xAxisField: visual.dataConfig.xAxisField,
      legendField: visual.dataConfig.legendField,
      yAxisFields: visual.dataConfig.yAxisFields || [],
      aggregation: visual.dataConfig.aggregation,
      filters: nativeFilters,
      // v0.11 Rodada 2, Frente E: evaluated in Rust over this request's own
      // categories/series grid — see `dax::visual_calcs::formula`.
      visualCalculations: (visual.dataConfig.visualCalculations || visual.visualCalculations || [])
        .filter(c => c.name && c.formula)
        .map(c => ({ name: c.name, formula: c.formula })),
    })
      .then(res => {
        if (cancelled) return;
        if (nativeQueryCache.size >= 250) nativeQueryCache.clear();
        nativeQueryCache.set(nativeCacheKey, res);
        setAsyncNativeResult(res);
        setQueryError(null);
        useBiStore.getState().recordPerformanceMetric({
          visualId: visual.id,
          visualTitle: visual.title,
          queryTimeMs: res.queryTimeMs,
          renderTimeMs: 0,
          rowCount: res.categories.length,
        });
      })
      .catch((err: any) => {
        if (cancelled) return;
        setAsyncNativeResult(null);
        setQueryError(err?.message || String(err));
      });

    return () => {
      cancelled = true;
    };
  }, [supportsNativeRustQuery, nativeCacheKey]);

  // ===========================================================================
  // v0.11 Rodada 2, Frente E: native "table" query — paginated (offset/limit),
  // never loads `table.rows` (the 5.000-row preview). Total row + min/max for
  // conditional-formatting gradients come from the engine over ALL rows.
  // ===========================================================================
  const NATIVE_TABLE_PAGE_SIZE = 50;
  const [tableOffset, setTableOffset] = useState(0);
  const [nativeTableResult, setNativeTableResult] = useState<NativeTableQueryResult | null>(null);
  const tableSourceTable = useMemo(
    () => tables.find(t => t.id === visual.dataConfig.tableId),
    [tables, visual.dataConfig.tableId]
  );
  // Mirrors the previous TS table render, which only ever showed the first 6
  // raw columns (`Object.keys(row).slice(0, 6)`).
  const tableRawFields = useMemo(
    () => (tableSourceTable?.columns || []).slice(0, 6).map(c => c.name),
    [tableSourceTable]
  );

  useEffect(() => {
    setTableOffset(0);
    setNativeTableResult(null);
  }, [visual.id, visual.dataConfig.tableId, visual.dataConfig.sortField, visual.dataConfig.sortOrder, visual.dataConfig.limit, filters, dataVersion]);

  useEffect(() => {
    if (visual.type !== 'table' || !isTauriRuntime() || tableRawFields.length === 0) return;
    let cancelled = false;
    const sortMeta = tableSourceTable?.columns.find(c => fieldMatches(c.name, visual.dataConfig.sortField));
    queryTableNative({
      tableId: visual.dataConfig.tableId,
      rawFields: tableRawFields,
      filters: toNativeFilters(filters),
      sortField: visual.dataConfig.sortField,
      sortByColumn: sortMeta?.sortByColumn,
      sortOrder: visual.dataConfig.sortOrder === 'desc' ? 'desc' : 'asc',
      topN: visual.dataConfig.limit || 0,
      offset: tableOffset,
      limit: NATIVE_TABLE_PAGE_SIZE,
    })
      .then(res => {
        if (!cancelled) setNativeTableResult(res);
      })
      .catch(() => {
        // Mantém o resultado anterior; a UI mostra "carregando" enquanto nulo.
      });
    return () => {
      cancelled = true;
    };
  }, [
    visual.type,
    visual.id,
    visual.dataConfig.tableId,
    visual.dataConfig.sortField,
    visual.dataConfig.sortOrder,
    visual.dataConfig.limit,
    tableRawFields,
    tableSourceTable,
    filters,
    tableOffset,
  ]);

  // ===========================================================================
  // v0.11 Rodada 2, Frente E: native "scatter" query — Power-BI-style
  // deterministic point sampling (default ~3.500 points, `sampled` tells the
  // UI to show an honest "mostrando N de M pontos" warning instead of
  // silently dropping data).
  // ===========================================================================
  const [nativeScatterResult, setNativeScatterResult] = useState<NativeScatterQueryResult | null>(null);

  useEffect(() => {
    if (visual.type !== 'scatter' || !isTauriRuntime()) return;
    const xField = visual.dataConfig.xAxisField;
    const yField = visual.dataConfig.yAxisFields?.[0];
    if (!xField || !yField) return;
    let cancelled = false;
    setNativeScatterResult(null);
    queryScatterNative({
      tableId: visual.dataConfig.tableId,
      detailField: visual.dataConfig.legendField || xField,
      xField,
      yField,
      legendField: visual.dataConfig.legendField,
      aggregation: visual.dataConfig.aggregation,
      filters: toNativeFilters(filters),
    })
      .then(res => {
        if (!cancelled) setNativeScatterResult(res);
      })
      .catch(() => {
        // Mantém o resultado anterior.
      });
    return () => {
      cancelled = true;
    };
  }, [
    visual.type,
    visual.id,
    visual.dataConfig.tableId,
    visual.dataConfig.xAxisField,
    visual.dataConfig.yAxisFields,
    visual.dataConfig.legendField,
    visual.dataConfig.aggregation,
    filters,
    dataVersion,
  ]);

  // ===========================================================================
  // v0.12 Rodada 2 Frente D2: linhas BRUTAS (raw rows) para o overlay "Ver como
  // tabela" (drill menu) e para exportar CSV — sem equivalente em
  // `NativeVisualQueryResult` (que só tem categorias/séries agregadas), então
  // é uma consulta nativa própria (`query_table_native`, igual à usada pelo
  // visual "table"), com as primeiras colunas da tabela de origem. Só roda
  // enquanto o overlay está aberto (não a cada render do gráfico).
  // ===========================================================================
  const [rawTableResult, setRawTableResult] = useState<NativeTableQueryResult | null>(null);
  useEffect(() => {
    if (!showRawTable || !isTauriRuntime()) {
      setRawTableResult(null);
      return;
    }
    const srcTable = tables.find(t => t.id === visual.dataConfig.tableId);
    const rawFields = (srcTable?.columns || []).slice(0, 7).map(c => c.name);
    if (rawFields.length === 0) {
      setRawTableResult(null);
      return;
    }
    let cancelled = false;
    queryTableNative({
      tableId: visual.dataConfig.tableId,
      rawFields,
      filters: toNativeFilters(filters),
      sortOrder: 'asc',
      topN: 0,
      offset: 0,
      limit: 30,
    })
      .then(res => {
        if (!cancelled) setRawTableResult(res);
      })
      .catch(() => {
        if (!cancelled) setRawTableResult(null);
      });
    return () => {
      cancelled = true;
    };
  }, [showRawTable, visual.id, visual.dataConfig.tableId, filters, dataVersion, tables]);

  const rawRows = useMemo(() => {
    if (!rawTableResult) return [] as Record<string, any>[];
    const cols = rawTableResult.columns;
    return rawTableResult.rows.map(r => Object.fromEntries(cols.map((c, i) => [c, r.values[i]])));
  }, [rawTableResult]);

  /** Busca linhas brutas na hora (export CSV) — mesma consulta de `rawRows`, sob demanda. */
  const fetchRawRowsForExport = useCallback(async (): Promise<Record<string, any>[]> => {
    const srcTable = tables.find(t => t.id === visual.dataConfig.tableId);
    const rawFields = (srcTable?.columns || []).slice(0, 7).map(c => c.name);
    if (rawFields.length === 0) return [];
    try {
      const res = await queryTableNative({
        tableId: visual.dataConfig.tableId,
        rawFields,
        filters: toNativeFilters(filters),
        sortOrder: 'asc',
        topN: 0,
        offset: 0,
        limit: 5000,
      });
      return res.rows.map(r => Object.fromEntries(res.columns.map((c, i) => [c, r.values[i]])));
    } catch {
      return [];
    }
  }, [tables, visual.dataConfig.tableId, filters]);

  // v0.12 Rodada 2 Frente D2: a matriz "antiga" (1 nível de linha com
  // `drillFields` legado, sem `matrixFields` N-níveis — ver `drill.renderMatrix`
  // acima, que cobre o caso com hierarquia real) expande uma linha mostrando as
  // linhas-filhas num campo de drill; antes avaliava isso com `globalDataEngine`
  // na hora do render — agora é uma consulta nativa, cacheada por categoria-pai.
  const [expandedMatrixChildRows, setExpandedMatrixChildRows] = useState<Record<string, NativeVisualQueryResult | null>>({});
  useEffect(() => {
    if (visual.type !== 'matrix') return;
    const childField = visual.dataConfig.drillFields?.[0];
    if (!childField) return;
    const expandedCats = Object.keys(expandedMatrixRows).filter(k => expandedMatrixRows[k]);
    const toFetch = expandedCats.filter(cat => !(cat in expandedMatrixChildRows));
    if (toFetch.length === 0) return;
    let cancelled = false;
    const rawParent = visual.dataConfig.xAxisField || '';
    const [pTbl, pCol] = rawParent.includes('.') ? rawParent.split('.', 2) : [visual.dataConfig.tableId, rawParent];
    const childSortField =
      visual.dataConfig.sortField && fieldMatches(visual.dataConfig.sortField, rawParent) ? childField : visual.dataConfig.sortField;
    toFetch.forEach(parentCat => {
      const parentFilter: BiFilter = {
        id: `__matrix_expand_${visual.id}`,
        level: 'visual',
        tableId: pTbl,
        column: pCol,
        operator: 'equals',
        value: parentCat,
      };
      queryVisualNative({
        visualId: `${visual.id}__child_${parentCat}`,
        visualType: visual.type,
        tableId: visual.dataConfig.tableId,
        xAxisField: childField,
        legendField: visual.dataConfig.legendField,
        yAxisFields: visual.dataConfig.yAxisFields || [],
        aggregation: visual.dataConfig.aggregation,
        filters: toNativeFilters([...filters, parentFilter]),
      })
        .then(res => {
          if (cancelled) return;
          void childSortField;
          setExpandedMatrixChildRows(prev => ({ ...prev, [parentCat]: res }));
        })
        .catch(() => {
          if (!cancelled) setExpandedMatrixChildRows(prev => ({ ...prev, [parentCat]: null }));
        });
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [visual.type, visual.id, visual.dataConfig.drillFields, visual.dataConfig.xAxisField, visual.dataConfig.tableId, visual.dataConfig.legendField, visual.dataConfig.yAxisFields, visual.dataConfig.aggregation, expandedMatrixRows, filters]);

  const queryResult = useMemo(() => {
    if (visual.type === 'action-button' || visual.type === 'textbox') {
      return { ...emptyQueryResult, rawRows: [] as Record<string, any>[] };
    }
    if (drill.chartResult) return { ...emptyQueryResult, ...drill.chartResult, rawRows };
    if (supportsNativeRustQuery && asyncNativeResult) {
      // The native engine returns categories unsorted and without TopN; apply the
      // exact same shared sort (+ limit after sort) as the JS QueryPlanner.
      // v0.12 blank-protocol: `categoryKeys` (typed, `null` = membro em
      // branco) is carried through sort/limit IN LOCKSTEP with
      // `categories`/`series` (same permutation, never re-derived from the
      // label), so every consumer below can keep deciding "em branco" by
      // KEY instead of by matching the rendered text.
      let nativeData: CategorySeriesData = {
        categories: asyncNativeResult.categories,
        series: asyncNativeResult.series,
        categoryKeys: asyncNativeResult.categoryKeys,
      };
      if (visual.type === 'slicer') {
        const slicerSpec = buildVisualSortSpec(visual, tables, measures);
        const sorted = sortCategoryLabelsWithKeys(
          nativeData.categories,
          nativeData.categoryKeys,
          visual.dataConfig.sortOrder === 'desc' ? 'desc' : 'asc',
          slicerSpec?.categorySortKeys
        );
        nativeData = { ...nativeData, categories: sorted.labels, categoryKeys: sorted.categoryKeys };
      } else if (sortMenuKind(visual) === 'fields' && visual.dataConfig.xAxisField) {
        const spec = buildVisualSortSpec(visual, tables, measures);
        if (spec) nativeData = applyVisualSort(nativeData, spec);
      }
      return {
        categories: nativeData.categories,
        series: nativeData.series,
        categoryKeys: nativeData.categoryKeys,
        legendKeys: asyncNativeResult.legendKeys,
        summaryValue: asyncNativeResult.summaryValue ?? undefined,
        queryTimeMs: asyncNativeResult.queryTimeMs,
        rawRows,
      };
    }
    return { ...emptyQueryResult, rawRows };
  }, [supportsNativeRustQuery, asyncNativeResult, emptyQueryResult, rawRows, visual, tables, measures, drill.chartResult]);

  // "Classificar por" — shared by the header "..." menu and table/matrix header clicks
  const sortKind = sortMenuKind(visual);
  const sortableFields = useMemo(
    () => (sortKind === 'fields' ? getSortableFields(visual, queryResult) : []),
    [sortKind, visual, queryResult]
  );
  const effectiveSort = getEffectiveSort(visual, sortableFields);
  const applySortPatch = useCallback(
    (patch: Partial<Visual['dataConfig']>) => {
      updateVisual(visual.id, { dataConfig: { ...visual.dataConfig, ...patch } });
    },
    [updateVisual, visual.id, visual.dataConfig]
  );
  const isSortedBy = (field: string) =>
    !!visual.dataConfig.sortField && (visual.dataConfig.sortField === field || fieldMatches(visual.dataConfig.sortField, field));
  const renderSortArrow = (field: string) => {
    if (!isSortedBy(field)) {
      return <ArrowUpDown className="w-3 h-3 opacity-0 group-hover/th:opacity-40 shrink-0" aria-hidden />;
    }
    return visual.dataConfig.sortOrder === 'desc' ? (
      <ArrowDown className="w-3 h-3 text-amber-600 dark:text-amber-400 shrink-0" aria-label="decrescente" />
    ) : (
      <ArrowUp className="w-3 h-3 text-amber-600 dark:text-amber-400 shrink-0" aria-label="crescente" />
    );
  };
  const ariaSortFor = (field: string): 'ascending' | 'descending' | 'none' =>
    isSortedBy(field) ? (visual.dataConfig.sortOrder === 'desc' ? 'descending' : 'ascending') : 'none';

  const [drillPop, setDrillPop] = useState<{
    field: string;
    value: any;
  } | null>(null);

  // Available destination pages for drillthrough (only resolved while popover is open)
  const targetPages = useMemo(() => {
    if (!drillPop) return [];
    return useBiStore.getState().pages.filter(p => p.id !== activePageId);
  }, [drillPop, activePageId]);

  // Handle cross-filtering & drill-through prompt when user clicks on a chart data point
  const onChartClick = useCallback((params: any) => {
    if (!params) return;
    if (drill.handlePointClick(params)) return;
    const catName = params.name || params.data?.name;
    // v0.12 blank-protocol: decide "em branco" pela CHAVE TIPADA
    // (`categoryKeys[dataIndex]`, `null` = membro em branco), nunca pelo
    // TEXTO do rótulo — uma categoria real chamada "Sem dados" tem uma
    // chave própria (ela mesma), não `null`, e filtra normalmente. Sem
    // chave disponível (resposta antiga/caminho sem chave), cai no texto
    // bruto (`catName`), NUNCA tratado como em branco.
    const catKey: unknown = Array.isArray(params.dataIndex)
      ? undefined
      : (queryResult as { categoryKeys?: unknown[][] }).categoryKeys?.[params.dataIndex]?.[0];
    const placeholderCandidate = catKey === undefined ? catName : undefined;
    if (placeholderCandidate === NO_DATA_PLACEHOLDER) return;
    if (catName && visual.dataConfig.xAxisField) {
      const filterValue = catKey !== undefined ? filterValueForKey(catName, catKey) : filterValueForCategoryLabel(catName);
      setCrossFilter(visual.dataConfig.tableId, visual.dataConfig.xAxisField, filterValue);
      setDrillPop({
        field: visual.dataConfig.xAxisField,
        value: filterValue,
      });
    }
  }, [visual.dataConfig.tableId, visual.dataConfig.xAxisField, setCrossFilter, drill.handlePointClick, queryResult]);

  // Report Page Tooltip (v0.10 Rodada 2, frente F): resolve a página de dica
  // (Padrão/Página do relatório/Automático) e, no hover, abre um popover com
  // essa página renderizada em miniatura, filtrada pelo ponto sob o mouse.
  const resolvedTooltipPage = useMemo(
    () => (isTooltipPreview ? null : resolveTooltipPage(visual, pages)),
    [isTooltipPreview, visual.formatConfig?.tooltip, visual.dataConfig, pages]
  );
  const { popover: tooltipPopover, show: showTooltipHover, hide: hideTooltipHover } = useTooltipHover(150);

  const onChartMouseOver = useCallback((params: any) => {
    if (!resolvedTooltipPage || !params) return;
    const catRaw = params.name ?? params.data?.name;
    const categoryValue = typeof catRaw === 'string' || typeof catRaw === 'number' ? catRaw : undefined;
    // Legenda só é um filtro válido quando o visual de fato separa séries por ela.
    const legendValue = visual.dataConfig.legendField && queryResult.series.length > 1 ? params.seriesName : undefined;
    // v0.10 Rodada 2 (seams F↔G): quando o visual tem hierarquia de drill, o filtro
    // temporário usa o nível atual + todo o drillPath (`resolveHoverDrillFilters`),
    // nunca o `xAxisField` cru — senão um ponto "2024 Trim 1" expandido filtraria
    // errado pelo rótulo concatenado. Sem hierarquia, mantém o Filter simples de antes.
    const hoverDrillFilters = drill.resolveHoverDrillFilters(catRaw);
    const tempFilters = buildTemporaryFilters(visual.dataConfig.tableId, {
      categoryField: hoverDrillFilters.length > 0 ? undefined : visual.dataConfig.xAxisField,
      categoryValue: hoverDrillFilters.length > 0 ? undefined : categoryValue,
      legendField: visual.dataConfig.legendField,
      legendValue,
    });
    const nativeEvent = params.event?.event as MouseEvent | undefined;
    showTooltipHover({
      pageId: resolvedTooltipPage.id,
      filters: tempFilters,
      drillFilters: hoverDrillFilters,
      anchor: { x: nativeEvent?.clientX ?? 0, y: nativeEvent?.clientY ?? 0 },
    });
  }, [resolvedTooltipPage, visual.dataConfig, queryResult.series.length, showTooltipHover, drill.resolveHoverDrillFilters]);

  const onChartMouseOut = useCallback(() => {
    hideTooltipHover();
  }, [hideTooltipHover]);

  const onEvents = useMemo(() => ({
    click: onChartClick,
    mouseover: onChartMouseOver,
    mouseout: onChartMouseOut,
    contextmenu: drill.handleContextMenu,
  }), [onChartClick, onChartMouseOver, onChartMouseOut, drill.handleContextMenu]);

  // Célula de tabela/matriz sob o mouse abre a mesma dica de página (debounce de 150ms).
  // `field` por padrão é o eixo X (linha da matriz); tabelas simples passam a própria coluna.
  const onCellMouseEnter = useCallback(
    (e: React.MouseEvent, categoryValue: unknown, legendValue?: unknown, field: string | undefined = visual.dataConfig.xAxisField) => {
      if (!resolvedTooltipPage) return;
      const tempFilters = buildTemporaryFilters(visual.dataConfig.tableId, {
        categoryField: field,
        categoryValue,
        legendField: visual.dataConfig.legendField,
        legendValue,
      });
      showTooltipHover({
        pageId: resolvedTooltipPage.id,
        filters: tempFilters,
        anchor: { x: e.clientX, y: e.clientY },
      });
    },
    [resolvedTooltipPage, visual.dataConfig, showTooltipHover]
  );
  const onCellMouseLeave = useCallback(() => hideTooltipHover(), [hideTooltipHover]);
  // v0.10 Rodada 2 (seams F↔G): a matriz hierárquica não tinha dica de página —
  // o hover numa linha filtra pelo caminho INTEIRO (todos os níveis acima), via
  // o mecanismo de drill (`drill.renderMatrix`'s onRowHover já traz os filtros prontos).
  const onMatrixRowHover = useCallback(
    (e: React.MouseEvent, drillFilters: DrillFilterSpec[]) => {
      if (!resolvedTooltipPage) return;
      showTooltipHover({
        pageId: resolvedTooltipPage.id,
        filters: [],
        drillFilters,
        anchor: { x: e.clientX, y: e.clientY },
      });
    },
    [resolvedTooltipPage, showTooltipHover]
  );
  const tooltipPopoverPage = tooltipPopover ? pages.find(p => p.id === tooltipPopover.pageId) : undefined;

  // Build ECharts Options based on visual.type
  const echartsOption = useMemo(() => {
    const { categories, series } = queryResult;
    const colors = visual.formatConfig.colorPalette || activePalette || [
      '#f59e0b', '#3b82f6', '#10b981', '#8b5cf6', '#ec4899', '#06b6d4', '#64748b'
    ];

    // v0.12 blank-protocol: eixo de categoria — decide "em branco" pela
    // CHAVE tipada (`queryResult.categoryKeys[idx]`, `null` = membro em
    // branco) quando disponível (índice do ECharts = índice em
    // `categories`/`categoryKeys`, sempre a mesma permutação — ver o
    // `useMemo` de `queryResult`); sem chave (resposta antiga/caminho sem
    // chave), cai no texto (sinal fraco, nunca confunde um dado real com o
    // membro em branco quando a chave existe). `categories` nunca muda
    // (usada intacta para clique/filtro/ordenação).
    const categoryKeysForAxis = (queryResult as { categoryKeys?: unknown[][] }).categoryKeys;
    const axisCategoryLabel = (val: string, idx?: number) => {
      const key = idx !== undefined ? categoryKeysForAxis?.[idx]?.[0] : undefined;
      return key !== undefined ? labelForKey(val, key, t.matrix.blank) : displayCategoryLabel(val, t.matrix.blank);
    };

    const isYCurrency = isCurrencyField(visual.dataConfig.yAxisFields?.[0] || '');

    const axisColor = isDarkMode ? '#94a3b8' : '#64748b';
    const axisBorderColor = isDarkMode ? '#334155' : '#cbd5e1';
    const splitLineBorderColor = isDarkMode ? '#1e293b' : '#f1f5f9';
    const tooltipTitleColor = isDarkMode ? '#f8fafc' : '#1e293b';
    const tooltipValueColor = isDarkMode ? '#cbd5e1' : '#475569';
    const baseTooltip = {
      backgroundColor: isDarkMode ? '#0f172a' : '#ffffff',
      borderColor: isDarkMode ? '#334155' : '#e2e8f0',
      borderWidth: 1,
      textStyle: { color: tooltipTitleColor, fontSize: 12 },
      transitionDuration: 0,
      confine: true,
      extraCssText: 'pointer-events: none;',
    };

    const baseGrid = {
      top: 30,
      left: 50,
      right: 25,
      bottom: 35,
      containLabel: true,
    };

    switch (visual.type) {
      case 'column':
      case 'stacked-column':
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
              let html = `<div style="font-weight:600;color:${tooltipTitleColor};margin-bottom:4px;">${cat}</div>`;
              params.forEach(p => {
                const formattedVal = isYCurrency || isCurrencyField(p.seriesName) ? formatCurrency(p.value) : formatNumber(p.value);
                html += `<div class="flex justify-between items-center gap-4 text-xs" style="color:${tooltipValueColor}">
                  <span style="color:${p.color}">● ${p.seriesName}:</span>
                  <span class="font-bold" style="color:${tooltipTitleColor}">${formattedVal}</span>
                </div>`;
              });
              return html;
            },
          },
          xAxis: {
            type: 'category',
            data: categories,
            axisLabel: { rotate: categories.length > 5 ? 25 : 0, fontSize: 11, color: axisColor, formatter: axisCategoryLabel },
            axisLine: { lineStyle: { color: axisBorderColor } },
          },
          yAxis: {
            type: 'value',
            axisLabel: {
              fontSize: 10,
              color: axisColor,
              formatter: (v: number) => (isYCurrency ? (v >= 1000 ? `${currSymbol} ${(v / 1000).toFixed(0)}k` : `${currSymbol} ${v}`) : (v >= 1000 ? `${(v / 1000).toFixed(0)}k` : v)),
            },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
          },
          series: series.map(s => ({
            name: s.name,
            type: 'bar',
            stack: visual.type === 'stacked-column' ? 'total' : undefined,
            data: buildBarSeriesData(activeFormats(visual), s.name, s.data),
            itemStyle: { borderRadius: [4, 4, 0, 0] },
            label: {
              show: visual.formatConfig.showDataLabels ?? false,
              position: 'top',
              fontSize: 10,
              color: axisColor,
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
          })),
        };

      case 'bar':
      case 'stacked-bar':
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
              let html = `<div class="font-semibold mb-1" style="color:${tooltipTitleColor}">${cat}</div>`;
              params.forEach(p => {
                const formattedVal = isYCurrency || isCurrencyField(p.seriesName) ? formatCurrency(p.value) : formatNumber(p.value);
                html += `<div class="flex justify-between items-center gap-4 text-xs" style="color:${tooltipValueColor}">
                  <span style="color:${p.color}">● ${p.seriesName}:</span>
                  <span class="font-bold" style="color:${tooltipTitleColor}">${formattedVal}</span>
                </div>`;
              });
              return html;
            },
          },
          xAxis: {
            type: 'value',
            axisLabel: {
              fontSize: 10,
              color: axisColor,
              formatter: (v: number) => (isYCurrency ? (v >= 1000 ? `${currSymbol} ${(v / 1000).toFixed(0)}k` : `${currSymbol} ${v}`) : (v >= 1000 ? `${(v / 1000).toFixed(0)}k` : v)),
            },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
          },
          yAxis: {
            type: 'category',
            data: categories,
            // First (top-ranked) category at the top, as in Power BI.
            inverse: true,
            axisLabel: { fontSize: 11, color: axisColor, formatter: axisCategoryLabel },
            axisLine: { lineStyle: { color: axisBorderColor } },
          },
          series: series.map(s => ({
            name: s.name,
            type: 'bar',
            stack: visual.type === 'stacked-bar' ? 'total' : undefined,
            data: buildBarSeriesData(activeFormats(visual), s.name, s.data),
            itemStyle: { borderRadius: [0, 4, 4, 0] },
            label: {
              show: visual.formatConfig.showDataLabels ?? false,
              position: 'right',
              fontSize: 10,
              color: axisColor,
            },
          })),
        };

      case 'line':
      case 'area':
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
              let html = `<div class="font-semibold mb-1" style="color:${tooltipTitleColor}">${cat}</div>`;
              params.forEach(p => {
                 const formattedVal = isYCurrency || isCurrencyField(p.seriesName) ? formatCurrency(p.value) : formatNumber(p.value);
                 html += `<div class="flex justify-between items-center gap-4 text-xs" style="color:${tooltipValueColor}">
                   <span style="color:${p.color}">● ${p.seriesName}:</span>
                   <span class="font-bold" style="color:${tooltipTitleColor}">${formattedVal}</span>
                 </div>`;
              });
              return html;
            },
          },
          xAxis: {
            type: 'category',
            data: categories,
            axisLabel: { fontSize: 11, color: axisColor, formatter: axisCategoryLabel },
            axisLine: { lineStyle: { color: axisBorderColor } },
          },
          yAxis: {
            type: 'value',
            axisLabel: {
              fontSize: 10,
              color: axisColor,
              formatter: (v: number) => (isYCurrency ? (v >= 1000 ? `${currSymbol} ${(v / 1000).toFixed(0)}k` : `${currSymbol} ${v}`) : (v >= 1000 ? `${(v / 1000).toFixed(0)}k` : v)),
            },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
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
              color: axisColor,
            },
          })),
        };

      case 'pie':
      case 'donut': {
        const rawPieData = categories.map((cat, i) => {
          const rawVal = series[0]?.data[i] ?? 0;
          const numVal = typeof rawVal === 'number' && !isNaN(rawVal) ? rawVal : Number(rawVal) || 0;
          return {
            name: cat || t.common.uncategorized,
            value: Math.abs(numVal), // Magnitude for geometric sector angles and percentage shares
            rawValue: numVal,        // Original signed value preserved for tooltips and labels
          };
        });

        // Filter out zero slices if there are non-zero slices, preventing clutter and overlapping labels
        const hasNonZero = rawPieData.some(p => p.value > 0);
        const nonZeroSlices = hasNonZero ? rawPieData.filter(p => p.value > 0) : rawPieData;
        const pieData = nonZeroSlices.length > 0
          ? nonZeroSlices
          : [{ name: NO_DATA_PLACEHOLDER, value: 0, rawValue: 0 }];

        // Find measure or column format
        const yFieldName = visual.dataConfig.yAxisFields?.[0] || '';
        const activeMeasure = measures.find(
          m => m.name.toLowerCase() === yFieldName.toLowerCase() || `Σ ${m.name}`.toLowerCase() === yFieldName.toLowerCase()
        );

        const formatVal = (val: number): string => {
          if (visual.formatConfig.displayUnits === 'auto') {
            const isCurr = activeMeasure?.format === 'currency' || isYCurrency || isCurrencyField(yFieldName);
            return formatCompactDisplay(val, isCurr, currSymbol);
          }
          if (activeMeasure) {
            if (activeMeasure.formatString) {
              return formatValue(val, activeMeasure.formatString);
            }
            if (activeMeasure.format === 'currency') return formatCurrency(val);
            if (activeMeasure.format === 'percentage') return formatPercent(val);
            if (activeMeasure.format === 'integer') return formatNumber(Math.round(val));
            if (activeMeasure.format === 'number') return formatNumber(val);
          }
          if (isYCurrency || isCurrencyField(yFieldName)) {
            return formatCurrency(val);
          }
          return formatNumber(val);
        };

        const donutTotal = hasNonZero
          ? nonZeroSlices.reduce((acc, item) => acc + item.rawValue, 0)
          : 0;

        return {
          animation: true,
          animationDuration: 0,
          animationDurationUpdate: 0,
          stateAnimation: { duration: 0 },
          color: colors,
          ...(visual.type === 'donut' && hasNonZero
            ? {
                title: {
                  text: formatVal(donutTotal),
                  left: 'center',
                  top: (visual.formatConfig.showLegend ?? true) ? '40%' : '46%',
                  textStyle: {
                    fontSize: 15,
                    fontWeight: 'bold',
                    color: tooltipTitleColor,
                  },
                },
              }
            : {}),
          tooltip: {
            ...baseTooltip,
            trigger: 'item',
            formatter: (p: any) => {
              if (p.name === NO_DATA_PLACEHOLDER) {
                return `<div style="font-weight:600;color:${axisColor};padding:2px 4px;">${t.visualCard.noDataToDisplay}</div>`;
              }
              const displayName = displayCategoryLabel(p.name, t.matrix.blank);
              const actualVal = p.data?.rawValue !== undefined ? p.data.rawValue : p.value;
              const valStr = formatVal(actualVal);
              const percentStr = typeof p.percent === 'number' ? `${p.percent.toFixed(1)}%` : '';
              return `<div style="font-weight:600;color:${tooltipTitleColor};margin-bottom:2px;">${displayName}</div>
                      <div style="font-size:12px;color:${tooltipValueColor};">${t.common.value}: <b style="color:${tooltipTitleColor};">${valStr}</b> ${percentStr ? `(${percentStr})` : ''}</div>`;
            },
          },
          legend: {
            show: visual.formatConfig.showLegend ?? true,
            type: 'scroll',
            bottom: 4,
            left: 'center',
            itemWidth: 10,
            itemHeight: 10,
            textStyle: { fontSize: 11, color: axisColor },
            pageIconSize: 10,
            pageTextStyle: { fontSize: 10, color: axisColor },
            // v0.12 (membro em branco): a legenda usa os mesmos `name` das
            // séries/fatias — troca o sentinela do motor pela tradução ativa
            // em vez de mostrar "Sem dados" cru (ou o placeholder interno,
            // que nunca aparece aqui pois a fatia única de "sem dados" não
            // entra na legenda por série real).
            formatter: (name: string) => displayCategoryLabel(name, t.matrix.blank),
          },
          series: [
            {
              name: visual.title || (visual.type === 'donut' ? 'Gráfico de Rosca' : 'Gráfico de Pizza'),
              type: 'pie',
              radius: visual.type === 'donut' ? ['45%', '72%'] : '68%',
              center: ['50%', (visual.formatConfig.showLegend ?? true) ? '44%' : '50%'],
              avoidLabelOverlap: true,
              itemStyle: {
                borderRadius: visual.type === 'donut' ? 4 : 2,
                borderColor: isDarkMode ? '#1e293b' : '#ffffff',
                borderWidth: 2,
              },
              label: {
                show: visual.formatConfig.showDataLabels ?? true,
                formatter: (p: any) => {
                  if (p.name === NO_DATA_PLACEHOLDER) return '';
                  const displayName = displayCategoryLabel(p.name, t.matrix.blank);
                  const actualVal = p.data?.rawValue !== undefined ? p.data.rawValue : p.value;
                  const percentStr = typeof p.percent === 'number' ? `${p.percent.toFixed(1)}%` : '';
                  const compactVal = formatCompactDisplay(actualVal, isYCurrency || isCurrencyField(yFieldName) || activeMeasure?.format === 'currency', currSymbol);
                  return percentStr ? `${displayName}: ${compactVal} (${percentStr})` : `${displayName}: ${compactVal}`;
                },
                fontSize: 10,
                color: axisColor,
              },
              labelLine: {
                show: visual.formatConfig.showDataLabels ?? true,
                length: 8,
                length2: 8,
              },
              data: pieData,
            },
          ],
        };
      }

      case 'treemap': {
        const treeData = categories.map((cat, i) => ({
          name: cat,
          value: series[0]?.data[i] ?? 0,
        }));
        return {
          animation: false,
          color: colors,
          tooltip: {
            ...baseTooltip,
            formatter: (p: any) => {
              const valStr = isYCurrency ? formatCurrency(p.value) : formatNumber(p.value);
              return `${p.name}: ${valStr}`;
            },
          },
          series: [
            {
              type: 'treemap',
              data: treeData,
              roam: false,
              label: {
                show: true,
                formatter: (p: any) => {
                  const valStr = isYCurrency ? formatCurrency(p.value) : p.value;
                  return `${p.name}\n${valStr}`;
                },
              },
              itemStyle: { gapWidth: 2, borderColor: isDarkMode ? '#1e293b' : '#fff' },
            },
          ],
        };
      }

      case 'waterfall': {
        const rawVals = series[0]?.data || [];
        const wfCategories = rawVals.length > 0 ? [...categories, 'Total'] : [...categories];
        const steps: [number, number, number, number, number][] = [];
        let acc = 0;
        rawVals.forEach((rawVal, idx) => {
          const delta = Number(rawVal) || 0;
          const start = acc;
          const end = acc + delta;
          steps.push([idx, start, end, delta, 0]);
          acc = end;
        });
        if (rawVals.length > 0) {
          steps.push([rawVals.length, 0, acc, acc, 1]);
        }

        const fmtWfVal = (v: number) =>
          visual.formatConfig.displayUnits === 'auto'
            ? formatCompactDisplay(v, isYCurrency, currSymbol)
            : isYCurrency
            ? formatCurrency(v)
            : formatNumber(v);

        return {
          animation: false,
          grid: {
            top: 32,
            left: 58,
            right: 24,
            bottom: 42,
            containLabel: true,
          },
          tooltip: {
            ...baseTooltip,
            trigger: 'axis',
            axisPointer: { type: 'shadow' },
            formatter: (params: any[]) => {
              const p = params?.[0];
              const row = p?.data as [number, number, number, number, number] | undefined;
              if (!row) return '';
              const [idx, , end, delta, isTotal] = row;
              const label = wfCategories[idx] || '';
              const deltaColor = isTotal === 1 ? '#3b82f6' : delta >= 0 ? '#10b981' : '#ef4444';
              const signPrefix = isTotal === 1 ? '' : delta > 0 ? '+' : '';
              return `<div style="font-weight:600;color:${tooltipTitleColor};margin-bottom:4px;">${label}</div>
                <div style="font-size:12px;color:${tooltipValueColor};">${isTotal === 1 ? 'Total' : 'Variação'}: <b style="color:${deltaColor};">${signPrefix}${fmtWfVal(delta)}</b></div>
                ${isTotal === 0 ? `<div style="font-size:11px;color:${tooltipValueColor};margin-top:2px;">Acumulado: <b style="color:${tooltipTitleColor};">${fmtWfVal(end)}</b></div>` : ''}`;
            },
          },
          xAxis: {
            type: 'category',
            data: wfCategories,
            axisLabel: { rotate: wfCategories.length > 6 ? 25 : 0, fontSize: 10, color: axisColor },
            axisLine: { lineStyle: { color: axisBorderColor } },
          },
          yAxis: {
            type: 'value',
            axisLabel: {
              fontSize: 10,
              color: axisColor,
              formatter: (v: number) => formatCompactDisplay(v, isYCurrency, currSymbol),
            },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
          },
          series: [
            {
              name: visual.title || 'Cascata',
              type: 'custom',
              encode: { x: 0, y: [1, 2] },
              data: steps,
              renderItem: (_params: any, api: any) => {
                const idx = api.value(0) as number;
                const startVal = api.value(1) as number;
                const endVal = api.value(2) as number;
                const deltaVal = api.value(3) as number;
                const isTotal = api.value(4) === 1;

                const topPt = api.coord([idx, Math.max(startVal, endVal)]);
                const botPt = api.coord([idx, Math.min(startVal, endVal)]);
                const bandWidth = api.size([1, 0])[0] * 0.56;
                const barWidth = Math.max(8, Math.min(64, bandWidth));
                const rectHeight = Math.max(2, Math.abs(botPt[1] - topPt[1]));
                const xLeft = topPt[0] - barWidth / 2;
                const fill = isTotal ? '#3b82f6' : deltaVal >= 0 ? '#10b981' : '#ef4444';

                const children: any[] = [
                  {
                    type: 'rect',
                    shape: {
                      x: xLeft,
                      y: topPt[1],
                      width: barWidth,
                      height: rectHeight,
                      r: 3,
                    },
                    style: { fill },
                  },
                ];

                if (!isTotal && idx + 1 < wfCategories.length) {
                  const nextPt = api.coord([idx + 1, endVal]);
                  children.push({
                    type: 'line',
                    shape: {
                      x1: topPt[0] + barWidth / 2,
                      y1: nextPt[1],
                      x2: nextPt[0] - barWidth / 2,
                      y2: nextPt[1],
                    },
                    style: {
                      stroke: axisBorderColor,
                      lineWidth: 1,
                      lineDash: [3, 3],
                    },
                    silent: true,
                  });
                }

                if (visual.formatConfig.showDataLabels ?? true) {
                  const isDown = !isTotal && deltaVal < 0;
                  children.push({
                    type: 'text',
                    style: {
                      text: fmtWfVal(deltaVal),
                      x: topPt[0],
                      y: isDown ? botPt[1] + 5 : topPt[1] - 5,
                      fill: axisColor,
                      textAlign: 'center',
                      textVerticalAlign: isDown ? 'top' : 'bottom',
                      font: '600 10px sans-serif',
                    },
                    silent: true,
                  });
                }

                return {
                  type: 'group',
                  children,
                };
              },
            },
          ],
        };
      }

      case 'combo': {
        return {
          animation: false,
          color: colors,
          grid: baseGrid,
          tooltip: {
            ...baseTooltip,
            trigger: 'axis',
            axisPointer: { type: 'cross' },
          },
          legend: {
            show: visual.formatConfig.showLegend ?? true,
            bottom: 2,
            textStyle: { fontSize: 11, color: axisColor },
          },
          xAxis: {
            type: 'category',
            data: categories,
            axisLabel: { rotate: categories.length > 5 ? 25 : 0, fontSize: 11, color: axisColor, formatter: axisCategoryLabel },
            axisLine: { lineStyle: { color: axisBorderColor } },
          },
          yAxis: {
            type: 'value',
            axisLabel: {
              fontSize: 10,
              color: axisColor,
              formatter: (v: number) => (isYCurrency ? formatCurrency(v) : formatNumber(v)),
            },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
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

      case 'gauge': {
        const val = Number(queryResult.summaryValue ?? series[0]?.data[0] ?? 0) || 0;
        const target = visual.dataConfig.kpiTarget || Math.max(100, Math.abs(val) * 1.25);
        return {
          animation: false,
          tooltip: { ...baseTooltip, trigger: 'item' },
          series: [
            {
              type: 'gauge',
              min: 0,
              max: target,
              progress: { show: true, width: 12 },
              axisLine: { lineStyle: { width: 12 } },
              axisTick: { show: false },
              splitLine: { length: 8, lineStyle: { width: 2, color: axisColor } },
              axisLabel: { distance: 16, color: axisColor, fontSize: 10 },
              detail: {
                valueAnimation: false,
                fontSize: 16,
                color: tooltipTitleColor,
                formatter: (v: number) => (isYCurrency ? formatCurrency(v) : formatNumber(v)),
              },
              data: [{ value: val, name: visual.title }],
            },
          ],
        };
      }

      case 'funnel': {
        const funnelData = categories.map((cat, i) => ({
          name: cat,
          value: Math.abs(Number(series[0]?.data[i]) || 0),
          rawValue: Number(series[0]?.data[i]) || 0,
        }));
        const maxVal = Math.max(1, ...funnelData.map(d => d.value));
        const firstVal = funnelData[0]?.value ?? 0;
        const lastVal = funnelData[funnelData.length - 1]?.value ?? 0;
        const showConversion = funnelData.length >= 2 && firstVal > 0;
        const conversionPct = showConversion ? ((lastVal / firstVal) * 100).toFixed(1) : null;
        return {
          animation: false,
          color: colors,
          ...(showConversion
            ? {
                graphic: [
                  {
                    type: 'text',
                    left: 'center',
                    top: 6,
                    style: {
                      text: '100%',
                      fill: axisColor,
                      font: '600 10px sans-serif',
                    },
                  },
                  {
                    type: 'text',
                    left: 'center',
                    bottom: 4,
                    style: {
                      text: `${conversionPct}%`,
                      fill: axisColor,
                      font: '600 10px sans-serif',
                    },
                  },
                ],
              }
            : {}),
          tooltip: {
            ...baseTooltip,
            trigger: 'item',
            formatter: (p: any) => {
              const raw = p.data?.rawValue ?? p.value;
              const formatted = isYCurrency ? formatCurrency(raw) : formatNumber(raw);
              return `<div style="font-weight:600;color:${tooltipTitleColor}">${p.name}</div>
                      <div style="color:${tooltipValueColor}">${formatted}</div>`;
            },
          },
          series: [
            {
              name: visual.title,
              type: 'funnel',
              left: '8%',
              top: 26,
              bottom: 26,
              width: '84%',
              minSize: '22%',
              maxSize: '95%',
              min: 0,
              max: maxVal,
              sort: 'none',
              gap: 3,
              label: {
                show: true,
                position: 'inside',
                fontSize: 11,
                formatter: (p: any) => {
                  const raw = p.data?.rawValue ?? p.value;
                  const formatted = visual.formatConfig.displayUnits === 'auto'
                    ? formatCompactDisplay(raw, isYCurrency, currSymbol)
                    : (isYCurrency ? formatCurrency(raw) : formatNumber(raw));
                  return `${p.name}: ${formatted}`;
                },
              },
              data: funnelData,
            },
          ],
        };
      }

      case 'scatter': {
        // v0.11 Rodada 2, Frente E: prefer the native result (ALL points up to
        // the deterministic sampling cap), fall back to the TS raw rows when
        // not running under Tauri or the native query hasn't resolved yet.
        const scatterData = nativeScatterResult
          ? nativeScatterResult.points.map(p => [p.x ?? 0, p.y ?? 0])
          : queryResult.rawRows.map(r => [
              Number(r[visual.dataConfig.xAxisField || 'KmRodado']) || 0,
              Number(r[visual.dataConfig.yAxisFields?.[0] || 'CustoTotalViagem']) || 0,
            ]);
        return {
          animation: false,
          grid: baseGrid,
          tooltip: { ...baseTooltip, trigger: 'item' },
          xAxis: {
            type: 'value',
            name: visual.dataConfig.xAxisField,
            nameTextStyle: { color: axisColor },
            axisLabel: { color: axisColor },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
          },
          yAxis: {
            type: 'value',
            name: visual.dataConfig.yAxisFields?.[0],
            nameTextStyle: { color: axisColor },
            axisLabel: { color: axisColor },
            splitLine: { lineStyle: { type: 'dashed', color: splitLineBorderColor } },
          },
          series: [
            {
              type: 'scatter',
              symbolSize: 12,
              itemStyle: { color: colors[0] },
              data: scatterData,
            },
          ],
        };
      }

      default:
        return {};
    }
  }, [visual.type, visual.title, visual.dataConfig, visual.formatConfig, queryResult, nativeScatterResult, activePalette, isDarkMode]);

  const handleExportCSV = async () => {
    const rows = await fetchRawRowsForExport();
    if (!rows.length) return;
    const keys = Object.keys(rows[0]);
    const csvContent =
      'data:text/csv;charset=utf-8,' +
      [keys.join(';'), ...rows.map(r => keys.map(k => `"${r[k] ?? ''}"`).join(';'))].join('\n');
    const encodedUri = encodeURI(csvContent);
    const link = document.createElement('a');
    link.setAttribute('href', encodedUri);
    link.setAttribute('download', `${visual.title.replace(/\s+/g, '_')}.csv`);
    document.body.appendChild(link);
    link.click();
    link.remove();
  };

  return (
    <div
      ref={cardRef}
      data-visual-id={visual.id}
      {...drill.hoverProps}
      onClick={(e) => {
        e.stopPropagation();
        if (didDragMoveRef.current) {
          didDragMoveRef.current = false;
          return;
        }
        onSelect(visual.id, e.shiftKey || e.ctrlKey || e.metaKey);
      }}
      onMouseDown={(e) => {
        if (isMobile) return;
        const target = e.target as HTMLElement;
        if (target.closest('button') || target.closest('input') || target.closest('select') || target.closest('td') || target.closest('th')) {
          return;
        }
        handleMouseDownDrag(e);
      }}
      style={{
        position: isMobile ? 'relative' : isFocused ? 'fixed' : 'absolute',
        top: isMobile ? undefined : isFocused ? 70 : visual.y,
        left: isMobile ? undefined : isFocused ? 70 : visual.x,
        width: isMobile ? '100%' : isFocused ? 'calc(100vw - 140px)' : visual.w,
        height: isMobile ? '100%' : isFocused ? 'calc(100vh - 140px)' : visual.h,
        zIndex: isFocused ? 9999 : isSelected ? 20 : visual.zIndex || 1,
        contain: isFocused || isDragging ? undefined : 'layout style',
        backgroundColor: visual.formatConfig.backgroundColor && visual.formatConfig.backgroundColor !== '#ffffff'
          ? visual.formatConfig.backgroundColor
          : (isDarkMode ? '#1e293b' : '#ffffff'),
        borderColor: isSelected
          ? '#eab308'
          : visual.formatConfig.borderColor || (isDarkMode ? '#334155' : '#e2e8f0'),
        borderRadius: visual.formatConfig.borderRadius ?? 8,
      }}
      className={`group flex flex-col border shadow-xs ${
        isMobile ? 'cursor-default' : 'cursor-grab active:cursor-grabbing'
      } ${isSelected ? 'ring-2 ring-amber-400' : ''} ${
        isMultiSelected ? 'ring-offset-1 ring-offset-sky-500/40' : ''
      } ${
        isDragging ? 'opacity-90 shadow-2xl ring-2 ring-amber-500 cursor-grabbing' : ''
      }`}
    >
      {/* Visual Header / Title Bar */}
      <div
        onMouseDown={isMobile ? undefined : handleMouseDownDrag}
        className={`flex items-center justify-between px-2.5 py-1.5 border-b border-slate-100 dark:border-slate-800 bg-slate-50/80 dark:bg-slate-800/80 select-none ${
          isMobile ? 'cursor-default' : 'cursor-move'
        } transition-colors ${isDragging ? 'bg-amber-100/70 dark:bg-amber-950/70' : 'hover:bg-slate-100/90 dark:hover:bg-slate-700/80'}`}
        title={isMobile ? visual.title : 'Clique e arraste para mover o visual pelo canvas'}
      >
        <div className="flex items-center gap-1.5 overflow-hidden">
          {!isMobile && <GripVertical className="w-3.5 h-3.5 text-slate-400 shrink-0" />}
          <span className="w-2 h-2 rounded-full bg-amber-500 shrink-0"></span>
          <span className="text-xs font-semibold text-slate-800 dark:text-slate-100 truncate" title={visual.title}>
            {visual.title}
          </span>
          {visual.type === 'scatter' && nativeScatterResult?.sampled && (
            <span
              className="shrink-0 text-[10px] font-medium text-amber-700 dark:text-amber-400 bg-amber-100 dark:bg-amber-950/60 border border-amber-300 dark:border-amber-800 rounded px-1 py-0.5"
              title="Como no Power BI Desktop, a dispersão amostra os pontos de forma determinística para não sobrecarregar o gráfico; o cálculo do motor já considera todos os pontos."
            >
              mostrando {nativeScatterResult.points.length.toLocaleString('pt-BR')} de{' '}
              {nativeScatterResult.totalPoints.toLocaleString('pt-BR')} pontos
            </span>
          )}
        </div>

        {/* Action Buttons */}
        <div className="flex items-center gap-1 opacity-80 group-hover:opacity-100">
          {drill.header}
          <button
            onClick={(e) => {
              e.stopPropagation();
              setShowRawTable(!showRawTable);
            }}
            title={showRawTable ? t.visualCard.viewChart : t.visualCard.viewTable}
            className="p-1 text-slate-500 dark:text-slate-400 hover:text-slate-800 dark:hover:text-slate-100 hover:bg-slate-200/60 dark:hover:bg-slate-700/60 rounded"
          >
            {showRawTable ? <BarChart3 className="w-3.5 h-3.5" /> : <TableIcon className="w-3.5 h-3.5" />}
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              pinVisualToDashboard(visual.id, activePageId, visual.title);
            }}
            title="Dashboard"
            className="p-1 text-slate-500 dark:text-slate-400 hover:text-amber-600 dark:hover:text-amber-400 hover:bg-slate-200/60 dark:hover:bg-slate-700/60 rounded"
          >
            <Pin className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              handleExportCSV();
            }}
            title={t.visualCard.exportCsv}
            className="p-1 text-slate-500 dark:text-slate-400 hover:text-slate-800 dark:hover:text-slate-100 hover:bg-slate-200/60 dark:hover:bg-slate-700/60 rounded"
          >
            <Download className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              const primaryField = visual.dataConfig.xAxisField || 'Categoria';
              const primaryVal = queryResult.categories[0] || 'Geral';
              setDrillPop(prev => (prev ? null : { field: primaryField, value: primaryVal }));
            }}
            title={t.visualCard.drillthrough}
            className={`p-1 rounded transition-colors ${
              drillPop ? 'text-amber-600 bg-amber-100 dark:bg-amber-950/60 font-bold' : 'text-slate-500 dark:text-slate-400 hover:text-amber-600 dark:hover:text-amber-400 hover:bg-slate-200/60 dark:hover:bg-slate-700/60'
            }`}
          >
            <Target className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              setIsVisualCalcModalOpen(true);
            }}
            title={t.visualCard.openCalcModal}
            className={`p-1 rounded transition-colors ${
              ((visual.dataConfig?.visualCalculations?.length ?? 0) > 0 || (visual.visualCalculations?.length ?? 0) > 0)
                ? 'text-amber-600 bg-amber-100 dark:bg-amber-950/60 font-bold ring-1 ring-amber-300 dark:ring-amber-500'
                : 'text-slate-500 dark:text-slate-400 hover:text-amber-600 dark:hover:text-amber-400 hover:bg-slate-200/60 dark:hover:bg-slate-700/60'
            }`}
          >
            <Calculator className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              setIsFocused(!isFocused);
            }}
            title={isFocused ? t.visualCard.restoreSize : t.visualCard.focusMode}
            className="p-1 text-slate-500 dark:text-slate-400 hover:text-slate-800 dark:hover:text-slate-100 hover:bg-slate-200/60 dark:hover:bg-slate-700/60 rounded"
          >
            {isFocused ? <Minimize2 className="w-3.5 h-3.5" /> : <Maximize2 className="w-3.5 h-3.5" />}
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              deleteVisual(visual.id);
            }}
            title={t.visualCard.deleteVisual}
            className="p-1 text-slate-400 hover:text-red-600 dark:hover:text-red-400 hover:bg-slate-200/60 dark:hover:bg-slate-700/60 rounded"
          >
            <Trash2 className="w-3.5 h-3.5" />
          </button>
          {sortKind !== 'none' && (
            <VisualSortMenu
              fields={sortKind === 'fields' ? sortableFields : []}
              activeField={effectiveSort.field}
              activeOrder={effectiveSort.order}
              onSelectField={f => applySortPatch(patchForField(visual, f))}
              onSelectOrder={o => applySortPatch(patchForOrder(visual, effectiveSort, o))}
            />
          )}
        </div>
      </div>

      {/* Visual Content Body */}
      <div
        className={`flex-1 min-h-0 w-full p-2 overflow-hidden flex flex-col ${
          visual.type === 'matrix' || visual.type === 'table' || showRawTable ? '' : 'justify-center'
        }`}
      >
        {queryError ? (
          <div className="p-3 rounded-lg bg-red-50 dark:bg-red-950/40 border border-red-200 dark:border-red-900 text-red-700 dark:text-red-300 text-[11px] overflow-auto">
            <div className="font-bold mb-1">Erro ao calcular visual</div>
            <div className="font-mono break-words">{queryError}</div>
          </div>
        ) : showRawTable ? (
          <div className="w-full h-full overflow-auto text-xs">
            <table className="min-w-full divide-y divide-slate-200 dark:divide-slate-700 text-left">
              <thead className="bg-slate-50 dark:bg-slate-800 sticky top-0">
                <tr>
                  {queryResult.rawRows[0] &&
                    Object.keys(queryResult.rawRows[0]).slice(0, 7).map(col => (
                      <th key={col} className="px-2 py-1 font-semibold text-slate-700 dark:text-slate-200">
                        {col}
                      </th>
                    ))}
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-slate-800 bg-white dark:bg-slate-900">
                {queryResult.rawRows.slice(0, 30).map((row, i) => (
                  <tr key={i} className="hover:bg-slate-50 dark:hover:bg-slate-800/60">
                    {Object.keys(row).slice(0, 7).map(col => (
                      <td key={col} className="px-2 py-1 text-slate-600 dark:text-slate-300 truncate max-w-[120px]">
                        {row[col] === null || row[col] === undefined
                          ? (visual.formatConfig?.showBlankAsZero ? (isCurrencyField(col) ? formatCurrency(0) : '0') : '')
                          : typeof row[col] === 'number' && isCurrencyField(col)
                          ? formatCurrency(row[col])
                          : String(row[col] ?? '')}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : visual.type === 'action-button' ? (
          <div className="w-full h-full flex items-center justify-center p-1">
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                const store = useBiStore.getState();
                if (visual.formatConfig.actionType === 'bookmark') {
                  // v0.10 (Indicadores): aplica o indicador configurado. Funciona em
                  // Modo Apresentação e, em edição, com Ctrl+clique (como no Power BI).
                  if (store.isPresentationMode || e.ctrlKey) {
                    if (visual.formatConfig.actionBookmarkId) {
                      store.applyBookmark(visual.formatConfig.actionBookmarkId);
                    }
                  }
                } else if (visual.formatConfig.actionType === 'page-navigation' && visual.formatConfig.actionTargetPageId) {
                  store.setActivePageId(visual.formatConfig.actionTargetPageId);
                } else if (store.activeDrillthrough) {
                  store.clearDrillthrough(true);
                } else {
                  const curIdx = store.pages.findIndex(p => p.id === activePageId);
                  if (curIdx > 0) {
                    store.setActivePageId(store.pages[curIdx - 1].id);
                  }
                }
              }}
              className="w-full h-full flex items-center justify-center gap-1.5 rounded-lg bg-slate-100 hover:bg-amber-500 hover:text-slate-950 dark:bg-slate-800 dark:hover:bg-amber-500 text-slate-700 dark:text-slate-200 font-semibold text-xs border border-slate-300 dark:border-slate-700 transition-colors cursor-pointer"
              title={
                visual.formatConfig.actionType === 'bookmark'
                  ? `${visual.title} (Ctrl+clique para aplicar o indicador em edição)`
                  : visual.title
              }
            >
              {visual.formatConfig.actionType === 'page-navigation' ? (
                <ArrowRight className="w-4 h-4 shrink-0" />
              ) : visual.formatConfig.actionType === 'bookmark' ? (
                <BookmarkIcon className="w-4 h-4 shrink-0" />
              ) : (
                <ArrowLeft className="w-4 h-4 shrink-0" />
              )}
              <span className="truncate">{visual.title || 'Voltar'}</span>
            </button>
          </div>
        ) : visual.type === 'textbox' ? (
          <div className="w-full h-full overflow-auto p-2 flex items-center text-xs text-slate-700 dark:text-slate-200 whitespace-pre-wrap leading-relaxed">
            {visual.formatConfig.textContent || visual.title}
          </div>
        ) : visual.type === 'card' || visual.type === 'kpi' ? (
          (() => {
            const isValBlank = queryResult.summaryValue === null || queryResult.summaryValue === undefined || isNaN(queryResult.summaryValue);
            const showZero = Boolean(visual.formatConfig?.showBlankAsZero);
            const val = isValBlank ? 0 : (queryResult.summaryValue ?? 0);
            const yField = visual.dataConfig.yAxisFields?.[0] || '';
            const targetMeasure = measures.find(m => m.name.toLowerCase() === yField.toLowerCase());
            const isPct = visual.title.includes('%') || yField.toLowerCase().includes('pct') || yField.toLowerCase().includes('percent') || targetMeasure?.format === 'percentage';
            const isCurr = isCurrencyField(yField) || targetMeasure?.format === 'currency' ||
              visual.title.toLowerCase().includes('r$') ||
              visual.title.toLowerCase().includes('$') ||
              visual.title.toLowerCase().includes('€') ||
              visual.title.toLowerCase().includes('faturamento') ||
              visual.title.toLowerCase().includes('lucro') ||
              visual.title.toLowerCase().includes('custo') ||
              visual.title.toLowerCase().includes('revenue') ||
              visual.title.toLowerCase().includes('profit') ||
              visual.title.toLowerCase().includes('cost') ||
              visual.title.toLowerCase().includes('precio');

            let displayText = '';
            if (!isValBlank || showZero) {
              if (visual.formatConfig.displayUnits === 'auto' && !isPct) {
                displayText = formatCompactDisplay(val, isCurr, currSymbol);
              } else if (targetMeasure?.formatString) {
                displayText = formatValue(val, targetMeasure.formatString, { showBlankAsZero: showZero, isLegacyColumn: false });
              } else if (isPct) {
                displayText = formatPercent(val);
              } else if (isCurr) {
                displayText = formatCurrency(val);
              } else {
                displayText = formatNumber(val);
              }
            }

            const signColorClass = visual.formatConfig.colorBySign && !isValBlank
              ? val > 0
                ? 'text-emerald-600 dark:text-emerald-400'
                : val < 0
                ? 'text-rose-600 dark:text-rose-400'
                : 'text-slate-800 dark:text-slate-100'
              : 'text-slate-800 dark:text-slate-100';

            const cardCondFormat = isValBlank ? {} : getFieldFormat(activeFormats(visual), yField, val, [val]);

            return (
              <div className="flex flex-col items-center justify-center h-full text-center p-2">
                <span
                  className={`text-3xl font-extrabold tracking-tight ${cardCondFormat.color ? '' : signColorClass}`}
                  style={cellStyleFromFormat(cardCondFormat)}
                >
                  {displayText}
                </span>
                <span className="text-xs font-medium text-slate-500 dark:text-slate-400 mt-1">
                  {visual.dataConfig.tableId} • {visual.dataConfig.yAxisFields?.[0] || t.common.total} ({visual.dataConfig.aggregation || 'SUM'})
                </span>
              </div>
            );
          })()
        ) : visual.type === 'multi-card' ? (
          (() => {
            const cols = visual.formatConfig.cardColumns && visual.formatConfig.cardColumns > 0
              ? visual.formatConfig.cardColumns
              : Math.min(Math.max(1, queryResult.categories.length), 3);
            return (
              <div
                className="w-full h-full overflow-auto grid gap-2 p-2 items-center"
                style={{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` }}
              >
                {queryResult.categories.map((label, idx) => {
                  const rawVal = Number(queryResult.series[0]?.data[idx] ?? 0) || 0;
                  const multiCardFormat = getFieldFormat(activeFormats(visual), label, rawVal, [rawVal]);
                  const targetMeasure = measures.find(m => m.name.toLowerCase() === label.toLowerCase());
                  const isPct = targetMeasure?.format === 'percentage' || label.includes('%');
                  const isCurr = targetMeasure?.format === 'currency' || isCurrencyField(label);
                  let formatted: string;
                  if (visual.formatConfig.displayUnits === 'auto' && !isPct) {
                    formatted = formatCompactDisplay(rawVal, isCurr, currSymbol);
                  } else if (targetMeasure?.formatString) {
                    formatted = formatValue(rawVal, targetMeasure.formatString, {
                      showBlankAsZero: Boolean(visual.formatConfig?.showBlankAsZero),
                      isLegacyColumn: false,
                    });
                  } else if (isPct) {
                    formatted = formatPercent(rawVal);
                  } else if (isCurr) {
                    formatted = formatCurrency(rawVal);
                  } else {
                    formatted = formatNumber(rawVal);
                  }
                  const signColorClass = visual.formatConfig.colorBySign
                    ? rawVal > 0
                      ? 'text-emerald-600 dark:text-emerald-400'
                      : rawVal < 0
                      ? 'text-rose-600 dark:text-rose-400'
                      : 'text-slate-900 dark:text-slate-100'
                    : 'text-slate-900 dark:text-slate-100';
                  return (
                    <div
                      key={label}
                      className="p-2.5 rounded-lg border border-slate-200 dark:border-slate-700 bg-slate-50/70 dark:bg-slate-800/50 flex flex-col justify-center min-w-0"
                      style={multiCardFormat.background ? { backgroundColor: multiCardFormat.background } : undefined}
                    >
                      <span className="text-[11px] font-semibold text-slate-500 dark:text-slate-400 truncate" title={label}>
                        {label}
                      </span>
                      <span
                        className={`text-lg font-extrabold mt-0.5 truncate ${multiCardFormat.color ? '' : signColorClass}`}
                        style={multiCardFormat.color ? { color: multiCardFormat.color } : undefined}
                      >
                        {formatted}
                      </span>
                    </div>
                  );
                })}
              </div>
            );
          })()
        ) : visual.type === 'slicer' ? (
          (() => {
            const rawSlicerCol = visual.dataConfig.xAxisField || 'Canal';
            const [hintTbl, hintCol] = rawSlicerCol.includes('.')
              ? rawSlicerCol.split('.', 2)
              : [visual.dataConfig.tableId, rawSlicerCol];
            const targetTableObj = tables.find(
              t => t.id === hintTbl || t.name === hintTbl || t.id === visual.dataConfig.tableId || t.name === visual.dataConfig.tableId
            );
            const slicerCol = hintCol;
            const slicerColumn = targetTableObj?.columns.find(c => c.name.toLowerCase() === slicerCol.toLowerCase());
            const mode = visual.dataConfig.slicerConfig?.mode || 'dropdown';
            const hasSelection =
              mode === 'between'
                ? Boolean(visual.dataConfig.slicerConfig?.between?.start || visual.dataConfig.slicerConfig?.between?.end)
                : mode === 'relative-date'
                  ? false
                  : (visual.dataConfig.slicerConfig?.selectedValues?.length || 0) > 0;

            return (
              <div className="flex flex-col h-full justify-center p-2 space-y-2 overflow-auto">
                <div className="flex items-center justify-between">
                  <label className="text-xs font-medium text-slate-600 dark:text-slate-300 flex items-center gap-1">
                    <Filter className="w-3 h-3 text-amber-500" /> {t.visualCard.selectField} {slicerCol}:
                  </label>
                  {hasSelection && (
                    <button
                      onClick={() => updateSlicerSelection(visual.id, { selectedValues: [], between: {} })}
                      className="text-[10px] text-amber-600 dark:text-amber-400 hover:text-amber-800 dark:hover:text-amber-300 font-semibold cursor-pointer"
                    >
                      {t.common.clear}
                    </button>
                  )}
                </div>
                <SlicerBody
                  visual={visual}
                  table={targetTableObj}
                  column={slicerColumn}
                  categories={queryResult.categories}
                  categoryKeys={(queryResult as { categoryKeys?: unknown[][] }).categoryKeys}
                />
              </div>
            );
          })()
        ) : visual.type === 'matrix' && drill.renderMatrix ? (
          drill.renderMatrix(isCurrencyField, onMatrixRowHover, onCellMouseLeave)
        ) : visual.type === 'matrix' ? (
          (() => {
            const { categories, series } = queryResult;
            const onlyNums = (arr: (number | null | undefined)[]): number[] =>
              arr.filter((v): v is number => v !== null && v !== undefined && Number.isFinite(v));
            const sumNullable = (vals: (number | null | undefined)[]): number | null => {
              const nums = onlyNums(vals);
              return nums.length === 0 ? null : nums.reduce((a, b) => a + b, 0);
            };
            const colTotals = series.map(s => sumNullable(s.data));
            const colTotalsNums = onlyNums(colTotals);
            const rowTotals = categories.map((_, rIdx) => sumNullable(series.map(s => s.data[rIdx])));
            const rowTotalsNums = onlyNums(rowTotals);
            const grandTotal = sumNullable(rowTotals);
            const primaryY = visual.dataConfig.yAxisFields?.[0] || '';
            const useCurr = isCurrencyField(primaryY);
            const childHierarchyField = visual.dataConfig.drillFields?.[0];
            const matrixRowField = visual.dataConfig.xAxisField;
            const fmtCell = (val: number | null | undefined, colName?: string) => {
              if (val === null || val === undefined || Number.isNaN(val)) return '';
              if (colName) {
                const m = measures.find(ms => ms.name.toLowerCase() === colName.toLowerCase());
                if (m?.formatString) return formatValue(val, m.formatString);
                if (m?.format === 'percentage' || colName.includes('%')) return formatPercent(val);
                if (m?.format === 'currency' || isCurrencyField(colName)) return formatCurrency(val);
              }
              return useCurr ? formatCurrency(val) : formatNumber(val);
            };

            const getChildRows = (parentCat: string) => {
              if (!childHierarchyField) return null;
              const res = expandedMatrixChildRows[parentCat];
              if (!res) return null;
              return { categories: res.categories, series: res.series };
            };

            return (
              <div className="w-full h-full overflow-auto text-xs">
                <table className="min-w-full border-separate border-spacing-0 text-left">
                  <thead className="bg-slate-100 dark:bg-slate-800">
                    <tr>
                      <th
                        aria-sort={matrixRowField ? ariaSortFor(matrixRowField) : 'none'}
                        onClick={() => {
                          if (matrixRowField) applySortPatch(patchForHeaderClick(visual, matrixRowField));
                        }}
                        title={t.visualCard.sortColumnHint}
                        className="group/th sticky top-0 z-10 bg-slate-100 dark:bg-slate-800 px-2.5 py-1.5 font-bold text-slate-800 dark:text-slate-100 border-b border-r border-slate-200 dark:border-slate-700 cursor-pointer hover:text-amber-600 select-none"
                      >
                        <span className="inline-flex items-center gap-1">
                          {visual.dataConfig.xAxisField || 'Linhas'}
                          {matrixRowField && renderSortArrow(matrixRowField)}
                        </span>
                      </th>
                      {series.map(s => (
                        <th
                          key={s.name}
                          aria-sort={ariaSortFor(s.name)}
                          onClick={() => applySortPatch(patchForHeaderClick(visual, s.name))}
                          title={t.visualCard.sortColumnHint}
                          className="group/th sticky top-0 z-10 bg-slate-100 dark:bg-slate-800 px-2.5 py-1.5 font-semibold text-right text-slate-700 dark:text-slate-200 border-b border-slate-200 dark:border-slate-700 cursor-pointer hover:text-amber-600 select-none"
                        >
                          <span className="inline-flex items-center justify-end gap-1 w-full">
                            {visual.dataConfig.legendField && (
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  setCrossFilter(visual.dataConfig.tableId, visual.dataConfig.legendField!, s.name);
                                }}
                                className="p-0.5 rounded text-slate-400 hover:text-amber-600 hover:bg-slate-200 dark:hover:bg-slate-700"
                                title={`Filtrar por ${s.name}`}
                              >
                                <Filter className="w-2.5 h-2.5" />
                              </button>
                            )}
                            {renderSortArrow(s.name)}
                            {s.name}
                          </span>
                        </th>
                      ))}
                      {series.length > 1 && (
                        <th className="sticky top-0 z-10 px-2.5 py-1.5 font-bold text-right text-slate-900 dark:text-amber-300 border-b border-l border-slate-200 dark:border-slate-700 bg-slate-200 dark:bg-slate-800">
                          Total
                        </th>
                      )}
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-slate-100 dark:divide-slate-800 bg-white dark:bg-slate-900">
                    {categories.map((cat, rIdx) => {
                      const isExpanded = Boolean(childHierarchyField && expandedMatrixRows[cat]);
                      const childData = isExpanded ? getChildRows(cat) : null;
                      return (
                        <React.Fragment key={cat}>
                          <tr className="hover:bg-amber-50/50 dark:hover:bg-slate-800/60">
                            <td
                              onClick={() => {
                                if (visual.dataConfig.xAxisField) {
                                  setCrossFilter(visual.dataConfig.tableId, visual.dataConfig.xAxisField, cat);
                                }
                              }}
                              onMouseEnter={(e) => onCellMouseEnter(e, cat)}
                              onMouseLeave={onCellMouseLeave}
                              className="px-2.5 py-1 font-semibold text-slate-700 dark:text-slate-200 border-r border-slate-200 dark:border-slate-800 cursor-pointer hover:text-amber-600 whitespace-nowrap"
                            >
                              <div className="flex items-center gap-1">
                                {childHierarchyField && (
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      setExpandedMatrixRows(prev => ({ ...prev, [cat]: !prev[cat] }));
                                    }}
                                    className="p-0.5 rounded hover:bg-slate-200 dark:hover:bg-slate-700 text-slate-500 cursor-pointer"
                                    title={isExpanded ? 'Recolher nível' : 'Expandir sub-nível'}
                                  >
                                    {isExpanded ? <ChevronDown className="w-3 h-3" /> : <ChevronRight className="w-3 h-3" />}
                                  </button>
                                )}
                                <span>{cat}</span>
                              </div>
                            </td>
                            {series.map(s => {
                              const rawCell = s.data[rIdx];
                              if (rawCell === null || rawCell === undefined || Number.isNaN(rawCell)) {
                                return (
                                  <td
                                    key={s.name}
                                    onMouseEnter={(e) => onCellMouseEnter(e, cat, visual.dataConfig.legendField ? s.name : undefined)}
                                    onMouseLeave={onCellMouseLeave}
                                    className="px-2.5 py-1 text-right font-mono text-slate-600 dark:text-slate-300 whitespace-nowrap"
                                  />
                                );
                              }
                              const cellVal = Number(rawCell);
                              const cellFormat = getFieldFormat(activeFormats(visual), s.name, cellVal, onlyNums(s.data), resolverFromSeries(series, rIdx));
                              return (
                                <FormattedCell
                                  key={s.name}
                                  format={cellFormat}
                                  onMouseEnter={(e) => onCellMouseEnter(e, cat, visual.dataConfig.legendField ? s.name : undefined)}
                                  onMouseLeave={onCellMouseLeave}
                                  className="px-2.5 py-1 text-right font-mono text-slate-600 dark:text-slate-300 whitespace-nowrap"
                                >
                                  {fmtCell(cellVal, s.name)}
                                </FormattedCell>
                              );
                            })}
                            {series.length > 1 && (
                              <td
                                className="px-2.5 py-1 text-right font-mono font-bold text-slate-900 dark:text-slate-100 border-l border-slate-200 dark:border-slate-800 bg-slate-50/70 dark:bg-slate-800/40 whitespace-nowrap"
                                style={rowTotals[rIdx] !== null ? styleForTotalCell(activeFormats(visual), primaryY, rowTotals[rIdx]!, rowTotalsNums) : undefined}
                              >
                                {fmtCell(rowTotals[rIdx])}
                              </td>
                            )}
                          </tr>
                          {isExpanded && childData && (() => {
                            const childRowTotals = childData.categories.map((_, ci) =>
                              sumNullable(childData.series.map(cs => cs.data[ci]))
                            );
                            const childRowTotalsNums = onlyNums(childRowTotals);
                            return childData.categories.map((childCat, cIdx) => {
                              const childRowTotal = childRowTotals[cIdx];
                              return (
                              <tr key={`${cat}::${childCat}`} className="bg-slate-50/70 dark:bg-slate-800/30">
                                <td className="pl-7 pr-2.5 py-1 text-[11px] text-slate-600 dark:text-slate-300 border-r border-slate-200 dark:border-slate-800 whitespace-nowrap">
                                  {childCat}
                                </td>
                                {series.map((s, sIdx) => {
                                  const cs = childData.series.find(x => x.name === s.name) || childData.series[sIdx];
                                  return (
                                    <td
                                      key={s.name}
                                      className="px-2.5 py-1 text-right font-mono text-[11px] text-slate-500 dark:text-slate-400 whitespace-nowrap"
                                    >
                                      {fmtCell(cs?.data[cIdx] ?? null, s.name)}
                                    </td>
                                  );
                                })}
                                {series.length > 1 && (
                                  <td
                                    className="px-2.5 py-1 text-right font-mono text-[11px] font-semibold text-slate-700 dark:text-slate-200 border-l border-slate-200 dark:border-slate-800 whitespace-nowrap"
                                    style={childRowTotal !== null ? styleForTotalCell(activeFormats(visual), primaryY, childRowTotal, childRowTotalsNums) : undefined}
                                  >
                                    {fmtCell(childRowTotal)}
                                  </td>
                                )}
                              </tr>
                              );
                            });
                          })()}
                        </React.Fragment>
                      );
                    })}
                  </tbody>
                  <tfoot className="bg-slate-100 dark:bg-slate-800 font-bold">
                    <tr>
                      <td className="bg-slate-100 dark:bg-slate-800 px-2.5 py-1.5 text-slate-900 dark:text-amber-300 border-t-2 border-r border-slate-300 dark:border-slate-700">
                        Total Geral
                      </td>
                      {colTotals.map((tot, cIdx) => (
                        <td
                          key={series[cIdx]?.name || cIdx}
                          className="bg-slate-100 dark:bg-slate-800 px-2.5 py-1.5 text-right font-mono text-slate-900 dark:text-amber-300 border-t-2 border-slate-300 dark:border-slate-700 whitespace-nowrap"
                          style={tot !== null ? styleForTotalCell(activeFormats(visual), series[cIdx]?.name || '', tot, colTotalsNums) : undefined}
                        >
                          {fmtCell(tot, series[cIdx]?.name)}
                        </td>
                      ))}
                      {series.length > 1 && (
                        <td
                          className="bg-slate-100 dark:bg-slate-800 px-2.5 py-1.5 text-right font-mono text-slate-950 dark:text-amber-400 border-t-2 border-l border-slate-300 dark:border-slate-700 whitespace-nowrap"
                          style={grandTotal !== null ? styleForTotalCell(activeFormats(visual), primaryY, grandTotal, [grandTotal]) : undefined}
                        >
                          {fmtCell(grandTotal)}
                        </td>
                      )}
                    </tr>
                  </tfoot>
                </table>
              </div>
            );
          })()
        ) : visual.type === 'table' ? (
          (() => {
            // v0.11 Rodada 2, Frente E: native path — paginated, with the
            // total row and column min/max computed by the engine over ALL
            // rows (never `table.rows`, the 5.000-row preview). Falls back
            // to the old TS raw-rows render when not under Tauri or the
            // native query hasn't resolved yet (first paint).
            if (nativeTableResult) {
              const cols = nativeTableResult.columns;
              const nativeRows = nativeTableResult.rows.map(r =>
                Object.fromEntries(cols.map((c, i) => [c, r.values[i]]))
              );
              const minMax = nativeTableResult.columnMinMax || {};
              const tableFormats = activeFormats(visual);
              const totalRowVals = nativeTableResult.totalRow?.values;
              const pageStart = tableOffset;
              const pageEnd = Math.min(tableOffset + nativeRows.length, nativeTableResult.totalRowCount);
              return (
                <div className="w-full h-full flex flex-col">
                  <div className="flex-1 overflow-auto text-xs">
                    <table className="min-w-full divide-y divide-slate-200 dark:divide-slate-700 text-left">
                      <thead className="bg-slate-50 dark:bg-slate-800 sticky top-0">
                        <tr>
                          {cols.map(col => (
                            <th
                              key={col}
                              aria-sort={ariaSortFor(col)}
                              onClick={() => applySortPatch(patchForHeaderClick(visual, col))}
                              title={t.visualCard.sortColumnHint}
                              className="group/th px-2 py-1 font-semibold text-slate-700 dark:text-slate-200 bg-slate-100 dark:bg-slate-800 cursor-pointer hover:text-amber-700 dark:hover:text-amber-400 select-none"
                            >
                              <span className="inline-flex items-center gap-1">
                                {col}
                                {renderSortArrow(col)}
                              </span>
                            </th>
                          ))}
                          <th className="px-1.5 py-1 font-semibold text-slate-700 dark:text-slate-200 bg-slate-100 dark:bg-slate-800 w-12 text-center">Drill</th>
                        </tr>
                      </thead>
                      <tbody className="divide-y divide-slate-100 dark:divide-slate-800 bg-white dark:bg-slate-900">
                        {nativeRows.map((row, i) => {
                          const firstCol = cols[0] || 'Categoria';
                          const firstVal = row[firstCol];
                          return (
                            <tr key={i} className="hover:bg-amber-50/50 dark:hover:bg-slate-800/60 group/row">
                              {cols.map(col => {
                                const colVal = row[col];
                                // Gradient/data-bar domain over the FULL result (engine
                                // min/max), not just this page — [min, max] is enough
                                // since computeFormatForValue only takes Math.min/max.
                                const mm = minMax[col];
                                const colVisible = mm ? [mm[0], mm[1]] : [];
                                const cellFormat = getFieldFormat(tableFormats, col, colVal, colVisible, resolverFromRows(nativeRows, row));
                                return (
                                  <FormattedCell
                                    key={col}
                                    format={cellFormat}
                                    onClick={() => {
                                      if (colVal !== undefined && colVal !== null) {
                                        setCrossFilter(visual.dataConfig.tableId, col, colVal);
                                        setDrillPop({ field: col, value: colVal });
                                      }
                                    }}
                                    onMouseEnter={(e) => onCellMouseEnter(e, colVal, undefined, col)}
                                    onMouseLeave={onCellMouseLeave}
                                    className="px-2 py-1 text-slate-600 dark:text-slate-300 truncate max-w-[120px] cursor-pointer hover:text-amber-800 dark:hover:text-amber-400 hover:font-semibold"
                                    title={`Filtrar ou detalhar por ${col}: ${colVal}`}
                                  >
                                    {typeof colVal === 'number' && isCurrencyField(col) ? formatCurrency(colVal) : colVal === null || colVal === undefined ? t.matrix.blank : String(colVal)}
                                  </FormattedCell>
                                );
                              })}
                              <td className="px-1 py-0.5 text-center">
                                <button
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    const primaryCol = visual.dataConfig.xAxisField || firstCol;
                                    const primaryVal = row[primaryCol] !== undefined ? row[primaryCol] : firstVal;
                                    setDrillPop({ field: primaryCol, value: primaryVal });
                                  }}
                                  className="p-1 text-slate-400 hover:text-amber-700 dark:hover:text-amber-400 hover:bg-amber-100 dark:hover:bg-slate-800 rounded transition-colors"
                                  title="Fazer Drill-Through nesta linha"
                                >
                                  <Target className="w-3 h-3" />
                                </button>
                              </td>
                            </tr>
                          );
                        })}
                      </tbody>
                      {totalRowVals && (
                        <tfoot className="bg-slate-100 dark:bg-slate-800 font-bold sticky bottom-0">
                          <tr>
                            {cols.map((col, i) => {
                              const v = totalRowVals[i];
                              return (
                                <td
                                  key={col}
                                  className="px-2 py-1 text-slate-900 dark:text-amber-300 border-t-2 border-slate-300 dark:border-slate-700 whitespace-nowrap"
                                >
                                  {i === 0 && typeof v !== 'number' ? 'Total Geral' : typeof v === 'number' ? (isCurrencyField(col) ? formatCurrency(v) : formatNumber(v)) : ''}
                                </td>
                              );
                            })}
                            <td className="border-t-2 border-slate-300 dark:border-slate-700" />
                          </tr>
                        </tfoot>
                      )}
                    </table>
                  </div>
                  {/* v0.11 Rodada 2, Frente E: offset/limit pagination — never loads every row at once. */}
                  <div className="flex items-center justify-between px-2 py-1 text-[11px] text-slate-500 dark:text-slate-400 border-t border-slate-100 dark:border-slate-800">
                    <span>
                      {nativeTableResult.totalRowCount === 0
                        ? 'Sem linhas'
                        : `${pageStart + 1}–${pageEnd} de ${nativeTableResult.totalRowCount.toLocaleString('pt-BR')} linhas`}
                    </span>
                    <div className="flex items-center gap-1">
                      <button
                        disabled={tableOffset === 0}
                        onClick={() => setTableOffset(Math.max(0, tableOffset - NATIVE_TABLE_PAGE_SIZE))}
                        className="px-1.5 py-0.5 rounded hover:bg-slate-200/60 dark:hover:bg-slate-700/60 disabled:opacity-30 disabled:cursor-not-allowed"
                        title="Página anterior"
                      >
                        <ArrowLeft className="w-3 h-3" />
                      </button>
                      <button
                        disabled={pageEnd >= nativeTableResult.totalRowCount}
                        onClick={() => setTableOffset(tableOffset + NATIVE_TABLE_PAGE_SIZE)}
                        className="px-1.5 py-0.5 rounded hover:bg-slate-200/60 dark:hover:bg-slate-700/60 disabled:opacity-30 disabled:cursor-not-allowed"
                        title="Próxima página"
                      >
                        <ArrowRight className="w-3 h-3" />
                      </button>
                    </div>
                  </div>
                </div>
              );
            }

            // v0.12 Rodada 2 Frente D2: sem `nativeTableResult` só significa
            // "a consulta nativa ainda não respondeu" (o app é só desktop —
            // não existe mais o fallback que agregava `table.rows` no navegador).
            return (
              <div className="w-full h-full flex items-center justify-center text-slate-400 dark:text-slate-500 text-xs">
                Carregando…
              </div>
            );
          })()
        ) : (
          <ErrorBoundary fallbackTitle="Falha na renderização deste gráfico">
            <ReactECharts
              key={`${visual.id}_${visual.type}`}
              option={resolvedTooltipPage ? { ...echartsOption, tooltip: { show: false } } : echartsOption}
              notMerge={true}
              lazyUpdate={true}
              onEvents={onEvents}
              style={{ width: '100%', height: '100%' }}
              opts={{ renderer: 'canvas' }}
            />
          </ErrorBoundary>
        )}
      </div>

      {drill.overlay}

      {/* Floating Interactive Drill-Through Popover */}
      {drillPop && (
        <div
          onClick={(e) => e.stopPropagation()}
          onMouseDown={(e) => e.stopPropagation()}
          className="absolute z-50 bottom-2 right-2 min-w-[240px] max-w-[300px] bg-slate-900/95 backdrop-blur-md text-white rounded-xl shadow-2xl p-3 border border-slate-700 text-xs flex flex-col gap-2 animate-in fade-in zoom-in-95"
        >
          <div className="flex items-center justify-between border-b border-slate-700/80 pb-1.5">
            <div className="flex items-center gap-1.5 font-bold text-amber-400">
              <Target className="w-3.5 h-3.5" />
              <span>Detalhamento (Drill-Through)</span>
            </div>
            <button
              onClick={() => setDrillPop(null)}
              className="text-slate-400 hover:text-white px-1 font-bold text-xs cursor-pointer"
              title="Fechar"
            >
              ✕
            </button>
          </div>

          <div className="text-[11px] text-slate-300 leading-snug">
            Filtrar por <strong className="text-white">{drillPop.field}</strong> ={' '}
            <span className="text-amber-300 font-mono font-bold">
              "{drillPop.value === null ? t.matrix.blank : String(drillPop.value)}"
            </span>
          </div>

          {targetPages.length > 0 ? (
            <div className="flex flex-col gap-1 max-h-40 overflow-y-auto pr-0.5 mt-0.5">
              <span className="text-[10px] uppercase tracking-wider text-slate-400 font-semibold">
                Navegar para página detalhada:
              </span>
              {targetPages.map(page => {
                const isRecommended =
                  page.drillthroughConfig?.isDrillthroughPage ||
                  page.name.toLowerCase().includes('detalh');
                return (
                  <button
                    key={page.id}
                    onClick={() => {
                      executeDrillthrough(page.id, drillPop.field, drillPop.value, visual.title);
                      setDrillPop(null);
                    }}
                    className={`flex items-center justify-between px-2.5 py-1.5 rounded-lg text-left text-xs font-semibold transition-all group cursor-pointer ${
                      isRecommended
                        ? 'bg-amber-500 hover:bg-amber-400 text-slate-950 shadow-xs ring-1 ring-amber-300'
                        : 'bg-slate-800 hover:bg-slate-700 text-slate-200 hover:text-white'
                    }`}
                  >
                    <div className="flex items-center gap-1.5 truncate">
                      {isRecommended && <Target className="w-3 h-3 shrink-0" />}
                      <span className="truncate">{page.name}</span>
                    </div>
                    <ArrowRight className="w-3 h-3 opacity-70 group-hover:opacity-100 group-hover:translate-x-0.5 transition-transform shrink-0" />
                  </button>
                );
              })}
            </div>
          ) : (
            <div className="text-[11px] text-slate-400 py-1">
              Nenhuma outra página para navegar. Crie uma nova página de detalhes na barra inferior.
            </div>
          )}
        </div>
      )}

      {/* Report Page Tooltip: popover flutuante com a página de dica em miniatura */}
      {tooltipPopover && tooltipPopoverPage && (
        <TooltipPopover page={tooltipPopoverPage} filters={tooltipPopover.filters} drillFilters={tooltipPopover.drillFilters} anchor={tooltipPopover.anchor} />
      )}

      {/* Resize Handle Indicator */}
      {isSelected && !isFocused && !isMobile && (
        <>
          <div className="absolute -top-1 -left-1 w-2.5 h-2.5 bg-amber-500 rounded-full border border-white"></div>
          <div className="absolute -top-1 -right-1 w-2.5 h-2.5 bg-amber-500 rounded-full border border-white"></div>
          <div className="absolute -bottom-1 -left-1 w-2.5 h-2.5 bg-amber-500 rounded-full border border-white"></div>
          <div
            onMouseDown={handleMouseDownResize}
            className="absolute -bottom-1.5 -right-1.5 w-3 h-3 bg-amber-500 rounded-full border-2 border-white cursor-se-resize shadow-xs hover:scale-125 transition-transform"
            title="Arraste para redimensionar"
          ></div>
        </>
      )}

      {/* Visual Calculation Editor Modal */}
      {isVisualCalcModalOpen && (
        <VisualCalculationModal
          visual={visual}
          isOpen={true}
          onClose={() => setIsVisualCalcModalOpen(false)}
          onSave={(updatedCalcs) => {
            updateVisual(visual.id, {
              visualCalculations: updatedCalcs,
              dataConfig: {
                ...visual.dataConfig,
                visualCalculations: updatedCalcs,
              },
            });
          }}
        />
      )}
    </div>
  );
});
