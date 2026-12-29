// SPDX-License-Identifier: 0BSD
// @vitest-environment jsdom
import { describe, it, expect, beforeEach } from 'vitest';
import { render, screen, fireEvent, cleanup } from '@testing-library/react';
import { GovernanceView } from '../GovernanceView';
import { recordQueryMetric, queryPath } from '../../report/visuals/queryMetric';
import { useBiStore } from '../../../store/useBiStore';

const result = (engine: string, diagnostic?: string) => ({
  categories: ['a'],
  series: [],
  queryTimeMs: 3,
  engine,
  diagnostic,
});

describe('Performance Analyzer: path and refusal reason per visual', () => {
  beforeEach(() => {
    cleanup();
    useBiStore.setState({ performanceMetrics: [], language: 'pt-BR' });
  });

  it('classifies the path the Rust planner reports', () => {
    expect(queryPath('duckdb')).toBe('duckdb');
    expect(queryPath('rust-native', 'caminho rápido (estrela); motivo')).toBe('fastPath');
    expect(queryPath('rust-native', 'RLS ativa')).toBe('daxEngine');
  });

  it('shows each visual with its path and reason', () => {
    recordQueryMetric({ id: '1', title: 'Vendas' }, result('duckdb'));
    recordQueryMetric({ id: '2', title: 'DRE' }, result('rust-native', 'RLS ativa'));
    recordQueryMetric({ id: '3', title: 'Margem' }, result('duckdb', "parte no motor DAX: medida 'x'"));
    render(<GovernanceView />);
    fireEvent.click(screen.getByText('Performance Analyzer'));
    expect(screen.getByText('DuckDB')).toBeTruthy();
    expect(screen.getByText('Motor DAX')).toBeTruthy();
    expect(screen.getByText('DuckDB (parcial)')).toBeTruthy();
    expect(screen.getByText('RLS ativa')).toBeTruthy();
    expect(screen.getByText("parte no motor DAX: medida 'x'")).toBeTruthy();
  });
});
