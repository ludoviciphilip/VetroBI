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

Os dois caminhos dão os mesmos valores; a escolha só prevê o tempo, e acontece
**antes** de compilar qualquer coisa. O que decide não é o número de linhas, é
quantas vezes o motor teria de reavaliar a medida:

- **motor** ≈ avaliações × (40 µs + 0,02 µs × linhas) + agregações × linhas ×
  0,28 µs, com avaliações = categorias × agregações que a medida expande
  (iterar `VALUES(coluna)` multiplica pelos valores da coluna);
- **DuckDB** ≈ 12 ms + 70 µs × categorias + 8 µs × avaliações + 3 µs × linhas
  (metade a partir de 250 mil linhas, quando a leitura é paralela).

O DuckDB só é usado quando vence por 15%. Motivo da recusa: `o motor é mais
rápido neste visual`. Na prática, cartões e medidas leves ficam no motor, e
medidas pesadas sobre várias categorias vão para o DuckDB mesmo num modelo
pequeno. Colunas simples e medidas feitas só de agregações continuam sempre no
DuckDB, como na v0.14.

É uma estimativa e pode errar por alguns milissegundos: no projeto real, 11 de
640 casos ficaram mais lentos que o motor, no pior deles por cerca de 33 ms.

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

Release, 3 CPUs. **1 milhão de linhas** (`bench_finance`, uma execução):

| Visual | Motor | Escolha automática |
|---|---|---|
| card Resultado | 338 ms | 352 ms (motor) |
| card Comissão Gestão | 2.842 ms | 1.215 ms (DuckDB) |
| card DRE | 3.581 ms | 1.574 ms (DuckDB) |
| 4 medidas por mês | 4.279 ms | 1.279 ms (DuckDB) |
| DRE por linha (9) | 35.985 ms | 1.422 ms (DuckDB) |

Pico de memória do processo entre 445 e 452 MB nos dois caminhos; quase tudo é
a carga dos dados (432 MB).

Calibração (`calibrate_paths`, mediana de 5), motor / DuckDB em ms:

| Visual | 1.672 linhas | 20 mil | 100 mil |
|---|---|---|---|
| card Resultado | 0,5 / 12 | 5 / 41 | 27 / 176 |
| card DRE | 10 / 27 | 65 / 93 | 396 / 444 |
| 4 medidas por mês | 14 / 18 | 90 / 77 | 489 / 323 |
| DRE por linha | 100 / 47 | 734 / 112 | 2.981 / 407 |
| Margem por data (730) | 158 / 21 | 1.011 / 66 | 4.731 / 248 |

Projeto real (1.672 linhas, 40 medidas, 8 eixos, com e sem filtro de ano, 640
casos, mediana de 3): **zero diferenças** nos modos forçado e automático. Soma
do motor 27,4 s, com a escolha 22,9 s; só os gráficos por data, 8,9 s → 5,6 s.

```sh
VETROBI_RHINO_COPY=<copia.pbip> cargo test --release --lib rhino_real_pushdown -- --ignored --nocapture
VETROBI_BENCH_CASE=<1 a 5> cargo test --release --lib bench_finance -- --ignored --nocapture
cargo test --release --lib calibrate_paths -- --ignored --nocapture
```

`VETROBI_PUSHDOWN=0` mede o motor no `bench_finance`.

## Pendente

- O custo por linha no DuckDB vem da normalização de texto (`trim` +
  minúsculas) em cada linha, nas comparações e nas junções por chave de texto.
  Por isso uma soma simples por uma dimensão de chave texto ainda perde do
  motor (100 mil linhas: 104 ms contra 17 ms).
- Eixo de texto da própria fato com valores que só diferem em maiúsculas fica
  no motor, e é o caso mais lento do projeto real.

## Teste diferencial

`tests_differential.rs` e `tests_measures.rs` usam o caminho **forçado**
(`execute_visual_query_forced`), para comparar o pushdown com o motor em
modelos minúsculos; `tests_choice.rs` cobre a decisão nos dois sentidos e o
agrupamento por chave filtrada; `tests_rhino.rs` roda os dois modos no projeto
real.
