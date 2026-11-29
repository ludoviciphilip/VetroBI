import { describe, it, expect } from 'vitest';
import { validateDax } from '../validator';
import { Table } from '../../../types/bi';

// Bug relatado pelo Luis (build 0.12.0-teste.1, projeto Rhino): o editor de
// medida mostrava "A coluna [] não existe na tabela ..." com o nome da
// coluna VAZIO para uma fórmula sintaticamente válida, junto com "Sintaxe
// DAX válida" logo abaixo (CustomMeasureModal usa o motor nativo via
// validateDaxFormula, mas o FormulaEditor sempre roda validateDax/TS em
// paralelo — ver src/components/shared/FormulaEditor.tsx).
//
// Causa raiz: parser.ts, case 'TABLE_REF', emite um nó ColumnRef{table,
// column: ''} para uma referência de tabela sozinha entre aspas (ex.:
// primeiro argumento de SUMX/FILTER/ALL). O validador tratava esse nó como
// uma referência de COLUNA de nome vazio e não achava a coluna "" na
// tabela. Reproduz com QUALQUER nome de tabela (acentuado ou não) — não é
// um problema de normalização Unicode nem de corte por byte.
const makeTable = (name: string, columnNames: string[]): Table =>
  ({
    id: name,
    name,
    originalName: name,
    columns: columnNames.map((c, i) => ({ id: `c${i}`, name: c, originalName: c, dataType: 'text' as const })),
    rows: [],
  }) as any;

describe('validator: bare table reference as SUMX/FILTER/ALL first arg', () => {
  it('não acusa "coluna [] não existe" para SUMX(\'Tabela\', ...) com nome simples', () => {
    const table = makeTable('fVendas', ['Valor', 'Tipo']);
    const res = validateDax(
      `SUMX('fVendas', 'fVendas'[Valor] * IF('fVendas'[Tipo] == "Entrada", 1, -1))`,
      [table],
      []
    );
    expect(res.isValid).toBe(true);
    expect(res.errorMessage).toBeUndefined();
  });

  it('reproduz com nomes acentuados e quebras de linha, como no print do Luis', () => {
    const table = makeTable('fLançamentos', ['Data', 'Descrição', 'Valor', 'Categoria', 'Tipo']);
    const formula = `SUMX(\n'fLançamentos',\n'fLançamentos'[Valor] * IF ( 'fLançamentos'[Tipo] == "Entrada", 1, -1 )\n)`;
    const res = validateDax(formula, [table], []);
    expect(res.isValid).toBe(true);
    expect(res.referencedColumns).toEqual(expect.arrayContaining(['Valor', 'Tipo']));
    expect(res.referencedTables).toContain('fLançamentos');
  });

  it('ainda acusa coluna inexistente de verdade (nome não vazio)', () => {
    const table = makeTable('fVendas', ['Valor']);
    const res = validateDax(`SUMX('fVendas', 'fVendas'[NaoExiste])`, [table], []);
    expect(res.isValid).toBe(false);
    expect(res.errorMessage).toContain('[NaoExiste]');
  });

  it('FILTER/ALL com tabela sozinha também não acusam coluna vazia', () => {
    const table = makeTable('dCategorias', ['Categoria']);
    expect(validateDax(`COUNTROWS(FILTER('dCategorias', TRUE()))`, [table], []).isValid).toBe(true);
    expect(validateDax(`COUNTROWS(ALL('dCategorias'))`, [table], []).isValid).toBe(true);
  });
});
