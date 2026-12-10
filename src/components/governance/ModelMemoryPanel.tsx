/**
 * @license
 * SPDX-License-Identifier: 0BSD
 */

// v0.14 Rodada 2: memória do modelo da janela atual (comando Rust
// `model_memory_report`), mostrada no Performance Analyzer.
import React, { useCallback, useEffect, useState } from 'react';
import { HardDrive, RefreshCw } from 'lucide-react';
import { isTauriRuntime, modelMemoryReport, ModelMemoryReport } from '../../bridge/tauriBridge';

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 1024) return `${Math.max(0, Math.round(bytes || 0))} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toLocaleString('pt-BR', { maximumFractionDigits: v < 10 ? 1 : 0 })} ${units[i]}`;
}

export const ModelMemoryPanel: React.FC = () => {
  const [report, setReport] = useState<ModelMemoryReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const load = useCallback(async () => {
    if (!isTauriRuntime()) return;
    setLoading(true);
    setError(null);
    try {
      setReport(await modelMemoryReport());
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const tables = report ? [...report.tables].sort((a, b) => b.estimatedBytes - a.estimatedBytes) : [];
  const pct = report && report.limitBytes > 0 ? Math.min(100, (report.totalEstimatedBytes / report.limitBytes) * 100) : 0;

  return (
    <div data-testid="model-memory-panel" className="bg-white dark:bg-slate-900 rounded-xl border border-slate-200 dark:border-slate-700 p-5 shadow-xs space-y-3">
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-2">
          <HardDrive className="w-4 h-4 text-slate-500" />
          <h3 className="text-sm font-bold text-slate-800 dark:text-slate-100">Memória do modelo</h3>
        </div>
        <button
          type="button"
          onClick={() => void load()}
          disabled={loading}
          className="flex items-center gap-1 text-[11px] px-2 py-1 rounded hover:bg-slate-100 dark:hover:bg-slate-800 focus:outline-none focus:ring-2 focus:ring-blue-400 disabled:opacity-50"
          title="Recalcular"
        >
          <RefreshCw className={`w-3 h-3 ${loading ? 'animate-spin' : ''}`} /> Atualizar
        </button>
      </div>

      {error && <p className="text-[11px] text-red-600">Não foi possível medir a memória: {error}</p>}
      {!report && !error && <p className="text-[11px] text-slate-400">Disponível no app desktop.</p>}

      {report && (
        <>
          <div>
            <div className="flex justify-between text-[11px] text-slate-600 dark:text-slate-300">
              <span>
                <strong data-testid="model-memory-total">{formatBytes(report.totalEstimatedBytes)}</strong> no modelo
              </span>
              <span>limite de aviso: {formatBytes(report.limitBytes)}</span>
            </div>
            <div className="h-2 mt-1 rounded bg-slate-100 dark:bg-slate-800 overflow-hidden">
              <div
                className={`h-full ${report.overLimit ? 'bg-red-500' : pct > 75 ? 'bg-amber-500' : 'bg-emerald-500'}`}
                style={{ width: `${pct}%` }}
              />
            </div>
            {report.overLimit && (
              <p className="text-[11px] text-red-600 mt-1">
                O modelo passa do limite de aviso. Considere remover colunas não usadas ou filtrar linhas no Power Query.
              </p>
            )}
          </div>

          <div className="space-y-1">
            <div className="grid grid-cols-3 font-bold text-slate-500 text-[10px] border-b dark:border-slate-700 pb-1">
              <span>Tabela</span>
              <span className="text-right">Linhas</span>
              <span className="text-right">Memória estimada</span>
            </div>
            {tables.map(t => (
              <div key={t.table} className="grid grid-cols-3 text-[11px] text-slate-700 dark:text-slate-200 py-0.5">
                <span className="truncate font-semibold" title={t.columns.map(c => `${c.name}: ${formatBytes(c.estimatedBytes)}`).join('\n')}>
                  {t.table}
                </span>
                <span className="text-right font-mono">{t.rowCount.toLocaleString('pt-BR')}</span>
                <span className="text-right font-mono">{formatBytes(t.estimatedBytes)}</span>
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
};
