# Pushdown DuckDB — estado (v0.15, frente L)

Módulo: `src-tauri/src/dax/pushdown/`, chamado por
`query_planner::execute_visual_query_with_conn`. Regra de ouro: categorias,
séries, chaves, BLANK e ordenação **idênticos** aos do motor DAX. O que não
pode ser expresso com exatidão é recusado com um motivo (visível no
Performance Analyzer) e o motor responde. `VETROBI_PUSHDOWN=0` desliga.

## Como funciona

- O DuckDB só calcula **agregações** (folhas). O resto da medida (aritmética,
  `VAR`, `IF`, `SWITCH`, `DIVIDE`) é avaliado pelo próprio motor sobre esses
  valores, e todo `FilterContext` (filtros do visual, `CALCULATE`,
  inteligência de tempo) é o do motor, traduzido em condições.
- Medidas que referenciam medidas são expandidas; folhas iguais são
  compartilhadas. `SUMX`/`AVERAGEX`/`MINX`/`MAXX`/`COUNTX` funcionam sobre a
  tabela fato (expressão de linha) e sobre `VALUES(Dimensão[coluna])`.
- **Uma varredura por tabela fato** (`cube.rs`): um `GROUP BY` pelas coisas que
  os filtros leem (um booleano por filtro, ou a própria coluna-chave quando há
  mais de 4 filtros sobre ela); as agregações filtradas são somadas em Rust
  sobre os grupos. O SQL cresce com o número de filtros distintos, não com
  células × medidas. `DISTINCTCOUNT` não é somável: fica com uma coluna
  `FILTER (WHERE ...)` por folha, em lotes de 64.
- Modo agrupado (os eixos entram no `GROUP BY`) quando nenhum filtro muda de
  categoria para categoria; senão, cada célula é compilada com o seu contexto
  (relacionamento bidirecional no eixo, modificador sobre o eixo,
  `DATEADD`, eixo desconectado).

## Escolha do caminho (`cost.rs`)

Compilar e ler de volta custa de alguns a dezenas de milissegundos em
qualquer tamanho; o custo do motor cresce com as linhas. A decisão é tomada
antes de qualquer agregação, só com contagens de linhas, número de categorias e
o formato da consulta. Motivo da recusa: `modelo pequeno: o motor é mais rápido`.

| Caso | Vai para o DuckDB quando |
|---|---|
| Coluna simples, ou medida feita de agregações (com `CALCULATE` de filtros literais, aritmética e `DIVIDE`): o que a v0.14 já mandava, sem contexto por célula | sempre |
| Gráfico agrupado em um só `GROUP BY` | linhas ≥ 50.000 **ou** linhas × categorias ≥ 1.000.000 |
| Contexto por célula, ou card/KPI de medida composta | linhas ≥ 50.000 |

Há também uma recusa barata antes de compilar (maior tabela < 50.000 linhas,
forma não simples e categorias insuficientes).

**Os dois limites são conservadores e ainda não foram calibrados**
(`MIN_ROWS` e `MIN_GROUPED_ROW_CELLS`). Na dúvida, motor.

### Limites por visual

- 1.000 células no modo por contexto (`MAX_CELLS`);
- 20.000 agregações filtradas (`MAX_LEAVES`);
- 512 `DISTINCTCOUNT` filtrados (`MAX_DISTINCT`);
- um SQL de agregação por tabela fato, mais um por lote de 64 `DISTINCTCOUNT`.

## Recusas principais

Matriz/drill, `category_levels` com 2+ níveis, RLS, `USERELATIONSHIP`/
`CROSSFILTER`, agregação de coluna de dimensão, chave repetida no lado um,
coluna de texto da própria fato com valores que só diferem em
maiúsculas/minúsculas (como eixo), grupos de cálculo, UDF e funções que o
compilador não conhece.

## Números medidos

Release, modelo no formato de um relatório financeiro (`bench_rhino.rs`),
1.672 linhas, 2 CPUs, máquina carregada, uma execução por caso:

| Visual | Uma coluna SQL por agregação | Um `GROUP BY` | Motor |
|---|---|---|---|
| card DRE | 282 ms | 35 ms | 12 ms |
| Gestão por categoria | 1.242 ms | 70 ms | 64 ms |
| DRE por mês | 455 ms | 46 ms | 41 ms |
| Resultado por data (730) | 15 ms | 20 ms | 58 ms |
| Margem por data (730) | 20 ms | 21 ms | 206 ms |

Projeto real (1.672 linhas, 40 medidas), release, com o SQL antigo e sem a
escolha: DuckDB mais lento que o motor em 103 de 111 casos (20,0 s contra
1,4 s). Com a escolha, as medidas compostas desse tamanho ficam no motor.

Ainda **não** há números de 1M linhas nem de memória para o desenho atual.

## Pendente (benches em release)

```sh
# tempos no projeto real (falha se o automático perder para o motor)
VETROBI_RHINO_COPY=<copia.pbip> cargo test --release --lib rhino_real_pushdown -- --ignored --nocapture
# 1M linhas, um caso por processo (n = 1 a 5), com pico de RSS
VETROBI_BENCH_CASE=<n> cargo test --release --lib bench_finance -- --ignored --nocapture
```

`bench_rhino.rs` só usa APIs que existem em `origin/v0.15-dev`: copie o arquivo
para lá (trocando `model(&conn, ROWS)` se preciso) para medir o "antes". Para
calibrar em 1,7 mil, 20 mil e 100 mil linhas, mude a constante `ROWS`.

## Teste diferencial

`tests_differential.rs` e `tests_measures.rs` usam o caminho **forçado**
(`execute_visual_query_forced`), para comparar o pushdown com o motor em
modelos minúsculos; `tests_choice.rs` cobre a decisão nos dois sentidos e o
agrupamento por chave filtrada; `tests_rhino.rs` roda os dois modos no projeto
real.
