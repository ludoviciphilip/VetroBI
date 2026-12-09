# Pushdown DuckDB — estado (v0.14 Rodada 1, Frente H)

Módulo: `src-tauri/src/dax/pushdown/`. Ponto de chamada:
`src-tauri/src/dax/query_planner::execute_visual_query_with_conn`. Regra de
ouro: o resultado (categorias, séries, `category_keys`/`legend_keys`, BLANK,
membro "(Em branco)"/"Sem dados", agrupamento de texto sem diferenciar
maiúsculas, ordenação) tem que ser IDÊNTICO ao do motor DAX genérico; na
dúvida, `try_pushdown` recusa com uma mensagem de motivo e
`execute_visual_query_with_conn` cai para o motor DAX sem aproximar.

## Suportado (Pushdown 2, rodada 1 + rodada 2 — partes de data)

1. **Legenda / segunda dimensão** (`legend_field`) — grade categoria x
   legenda com `GROUP BY cat, leg`, uma série por membro de legenda. O
   `Joiner` agora junta até 2 tabelas extras (categoria + legenda), não só
   1. Particularidade importante: uma legenda BRANCA (FK órfã ou valor
      branco na própria coluna) é EXCLUÍDA da computação inteira — não vira
      um "Sem dados" como a categoria —, porque o ramo de legenda do motor
      DAX nunca inclui um membro de legenda branco em `leg_entries`, então
      nenhuma linha com legenda branca entra em NENHUMA célula. Testado em
      `legend_field_blank_legend_excluded_entirely_not_folded_into_sem_dados`.
   - Recusa quando: Date em qualquer eixo, `sortByColumn` em qualquer eixo
     (combinação fora de escopo), colisão de maiúsculas/minúsculas em
     texto, mais de 2 tabelas extras.
2. **`sortByColumn`** na categoria (ex.: "Janeiro".."Dezembro" ordenado pelo
   número do mês, não alfabeticamente). `GROUP BY cat, sort_col ORDER BY
   (cat IS NULL) DESC, sort_col ASC`.
   - Recusa quando: a coluna de ordenação tem um valor em branco para um
     valor de categoria NÃO branco (o motor genérico cai para a própria
     chave da categoria linha a linha — um único `ORDER BY` SQL não
     expressa esse fallback por linha), ou a coluna de ordenação é
     Date/Currency, ou é combinada com `legend_field`.
3. **Medidas compostas** — `+`, `-`, `*`, `/` e `DIVIDE(num, den, [alt])`
   combinando (recursivamente) agregações simples (`SUM`/`COUNT`/
   `COUNTROWS`/`DISTINCTCOUNT`/`MIN`/`MAX`/`AVERAGE`), cada uma opcionalmente
   dentro de um `CALCULATE` com filtro simples — ex.: `DIVIDE(SUM(a) -
   SUM(b), SUM(a))`. Tradução recursiva em
   `pushdown::translate::translate_measure_body`, espelhando
   `DaxValue::dax_add/sub/mul/div` e a semântica de `DIVIDE` (BLANK/denominador
   zero -> alternativa, default BLANK).
   - Recusa qualquer forma fora desse subconjunto (referência a outra
     medida, `FILTER`/`SUMX` com tabela, etc.) — ver
     `composite_measure_unsupported_shape_rejects_and_dax_fallback_is_correct`.
