import { describe, it, expect } from 'vitest';
import { Table, Relationship } from '../../types/bi';
import {
  classifyTableRole,
  findActiveRelationshipConflict,
  dedupeActiveRelationships,
  activateRelationshipExclusive,
  suggestCardinality,
  checkRelationshipCardinality,
  effectiveFilterSides,
  describeFilterDirection,
} from '../relationshipRules';

function col(name: string, dataType: any = 'text') {
  return { id: name, name, originalName: name, dataType };
}

function makeTable(id: string, name: string, columns: any[], rows: Record<string, any>[], extra: Partial<Table> = {}): Table {
  return { id, name, originalName: name, columns, rows, ...extra } as Table;
}

// Reproduz o cenário do print anexo pelo Luis: fLançamentos, dCategorias,
// dCalendario, Medidas, dEstrutura, fAberturas — todas apareciam "FATO".
describe('classifyTableRole (bug #3a — selo FATO em tudo)', () => {
  const dCalendario = makeTable(
    'dCalendario',
    'dCalendario',
    [col('Data', 'date')],
    Array.from({ length: 275 }, (_, i) => ({ Data: `2026-01-${(i % 28) + 1}` }))
  );
  const fAberturas = makeTable(
    'fAberturas',
    'fAberturas',
    [col('Data', 'date')],
    Array.from({ length: 8 }, (_, i) => ({ Data: `2026-${i + 1}-01` }))
  );
  const dCategorias = makeTable('dCategorias', 'dCategorias', [col('Categoria')], [{ Categoria: 'A' }, { Categoria: 'B' }]);
  const fLancamentos = makeTable('fLancamentos', 'fLancamentos', [col('Categoria')], [{ Categoria: 'A' }, { Categoria: 'A' }]);
  const medidas = makeTable('Medidas', 'Medidas', [], []);
  const dEstrutura = makeTable('dEstrutura', 'dEstrutura', [col('Linha')], [{ Linha: 'x' }]); // sem relacionamento

  const relationships: Relationship[] = [
    {
      id: 'r1',
      fromTable: 'fLancamentos',
      fromColumn: 'Categoria',
      toTable: 'dCategorias',
      toColumn: 'Categoria',
      cardinality: 'N:1',
      crossFilterDirection: 'single',
      isActive: true,
    },
    {
      id: 'r2',
      fromTable: 'dCalendario',
      fromColumn: 'Data',
      toTable: 'fAberturas',
      toColumn: 'Data',
      cardinality: '1:N',
      crossFilterDirection: 'single',
      isActive: true,
    },
  ];

  const tables = [fLancamentos, dCategorias, dCalendario, medidas, dEstrutura, fAberturas];

  it('marca MEDIDAS para a tabela só de medidas', () => {
    expect(classifyTableRole(medidas, relationships, tables)).toBe('MEDIDAS');
  });

  it('marca DIMENSÃO para o lado 1 (dCategorias, dCalendario)', () => {
    expect(classifyTableRole(dCategorias, relationships, tables)).toBe('DIMENSÃO');
    expect(classifyTableRole(dCalendario, relationships, tables)).toBe('DIMENSÃO');
  });

  it('marca FATO para o lado N (fLancamentos, fAberturas)', () => {
    expect(classifyTableRole(fLancamentos, relationships, tables)).toBe('FATO');
    expect(classifyTableRole(fAberturas, relationships, tables)).toBe('FATO');
  });

  it('tabela sem relacionamento nenhum não é marcada FATO', () => {
    expect(classifyTableRole(dEstrutura, relationships, tables)).not.toBe('FATO');
  });
});

