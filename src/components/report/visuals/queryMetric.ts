// SPDX-License-Identifier: 0BSD
import type { NativeVisualQueryResult } from '../../../bridge/tauriBridge';
import { useBiStore } from '../../../store/useBiStore';

export type QueryPath = 'duckdb' | 'fastPath' | 'daxEngine';

/** Which path answered. `caminho rápido` is the prefix the Rust query planner
 * writes (`query_planner/mod.rs`). */
export function queryPath(engine: string, diagnostic?: string): QueryPath {
  if (engine === 'duckdb') return 'duckdb';
  return diagnostic?.startsWith('caminho rápido') ? 'fastPath' : 'daxEngine';
}

/** One Performance Analyzer entry per native visual query. */
export function recordQueryMetric(visual: { id: string; title: string }, res: NativeVisualQueryResult) {
  useBiStore.getState().recordPerformanceMetric({
    visualId: visual.id,
    visualTitle: visual.title,
    queryTimeMs: res.queryTimeMs,
    renderTimeMs: 0,
    rowCount: res.matrix?.rows.length ?? res.categories.length,
    engine: res.engine,
    diagnostic: res.diagnostic,
  });
}
