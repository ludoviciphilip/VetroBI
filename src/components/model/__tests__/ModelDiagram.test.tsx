// @vitest-environment jsdom
/**
 * @license
 * SPDX-License-Identifier: Apache-2.0
 */
import React from 'react';
import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, fireEvent, cleanup } from '@testing-library/react';
import { ModelDiagram } from '../ModelDiagram';
import { Relationship, Table } from '../../../types/bi';

function col(name: string, dataType: any = 'text') {
  return { id: name, name, originalName: name, dataType };
}

afterEach(cleanup);

describe('ModelDiagram (v0.13 — cartões, linhas e arrastar)', () => {
  const fAberturas: Table = { id: 'fAberturas', name: 'fAberturas', originalName: 'fAberturas', columns: [col('Mês/Ano')], rows: [], x: 0, y: 0 } as any;
  const dCalendario: Table = {
    id: 'dCalendario', name: 'dCalendario', originalName: 'dCalendario', isCalendar: true, columns: [col('Mês/Ano')], rows: [], x: 400, y: 0,
  } as any;
  const rel: Relationship = {
    id: 'r1', fromTable: 'fAberturas', fromColumn: 'Mês/Ano', toTable: 'dCalendario', toColumn: 'Mês/Ano',
    cardinality: '1:N', crossFilterDirection: 'single', isActive: true,
  };

  it('desenha um cartão por tabela e uma linha por relacionamento', () => {
    render(<ModelDiagram tables={[fAberturas, dCalendario]} relationships={[rel]} onEditRelationship={vi.fn()} onCreateFromDrag={vi.fn()} onMoveTable={vi.fn()} />);
    expect(screen.getByTestId('model-diagram-table-fAberturas')).toBeTruthy();
    expect(screen.getByTestId('model-diagram-table-dCalendario')).toBeTruthy();
    expect(screen.getByTestId('relationship-line-r1')).toBeTruthy();
  });

  it('usa table.x/table.y salvos para posicionar o cartão (nunca recalcula por conta própria)', () => {
    render(<ModelDiagram tables={[fAberturas, dCalendario]} relationships={[rel]} onEditRelationship={vi.fn()} onCreateFromDrag={vi.fn()} onMoveTable={vi.fn()} />);
    const card = screen.getByTestId('model-diagram-table-dCalendario') as HTMLDivElement;
    expect(card.style.left).toBe('400px');
  });

  it('duplo clique na linha chama onEditRelationship', () => {
    const onEdit = vi.fn();
    render(<ModelDiagram tables={[fAberturas, dCalendario]} relationships={[rel]} onEditRelationship={onEdit} onCreateFromDrag={vi.fn()} onMoveTable={vi.fn()} />);
    fireEvent.doubleClick(screen.getByTestId('relationship-line-r1'));
    expect(onEdit).toHaveBeenCalledWith(rel);
  });

  it('arrastar uma coluna e soltar em outra chama onCreateFromDrag', () => {
    const onCreateFromDrag = vi.fn();
    render(<ModelDiagram tables={[fAberturas, dCalendario]} relationships={[]} onEditRelationship={vi.fn()} onCreateFromDrag={onCreateFromDrag} onMoveTable={vi.fn()} />);
    const source = screen.getByTestId('model-diagram-column-fAberturas-Mês/Ano');
    const target = screen.getByTestId('model-diagram-column-dCalendario-Mês/Ano');
    fireEvent.dragStart(source);
    fireEvent.drop(target);
    expect(onCreateFromDrag).toHaveBeenCalledWith('fAberturas', 'Mês/Ano', 'dCalendario', 'Mês/Ano');
  });

  it('soltar uma coluna arrastada direto no cartão usa a primeira coluna da tabela de destino', () => {
    const onCreateFromDrag = vi.fn();
    render(<ModelDiagram tables={[fAberturas, dCalendario]} relationships={[]} onEditRelationship={vi.fn()} onCreateFromDrag={onCreateFromDrag} onMoveTable={vi.fn()} />);
    const source = screen.getByTestId('model-diagram-column-fAberturas-Mês/Ano');
    const targetCard = screen.getByTestId('model-diagram-table-dCalendario');
    fireEvent.dragStart(source);
    fireEvent.drop(targetCard);
    expect(onCreateFromDrag).toHaveBeenCalledWith('fAberturas', 'Mês/Ano', 'dCalendario', 'Mês/Ano');
  });
});
