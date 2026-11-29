/**
 * v0.12 (membro em branco): funções puras de `blankMember.ts` — o único
 * lugar que reconhece o sentinela do motor ("Sem dados", `query_planner.rs`/
 * `matrix_columns::BLANK_BUCKET_LABEL`) e o do caminho de drill TS
 * ("(Em branco)", `engine/drill.ts::BLANK_LABEL`), e troca ambos por `null`
 * (o sentinela BLANK real que o Rust entende) nos filtros.
 */
import { describe, expect, it } from 'vitest';
import {
  BACKEND_BLANK_BUCKET_LABEL,
  NO_DATA_PLACEHOLDER,
  displayCategoryLabel,
  filterValueForCategoryLabel,
  isBlankMemberLabel,
  normalizeNativeFilterValues,
} from '../blankMember';

describe('isBlankMemberLabel', () => {
  it('reconhece o sentinela do motor Rust ("Sem dados")', () => {
    expect(isBlankMemberLabel(BACKEND_BLANK_BUCKET_LABEL)).toBe(true);
    expect(isBlankMemberLabel('Sem dados')).toBe(true);
  });

  it('reconhece o sentinela TS do caminho de drill ("(Em branco)")', () => {
    expect(isBlankMemberLabel('(Em branco)')).toBe(true);
  });

  it('não confunde outras strings, nem o placeholder de "sem dados nenhum"', () => {
    expect(isBlankMemberLabel('Produto X')).toBe(false);
    expect(isBlankMemberLabel(NO_DATA_PLACEHOLDER)).toBe(false);
    expect(isBlankMemberLabel(null)).toBe(false);
    expect(isBlankMemberLabel(undefined)).toBe(false);
    expect(isBlankMemberLabel(0)).toBe(false);
  });
});

describe('displayCategoryLabel', () => {
  it('troca o sentinela pela tradução ativa, nos três idiomas', () => {
    expect(displayCategoryLabel('Sem dados', '(Em branco)')).toBe('(Em branco)');
    expect(displayCategoryLabel('Sem dados', '(Blank)')).toBe('(Blank)');
    expect(displayCategoryLabel('Sem dados', '(En blanco)')).toBe('(En blanco)');
  });

  it('passa direto qualquer outro rótulo', () => {
    expect(displayCategoryLabel('Produto X', '(Em branco)')).toBe('Produto X');
  });
});

describe('filterValueForCategoryLabel', () => {
  it('membro em branco vira null (nunca a string)', () => {
    expect(filterValueForCategoryLabel('Sem dados')).toBeNull();
    expect(filterValueForCategoryLabel('(Em branco)')).toBeNull();
  });

  it('um valor real passa direto, inclusive um número ou outra string', () => {
    expect(filterValueForCategoryLabel('Produto X')).toBe('Produto X');
    expect(filterValueForCategoryLabel(42)).toBe(42);
  });
});

describe('normalizeNativeFilterValues (segmentador -> Rust)', () => {
  it('troca a string sentinela por null numa lista de seleção', () => {
    expect(normalizeNativeFilterValues(['A', 'Sem dados', 'B'])).toEqual(['A', null, 'B']);
  });

  it('não altera uma lista sem o sentinela', () => {
    expect(normalizeNativeFilterValues(['A', 'B'])).toEqual(['A', 'B']);
  });
});