describe('múltiplos relacionamentos ativos no mesmo par (bug #3b)', () => {
  const dCalendario = makeTable('t_cal', 'dCalendario', [col('Data', 'date'), col('Mês/Ano.1')], []);
  const fAberturas = makeTable('t_ab', 'fAberturas', [col('Data', 'date'), col('Mês/Ano')], []);
  const tables = [dCalendario, fAberturas];

  const relActiva: Relationship = {
    id: 'rel_a',
    fromTable: 'dCalendario',
    fromColumn: 'Data',
    toTable: 'fAberturas',
    toColumn: 'Data',
    cardinality: '1:N',
    crossFilterDirection: 'single',
    isActive: true,
  };

  it('detecta conflito ao tentar ativar um segundo relacionamento no mesmo par', () => {
    const candidate: Relationship = {
      id: 'rel_b',
      fromTable: 'dCalendario',
      fromColumn: 'Mês/Ano.1',
      toTable: 'fAberturas',
      toColumn: 'Mês/Ano',
      cardinality: 'N:1',
      crossFilterDirection: 'single',
      isActive: true,
    };
    const conflict = findActiveRelationshipConflict([relActiva], tables, candidate);
    expect(conflict?.id).toBe('rel_a');
  });

  it('dedupeActiveRelationships mantém só o primeiro ativo do par (estado salvo com duplicados)', () => {
    const relB: Relationship = { ...relActiva, id: 'rel_b', fromColumn: 'Mês/Ano.1', toColumn: 'Mês/Ano' };
    const relC: Relationship = {
      ...relActiva,
      id: 'rel_c',
      fromTable: 'fAberturas',
      toTable: 'dCalendario',
      crossFilterDirection: 'both',
    };
    const { relationships, deactivatedIds } = dedupeActiveRelationships([relActiva, relB, relC], tables);
    expect(relationships.find(r => r.id === 'rel_a')?.isActive).toBe(true);
    expect(relationships.find(r => r.id === 'rel_b')?.isActive).toBe(false);
    expect(relationships.find(r => r.id === 'rel_c')?.isActive).toBe(false);
    expect(deactivatedIds.sort()).toEqual(['rel_b', 'rel_c']);
  });

  it('activateRelationshipExclusive ativa um e desativa o resto do par', () => {
    const relB: Relationship = { ...relActiva, id: 'rel_b', isActive: false, fromColumn: 'Mês/Ano.1', toColumn: 'Mês/Ano' };
    const next = activateRelationshipExclusive([relActiva, relB], tables, 'rel_b');
    expect(next.find(r => r.id === 'rel_b')?.isActive).toBe(true);
    expect(next.find(r => r.id === 'rel_a')?.isActive).toBe(false);
  });
});

describe('suggestCardinality (bug #3c)', () => {
  it('sugere 1:N quando a tabela de origem tem valores únicos (caso dCalendario/fAberturas)', () => {
    const dCalendario = makeTable(
      't_cal',
      'dCalendario',
      [col('Data', 'date')],
      Array.from({ length: 275 }, (_, i) => ({ Data: `d${i}` })) // 275 valores únicos
    );
    const fAberturas = makeTable(
      't_ab',
      'fAberturas',
      [col('Data', 'date')],
      [
        { Data: 'd0' }, { Data: 'd0' }, { Data: 'd1' }, { Data: 'd1' },
        { Data: 'd2' }, { Data: 'd2' }, { Data: 'd3' }, { Data: 'd3' },
      ]
    );
    const suggestion = suggestCardinality(dCalendario, 'Data', fAberturas, 'Data');
    expect(suggestion.cardinality).toBe('1:N');
    expect(suggestion.fromIsUnique).toBe(true);
  });

  it('sugere N:1 quando é o destino que tem valores únicos', () => {
    const a = makeTable('a', 'a', [col('x')], [{ x: 1 }, { x: 1 }, { x: 2 }]);
    const b = makeTable('b', 'b', [col('x')], [{ x: 1 }, { x: 2 }]);
    expect(suggestCardinality(a, 'x', b, 'x').cardinality).toBe('N:1');
  });

  // v0.12.1 item (4) do pedido do Luis: a sugestão precisa propor 1:1
  // quando as duas colunas candidatas são únicas dos dois lados — ex.:
  // fAberturas[Data] <-> dCalendario[Data] (cada um só aparece uma vez).
  it('sugere 1:1 quando as duas colunas são únicas (fAberturas[Data] <-> dCalendario[Data])', () => {
    const fAberturas = makeTable('t_ab', 'fAberturas', [col('Data', 'date')], [
      { Data: '2026-04-01' }, { Data: '2026-05-01' }, { Data: '2026-11-01' },
    ]);
    const dCalendario = makeTable('t_cal', 'dCalendario', [col('Data', 'date')], [
      { Data: '2026-04-01' }, { Data: '2026-05-01' }, { Data: '2026-11-01' },
    ]);
    const suggestion = suggestCardinality(fAberturas, 'Data', dCalendario, 'Data');
    expect(suggestion.cardinality).toBe('1:1');
    expect(suggestion.fromIsUnique).toBe(true);
    expect(suggestion.toIsUnique).toBe(true);
  });
});