4. **Partes de data / hierarquia automática** (`category_levels` com UM
   nível, `date_part` = "year"/"quarter"/"month"/"day") — `GROUP BY
   EXTRACT(<PARTE> FROM col)`, via `pushdown::datetime::date_part_sql_expr`.
   Espelha `query_planner::date_part_of` bit a bit: o rótulo é o NÚMERO em
   texto ("3", nunca "Março" — o motor genérico também não produz nome de
   mês, só o número; é o frontend (`formatDatePartLabel` em
   `src/lib/drill.ts`) que deriva o nome a partir da chave tipada), a
   ordenação é numérica, data em branco vira rótulo vazio + chave `null`
   (não "Sem dados" — essa é uma regra só do eixo categoria "normal"),
   funciona para datas antes de 1900 (serial negativo).
   - Recusa quando: `category_levels` com 2+ níveis (drill/"expandir todos
     os níveis" — fica inteiro no motor DAX, ver item "Matriz e drill"),
     um nível sem `date_part` (nível simples), `date_part` desconhecido, ou
     a coluna não é Date.
5. **`between` em Date** — os dois limites convertidos para
   `TO_TIMESTAMP(...)` via `pushdown::datetime::serial_to_sql_literal`
   (aceita serial DAX cru OU string ISO, as duas formas que
   `DaxValue::from_json_as` aceita para uma coluna Date), comparável
   direto contra a coluna `DATE`/`TIMESTAMP` nativa do DuckDB. Funciona
   para datas antes de 1900 (segundos de época negativos — é só aritmética,
   sem tabela de calendário).
6. **`between` em Text** — usa a ordenação REAL que o filtro de intervalo do
   motor genérico usa (`FilterContext::range_filters` compara via
   `ValueKey::Text`, que já dobra para minúsculas e corta espaços em
   `DaxValue::value_key()`), não a comparação `<`/`>` sem diferenciar caixa
   dos operadores escalares do DAX (essa, sim, é case-sensitive —
   `evaluator::compare_dax_values`). Reusa `literal::text_norm_sql`/
   `text_norm_literal` (já existentes para `=`/`IN`).
7. **Agrupamento por Currency** — a coluna crua do DuckDB guarda o decimal
   puro (não o inteiro ×10 000 do `DaxValue::Currency`), então o `GROUP BY`
   usa `ROUND(CAST(col AS DOUBLE) * 10000.0) / 10000.0`
   (`pushdown::group_expr_for_type`) para igualar a mesma granularidade de
   4 casas decimais — sem isso, dois valores crus a menos de meio centavo
   de distância (ex. 19,99001 e 19,98999) virariam duas categorias no SQL
   em vez de uma só, como o motor DAX produz. Filtros (`=`/`IN`/`between`)
   em coluna Currency continuam recusados — só o agrupamento foi pedido.

`between` (filtro "Entre") em colunas Integer/Decimal/Boolean já existia
(v0.11 Frente H); não mudou nesta rodada.

## Deixado de fora (continua no motor DAX) — e por quê

- **Agrupamento simples (sem `date_part`) por Date**: a coluna de categoria
  "normal" (`x_axis_field` direto, sem hierarquia) continua recusando Date —
  precisaria de uma regra de rótulo/ordenação própria (formato de data
  completo, não o número EXTRACT) que não foi pedida nesta rodada.
- **Matriz e drill** (`matrix_rows`, ou `category_levels` com 2+ níveis —
  "expandir todos os níveis"): a V014 pede isso só "onde o subtotal é
  recalculado pelo motor em cada nó (nunca somando os filhos)". Em SQL isso
  corresponderia a `GROUP BY ROLLUP(nivel1, nivel2, ...)`, que de fato
  recalcula cada subtotal a partir das linhas brutas — o que funcionaria até
  para `AVERAGE`/`DISTINCTCOUNT`, que não são somáveis. Mas a estrutura de
  resultado (`NativeMatrixResult`, árvore com expand/collapse por caminho,
  subtotal de coluna independente do de linha, `matrix_expanded`/
  `matrix_collapsed`/`matrix_column_*`) é bem mais rica que o grid
  categoria/legenda deste módulo, e replicar seu contrato exatamente
  (inclusive export, frente I) arriscaria o "nunca aproxima". Como a V014
  explicitamente permite deixar a matriz no motor DAX quando não há
  garantia, essa é a escolha — documentada aqui em vez de uma tentativa
  parcial sem teste diferencial completo.
- **Filtros `=`/`IN`/`CALCULATE` em coluna Currency**: ver item 7 acima —
  precisariam da mesma quantização de 4 casas decimais em todo literal, sem
  teste diferencial dedicado ainda; só o `GROUP BY` foi coberto.

## Teste diferencial e bench

- `pushdown/tests_differential.rs`: todo item novo tem pelo menos um caso de
  aceitação (paridade bit-a-bit com o motor DAX, incluindo `category_keys`/
  `legend_keys`) e um caso de recusa (a combinação fora de escopo cai para o
  motor DAX com o mesmo resultado). `pushdown/datetime.rs` tem testes
  unitários próprios para a conversão serial<->SQL (sem precisar de conexão
  DuckDB), incluindo uma data antes de 1900.
- `pushdown/bench.rs`, release, 1M linhas:
  - `bench_pushdown_vs_dax_1_million_rows` (agrupamento simples, já
    existente): pushdown ~6-14 ms vs motor DAX ~165-389 ms.
  - `bench_legend_pushdown_vs_dax_1_million_rows` (100 categorias x 10
    legendas): pushdown ~26-110 ms vs motor DAX ~16,7-42,5 s.
  - `bench_date_part_year_pushdown_vs_dax_1_million_rows` (GROUP BY year,
    ~27 anos distintos): pushdown ~10-12 ms vs motor DAX ~790-810 ms
    (carga + consulta) — ~65-80x.
