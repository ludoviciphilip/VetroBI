/**
 * @license
 * SPDX-License-Identifier: Apache-2.0
 */
/**
 * v0.13 Frente A: diagrama do modelo — cartões de tabela arrastáveis
 * (posição salva em `Table.x`/`Table.y`, já persistida no projeto por
 * `lib/storage.ts`), linhas SVG entre tabelas relacionadas com "1"/"*" nas
 * pontas, seta no sentido REAL do filtro (`effectiveFilterSides`), seta
 * dupla para "Ambas"/1:1, tracejada para inativo. Arrastar uma coluna até
 * outra (ou até o cartão) abre o diálogo já preenchido
 * (`onCreateFromDrag`). Duplo clique na linha abre a edição
 * (`onEditRelationship`).
 */
import React, { useState } from 'react';
import { Calendar, Database, Key } from 'lucide-react';
import { Relationship, Table } from '../../types/bi';
import { classifyTableRole, effectiveFilterSides } from '../../lib/relationshipRules';
import { cardConnectorPoints, defaultTablePosition, diagramCanvasSize, midpoint, DEFAULT_CARD_WIDTH, DEFAULT_CARD_HEIGHT } from '../../lib/model/diagramLayout';

interface ModelDiagramProps {
  tables: Table[];
  relationships: Relationship[];
  onEditRelationship: (rel: Relationship) => void;
  onCreateFromDrag: (fromTableId: string, fromColumn: string, toTableId: string, toColumn: string) => void;
  onMoveTable: (tableId: string, x: number, y: number) => void;
}

function tablePosition(table: Table, index: number): { x: number; y: number } {
  if (typeof table.x === 'number' && typeof table.y === 'number') return { x: table.x, y: table.y };
  return defaultTablePosition(index);
}

