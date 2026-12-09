# Pushdown DuckDB — estado (v0.14 Rodada 1, Frente H)

Módulo: `src-tauri/src/dax/pushdown/`. Ponto de chamada:
`src-tauri/src/dax/query_planner::execute_visual_query_with_conn`. Regra de
ouro: o resultado (categorias, séries, `category_keys`/`legend_keys`, BLANK,
membro "(Em branco)"/"Sem dados", agrupamento de texto sem diferenciar
maiúsculas, ordenação) tem que ser IDÊNTICO ao do motor DAX genérico; na
dúvida, `try_pushdown` recusa com uma mensagem de motivo e
`execute_visual_query_with_conn` cai para o motor DAX sem aproximar.

## Suportado nesta rodada (Pushdown 2)

1. **Legenda / segunda dimensão** (`legend_field`) — grade categoria x
   legenda com `GROUP BY cat, leg`, uma série por membro de legenda. O
   `Joiner` agora junta até 2 tabelas extras (categoria + legenda), não só
   1. Particularidade importante: uma legenda BRANCA (FK órfã ou valor
      branco na própria coluna) é EXCLUÍDA da computação inteira — não vira
      um "Sem dados" como a categoria —, porque o ramo de legenda do motor
      DAX nunca inclui um membro de legenda branco em `leg_entries`, então
      nenhuma linha com legenda branca entra em NENHUMA célula. Testado em
      `legend_field_blank_legend_excluded_entirely_not_folded_into_sem_dados`.
   - Recusa quando: Date/Currency em qualquer eixo, `sortByColumn` em
     qualquer eixo (combinação fora de escopo nesta rodada), colisão de
     maiúsculas/minúsculas em texto, mais de 2 tabelas extras.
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

`between` (filtro "Entre") em colunas Integer/Decimal/Boolean já existia
(v0.11 Frente H); não mudou nesta rodada.

## Deixado de fora desta rodada (continua no motor DAX) — e por quê

- **Partes de data / hierarquia automática** (`category_levels`/
  `matrix_rows` com `date_part` Ano/Trimestre/Mês): a API só expõe isso via
  `category_levels`/`matrix_rows`, que hoje são rejeitados em bloco no topo
  de `try_pushdown`. Dar suporte precisaria: (1) desfazer essa rejeição só
  para o caso de 1 nível, (2) converter o serial DAX/Excel para `DATE` do
  DuckDB (a tabela já guarda `DATE`/`TIMESTAMP` nativo, então o literal de
  filtro precisaria da mesma conversão de época que `duckdb_load.rs` usa:
  `SERIAL_EPOCH_OFFSET_DAYS = 25569`), e (3) replicar a ordenação numérica
  (Jan..Dez, não alfabética) e o corte de ano fiscal de
  `query_planner::date_part_of`/`functions::serial_to_civil`. Combinado com
  o escopo já grande desta rodada (legenda + sortByColumn + medidas
  compostas), não deu para fazer isso com o mesmo rigor de teste diferencial
  dos outros itens sem arriscar uma regressão silenciosa — fica para a
  próxima rodada.
- **`between` em Date/Text**: mesma dependência da conversão de data acima;
  Text continua recusado porque a ordenação DAX (case-insensitive) não é a
  ordenação SQL padrão.
- **Matriz e drill** (`matrix_rows`/`category_levels` com 2+ níveis): a
  V014 pede isso só "onde o subtotal é recalculado pelo motor em cada nó
  (nunca somando os filhos)". Em SQL isso corresponderia a `GROUP BY
  ROLLUP(nivel1, nivel2, ...)`, que de fato recalcula cada subtotal a partir
  das linhas brutas (não soma os filhos) — o que funcionaria até para
  `AVERAGE`/`DISTINCTCOUNT`, que não são somáveis. Mas a estrutura de
  resultado (`NativeMatrixResult`, árvore com expand/collapse por caminho,
  subtotal de coluna independente do de linha, `matrix_expanded`/
  `matrix_collapsed`/`matrix_column_*`) é bem mais rica que o grid
  categoria/legenda deste módulo, e replicar seu contrato exatamente
  (inclusive export, frente I) dentro do orçamento desta rodada arriscaria
  o "nunca aproxima". Como a V014 explicitamente permite deixar a matriz no
  motor DAX quando não há garantia, essa é a escolha desta rodada —
  documentada aqui em vez de uma tentativa parcial sem teste diferencial
  completo.

## Teste diferencial e bench

- `pushdown/tests_differential.rs`: todo item novo tem pelo menos um caso de
  aceitação (paridade bit-a-bit com o motor DAX, incluindo `category_keys`/
  `legend_keys`) e um caso de recusa (a combinação fora de escopo cai para o
  motor DAX com o mesmo resultado).
- `pushdown/bench.rs`: bench de legenda (`bench_legend_pushdown_vs_dax_1_million_rows`,
  100 categorias x 10 membros de legenda, 1M linhas) ao lado do bench de
  agrupamento simples já existente. Números no relatório do agente.
