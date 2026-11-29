/**
 * v0.12 Frente "blank member UI": um único lugar para reconhecer e traduzir
 * o membro em branco da dimensão (linhas órfãs do fato, FK sem
 * correspondência — ver `docs/V012.md` item B/matriz) em todos os visuais
 * não-matriz (gráfico, legenda, segmentador, cartão, tabela).
 *
 * Duas fontes de sinal, de qualidades BEM diferentes:
 * - Matriz (`HierarchicalMatrix.tsx`): o nó carrega `key === null` (JSON
 *   null), sintetizado pelo motor Rust (`matrix_columns.rs`,
 *   `collect_groups_with_blank`) tanto para uma linha de dimensão
 *   literalmente em branco quanto para o bucket sintético de órfãos — sinal
 *   ROBUSTO, nunca confundido com uma string real "Sem dados" nos dados
 *   (que teria `key` igual à própria string, não `null`).
 * - Gráfico/legenda/segmentador (`query_planner.rs::collect_sorted_entries`,
 *   caminho SEM matriz): o Rust não expõe `category_keys` nesse caminho
 *   (sempre `[]` — ver `NativeVisualQueryResult.categoryKeys` nos 4 lugares
 *   onde esse caminho monta o resultado), então o único sinal disponível no
 *   front-end é o RÓTULO em si, que o motor usa como \"Sem dados\" tanto para
 *   o bucket do membro em branco quanto — por colisão de chave no
 *   `HashMap<String, ...>` de `collect_sorted_entries` — para uma linha real
 *   cujo valor de categoria seja literalmente a string "Sem dados". Essa
 *   ambiguidade já existe no motor (fora do território desta frente:
 *   `query_planner.rs`); o melhor que esta camada pode fazer sem tocar lá é
 *   reconhecer o sentinela do motor de forma EXPLÍCITA (não mais ignorando
 *   o clique) e documentar o caso-limite.
 */

/** Sentinela interno do motor Rust para o bucket do membro em branco nos
 * caminhos SEM matriz (`query_planner.rs`, `collect_sorted_entries` e
 * `matrix_columns::BLANK_BUCKET_LABEL`, mantidos iguais de propósito). */
export const BACKEND_BLANK_BUCKET_LABEL = 'Sem dados';

/** Sentinela TS (`engine/drill.ts::BLANK_LABEL`), gerado no front-end para
 * o caminho de níveis/drill (`concatLevelLabels`/`levelValueLabel`) quando
 * a chave do nível é `null`/`undefined`/`''` — robusto (vem de `key`, não
 * de uma string ambígua), mas ainda pré-tradução; precisa do mesmo
 * tratamento de exibição que o sentinela do Rust acima. */
const TS_DRILL_BLANK_LABEL = '(Em branco)';

/** Placeholder interno (nunca visível, nunca colide com dado real nem com o
 * sentinela acima) para "este visual não tem NENHUM dado" — nunca deve ser
 * tratado como o membro em branco (que TEM valor, só não tem categoria). */
export const NO_DATA_PLACEHOLDER = '\u0000__vetrobi_no_data_placeholder__';

/** `true` quando `label` é um dos sentinelas (Rust ou TS/drill) para o
 * membro em branco. Ver a ressalva de ambiguidade no comentário do módulo
 * — use o sinal baseado em `key === null` sempre que disponível (matriz, ou
 * o caminho de níveis/drill que já expõe `categoryKeys`). */
export function isBlankMemberLabel(label: unknown): boolean {
  return label === BACKEND_BLANK_BUCKET_LABEL || label === TS_DRILL_BLANK_LABEL;
}

/** Rótulo para EXIBIÇÃO (eixo, legenda, tooltip, segmentador, tabela,
 * cartão): troca o sentinela do motor pela tradução ativa; qualquer outro
 * valor (inclusive uma string real "Sem dados" que o motor não tenha
 * confundido com o bucket) passa direto. */
export function displayCategoryLabel(label: string, blankText: string): string {
  return isBlankMemberLabel(label) ? blankText : label;
}

/** Valor a mandar para `setCrossFilter`/`Filter.value` quando o usuário
 * clica/seleciona uma categoria: o membro em branco vira `null` — o
 * sentinela que o Rust já entende (`ValueKey::Blank`,
 * `DaxModel::blank_member_visible` em `dax/mod.rs`) — nunca a string, para
 * que o filtro realmente inclua os órfãos do fato, como no Power BI. */
export function filterValueForCategoryLabel(label: unknown): unknown {
  return isBlankMemberLabel(label) ? null : label;
}

/** Mesma troca, para uma lista de valores de filtro nativo (`values` do
 * segmentador/`in`): cada ocorrência do sentinela volta a ser `null` antes
 * de ir para o Rust (`toNativeFilters`/`NativeFilterInput`). */
export function normalizeNativeFilterValues(values: unknown[]): unknown[] {
  return values.map(v => (isBlankMemberLabel(v) ? null : v));
}