export const ModelDiagram: React.FC<ModelDiagramProps> = ({ tables, relationships, onEditRelationship, onCreateFromDrag, onMoveTable }) => {
  const containerRef = React.useRef<HTMLDivElement>(null);
  const [dragTableId, setDragTableId] = useState<string | null>(null);
  const [dragColumnSource, setDragColumnSource] = useState<{ tableId: string; column: string } | null>(null);

  const positions: Record<string, { x: number; y: number }> = {};
  tables.forEach((t, i) => {
    positions[t.id] = tablePosition(t, i);
  });

  const canvasSize = diagramCanvasSize(Object.values(positions));

  const handleCardMouseDown = (e: React.MouseEvent, table: Table) => {
    if ((e.target as HTMLElement).closest('[data-column-row]')) return; // drag das linhas de coluna é feito por drag-and-drop, não pan
    e.preventDefault();
    const start = positions[table.id] || { x: 0, y: 0 };
    const startMouse = { x: e.clientX, y: e.clientY };
    setDragTableId(table.id);

    const onMove = (ev: MouseEvent) => {
      const dx = ev.clientX - startMouse.x;
      const dy = ev.clientY - startMouse.y;
      const el = containerRef.current?.querySelector<HTMLDivElement>(`[data-table-card="${table.id}"]`);
      if (el) {
        el.style.left = `${Math.max(0, start.x + dx)}px`;
        el.style.top = `${Math.max(0, start.y + dy)}px`;
      }
    };
    const onUp = (ev: MouseEvent) => {
      const dx = ev.clientX - startMouse.x;
      const dy = ev.clientY - startMouse.y;
      setDragTableId(null);
      onMoveTable(table.id, Math.max(0, Math.round(start.x + dx)), Math.max(0, Math.round(start.y + dy)));
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
    };
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
  };

  const handleColumnDragStart = (tableId: string, column: string) => {
    setDragColumnSource({ tableId, column });
  };
  const handleColumnDrop = (tableId: string, column: string) => {
    if (dragColumnSource && dragColumnSource.tableId !== tableId) {
      onCreateFromDrag(dragColumnSource.tableId, dragColumnSource.column, tableId, column);
    }
    setDragColumnSource(null);
  };
  const handleCardDrop = (tableId: string) => {
    if (dragColumnSource && dragColumnSource.tableId !== tableId) {
      const targetTable = tables.find(t => t.id === tableId);
      const targetColumn = targetTable?.columns[0]?.name;
      if (targetColumn) onCreateFromDrag(dragColumnSource.tableId, dragColumnSource.column, tableId, targetColumn);
    }
    setDragColumnSource(null);
  };

  return (
    <div ref={containerRef} className="flex-1 overflow-auto relative bg-slate-100 dark:bg-slate-950" data-testid="model-diagram">
      <div style={{ position: 'relative', width: canvasSize.width, height: canvasSize.height }}>
        <svg
          width={canvasSize.width}
          height={canvasSize.height}
          className="absolute inset-0 pointer-events-none"
          data-testid="model-diagram-svg"
        >
          <defs>
            <marker id="rel-arrow" markerWidth="8" markerHeight="8" refX="6" refY="4" orient="auto">
              <path d="M0,0 L8,4 L0,8 Z" fill="currentColor" />
            </marker>
          </defs>
          {relationships.map(rel => {
            const fromTbl = tables.find(t => t.id === rel.fromTable || t.name === rel.fromTable);
            const toTbl = tables.find(t => t.id === rel.toTable || t.name === rel.toTable);
            if (!fromTbl || !toTbl) return null;
            const fromPos = positions[fromTbl.id];
            const toPos = positions[toTbl.id];
            if (!fromPos || !toPos) return null;

            const rect = (p: { x: number; y: number }) => ({ x: p.x, y: p.y, w: DEFAULT_CARD_WIDTH, h: DEFAULT_CARD_HEIGHT });
            const line = cardConnectorPoints(rect(fromPos), rect(toPos));
            const mid = midpoint(line);
            const bothWays = rel.crossFilterDirection === 'both' || rel.cardinality === '1:1';
            const { oneTable } = effectiveFilterSides(rel);
            const oneIsFrom = (tables.find(t => t.id === oneTable || t.name === oneTable)?.id) === fromTbl.id;

            return (
              <g
                key={rel.id}
                className={rel.isActive ? 'text-blue-600 dark:text-blue-400' : 'text-slate-400 dark:text-slate-600'}
                style={{ pointerEvents: 'auto', cursor: 'pointer' }}
                data-testid={`relationship-line-${rel.id}`}
                onDoubleClick={() => onEditRelationship(rel)}
              >
                <line
                  x1={line.x1}
                  y1={line.y1}
                  x2={line.x2}
                  y2={line.y2}
                  stroke="transparent"
                  strokeWidth={12}
                />
                <line
                  x1={line.x1}
                  y1={line.y1}
                  x2={line.x2}
                  y2={line.y2}
                  stroke="currentColor"
                  strokeWidth={1.5}
                  strokeDasharray={rel.isActive ? undefined : '6 4'}
                  markerEnd={bothWays || !oneIsFrom ? undefined : 'url(#rel-arrow)'}
                  markerStart={bothWays || oneIsFrom ? undefined : 'url(#rel-arrow)'}
                />
                <text x={line.x1 + (line.x2 - line.x1) * 0.12} y={line.y1 + (line.y2 - line.y1) * 0.12 - 4} fontSize="11" fontWeight="bold" fill="currentColor">
                  {oneIsFrom ? '1' : '*'}
                </text>
                <text x={line.x1 + (line.x2 - line.x1) * 0.88} y={line.y1 + (line.y2 - line.y1) * 0.88 - 4} fontSize="11" fontWeight="bold" fill="currentColor">
                  {oneIsFrom ? '*' : '1'}
                </text>
                <rect x={mid.x - 10} y={mid.y - 7} width={20} height={14} fill="white" className="dark:fill-slate-900" opacity={0.0001} />
              </g>
            );
          })}
        </svg>

        {tables.map((table, index) => {
          const pos = positions[table.id];
          const roleBadge = classifyTableRole(table, relationships, tables);
          const relatedRels = relationships.filter(r => r.fromTable === table.id || r.toTable === table.id || r.fromTable === table.name || r.toTable === table.name);
          return (
            <div
              key={table.id}
              data-table-card={table.id}
              data-testid={`model-diagram-table-${table.id}`}
              className={`absolute w-60 bg-white dark:bg-slate-900 rounded-xl shadow-md border select-none ${
                roleBadge === 'FATO' ? 'border-amber-400 ring-2 ring-amber-400/30' : 'border-slate-300 dark:border-slate-800'
              } ${dragTableId === table.id ? 'opacity-80 shadow-2xl z-10' : ''}`}
              style={{ left: pos.x, top: pos.y }}
              onMouseDown={e => handleCardMouseDown(e, table)}
              onDragOver={e => e.preventDefault()}
              onDrop={() => handleCardDrop(table.id)}
            >
              <div className={`p-2 flex items-center justify-between text-xs font-bold border-b cursor-grab ${roleBadge === 'FATO' ? 'bg-amber-500 text-slate-950' : 'bg-slate-800 dark:bg-slate-950 text-white border-slate-700'}`}>
                <div className="flex items-center gap-1.5 truncate">
                  {table.isCalendar ? <Calendar className="w-4 h-4 text-emerald-300" /> : <Database className="w-4 h-4 opacity-80" />}
                  <span className="truncate">{table.name}</span>
                </div>
                {roleBadge && <span className="text-[9px] uppercase font-semibold px-1.5 py-0.5 rounded bg-black/20">{roleBadge}</span>}
              </div>
              <div className="p-1.5 space-y-0.5 max-h-48 overflow-y-auto text-[11px]">
                {table.columns.map(col => {
                  const isKey = col.name.startsWith('ID_') || col.name.toLowerCase() === 'data' || col.dataType === 'date';
                  const isConnected = relatedRels.some(r => r.fromColumn === col.name || r.toColumn === col.name);
                  return (
                    <div
                      key={col.id || col.name}
                      data-column-row
                      draggable
                      onDragStart={() => handleColumnDragStart(table.id, col.name)}
                      onDragOver={e => e.preventDefault()}
                      onDrop={() => handleColumnDrop(table.id, col.name)}
                      data-testid={`model-diagram-column-${table.id}-${col.name}`}
                      title="Arraste até outra coluna (ou solte no cartão) para criar um relacionamento"
                      className={`flex items-center justify-between px-1.5 py-1 rounded cursor-grab ${
                        isConnected
                          ? 'bg-amber-50/90 dark:bg-amber-950/40 font-semibold text-amber-900 dark:text-amber-400'
                          : 'text-slate-600 dark:text-slate-300 hover:bg-slate-100 dark:hover:bg-slate-800'
                      }`}
                    >
                      <div className="flex items-center gap-1 truncate">
                        {isKey ? <Key className="w-3 h-3 text-amber-500 shrink-0" /> : null}
                        <span className="truncate">{col.name}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
              <div className="p-1.5 bg-slate-50 dark:bg-slate-900/60 border-t border-slate-100 dark:border-slate-800 text-[10px] text-slate-500 dark:text-slate-400 flex justify-between">
                <span>{table.rows?.length ?? 0} linhas</span>
                <span className="font-semibold">{relatedRels.length} relações</span>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
};