// v0.12.1 — bug novo relatado pelo Luis: ele trocou o relacionamento para
// fAberturas[Mês/Ano] -> dCalendario[Mês/Ano], N:1, direção Única, e o
// card continuou somando tudo. Causa: dCalendario[Mês/Ano] tem valores
// repetidos (não é único), então a cardinalidade N:1 (que declara
// dCalendario como o lado "1") contradiz os dados — o Power BI recusaria
// isso na criação; o VetroBI v0.12.0 deixava passar e o motor Rust
// invertia o lado em silêncio (bug corrigido em `dax/mod.rs`). A UI tem
// de recusar essa escolha ANTES de chegar no Rust.
describe('checkRelationshipCardinality (bug novo do Luis — validação como no Power BI)', () => {
  // dCalendario: 2 datas por mês (Mês/Ano repetido) — igual ao projeto real.
  const dCalendario = makeTable(
    't_cal',
    'dCalendario',
    [col('Data', 'date'), col('MesAno')],
    [
      { Data: '2026-04-01', MesAno: 'Abr/2026' }, { Data: '2026-04-15', MesAno: 'Abr/2026' },
      { Data: '2026-11-01', MesAno: 'Nov/2026' }, { Data: '2026-11-15', MesAno: 'Nov/2026' },
    ]
  );
  // fAberturas: Data e MesAno únicos, 1 linha por mês.
  const fAberturas = makeTable(
    't_ab',
    'fAberturas',
    [col('Data', 'date'), col('MesAno')],
    [
      { Data: '2026-04-01', MesAno: 'Abr/2026', Valor: 124941.54 },
      { Data: '2026-11-01', MesAno: 'Nov/2026', Valor: 184830 },
    ]
  );

  it('recusa N:1 fAberturas[MesAno] -> dCalendario[MesAno] (dCalendario repete valores)', () => {
    const result = checkRelationshipCardinality(fAberturas, 'MesAno', dCalendario, 'MesAno', 'N:1');
    expect(result.valid).toBe(false);
    expect(result.message).toContain('dCalendario[MesAno]');
    expect(result.message).toContain('valores repetidos');
    // Os dados sugerem o sentido contrário: dCalendario único? Não — aqui
    // quem é único é fAberturas, então a sugestão é 1:N (fAberturas = lado 1).
    expect(result.suggested).toBe('1:N');
  });

  it('aceita N:1 dCalendario[MesAno] -> fAberturas[MesAno] (fAberturas é o lado 1, de fato único)', () => {
    const result = checkRelationshipCardinality(dCalendario, 'MesAno', fAberturas, 'MesAno', 'N:1');
    expect(result.valid).toBe(true);
  });

  it('recusa 1:1 quando um dos lados repete valores', () => {
    const result = checkRelationshipCardinality(dCalendario, 'MesAno', fAberturas, 'MesAno', '1:1');
    expect(result.valid).toBe(false);
    expect(result.message).toContain('dCalendario[MesAno]');
  });

  it('aceita 1:1 fAberturas[Data] <-> dCalendario[Data] quando os dois são únicos', () => {
    const dCalUnico = makeTable('t_cal2', 'dCalendario', [col('Data', 'date')], [
      { Data: '2026-04-01' }, { Data: '2026-11-01' },
    ]);
    const result = checkRelationshipCardinality(fAberturas, 'Data', dCalUnico, 'Data', '1:1');
    expect(result.valid).toBe(true);
  });

  it('sem amostra suficiente (tabela vazia), não bloqueia — mantém o comportamento atual', () => {
    const empty = makeTable('t_empty', 'vazia', [col('x')], []);
    const result = checkRelationshipCardinality(empty, 'x', fAberturas, 'MesAno', 'N:1');
    expect(result.valid).toBe(true);
  });
});

describe('effectiveFilterSides / describeFilterDirection (v0.12.1 — sentido real do filtro)', () => {
  it('N:1 honra o `to_table` declarado como lado 1, nunca inverte pela unicidade dos dados', () => {
    const rel: Relationship = {
      id: 'r', fromTable: 'fAberturas', fromColumn: 'MesAno', toTable: 'dCalendario', toColumn: 'MesAno',
      cardinality: 'N:1', crossFilterDirection: 'single', isActive: true,
    };
    expect(effectiveFilterSides(rel)).toEqual({ oneTable: 'dCalendario', manyTable: 'fAberturas', fromIsOne: false });
    expect(describeFilterDirection(rel)).toBe('filtra: dCalendario → fAberturas');
  });

  it('1:N honra o `from_table` declarado como lado 1', () => {
    const rel: Relationship = {
      id: 'r', fromTable: 'dCalendario', fromColumn: 'MesAno', toTable: 'fAberturas', toColumn: 'MesAno',
      cardinality: '1:N', crossFilterDirection: 'both', isActive: true,
    };
    expect(effectiveFilterSides(rel)).toEqual({ oneTable: 'dCalendario', manyTable: 'fAberturas', fromIsOne: true });
    expect(describeFilterDirection(rel)).toBe('filtra: dCalendario ↔ fAberturas');
  });

  it('1:1 é sempre bidirecional na descrição, mesmo com direção declarada "single"', () => {
    const rel: Relationship = {
      id: 'r', fromTable: 'fAberturas', fromColumn: 'Data', toTable: 'dCalendario', toColumn: 'Data',
      cardinality: '1:1', crossFilterDirection: 'single', isActive: true,
    };
    expect(describeFilterDirection(rel)).toBe('filtra: dCalendario ↔ fAberturas');
  });
});
