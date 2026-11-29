# Inventário: o que só o motor TypeScript faz (v0.12, Frente A)

Comparação entre `src/engine/functions/**` + `src/engine/expr/evaluator.ts` (dispatch de
funções) e `src/engine/dataEngine.ts` / `src/engine/daxEngine.ts` (recursos de modelo) contra
o registro de funções do Rust (`src-tauri/src/dax/functions.rs`, `src-tauri/src/dax/evaluator.rs`,
`src-tauri/src/dax/evaluator/**`) e a leitura de TMDL (`src-tauri/src/pbi/tmdl.rs`, `pbip.rs`).

Projeto real inspecionado (somente leitura): `~/Documents/Power BI/Rhino/Rhino Bip.SemanticModel`
(`.pbip` com TMDL). Não tem pasta `definition/roles/`, nem `calculationGroup`, nem
`perspective`, nem parâmetros de campo — é um modelo estrela simples (fLançamentos,
dCategorias, dCalendario, dEstrutura, fAberturas, Medidas) com datas automáticas do Power BI
(`DateTableTemplate_*` / `LocalDateTable_*`).

## Como ler a tabela
- **Quem usa**: resultado de grep em `src/components/**`, `src/store/useBiStore.ts` e nos
  leitores `.pbip`/`.pbix` (`src-tauri/src/pbi/pbip.rs`, `pbix.rs`, `tmdl.rs`).
- **No .pbip real?**: achado (ou não) em `Rhino Bip.SemanticModel`.
- **Classe**: PORTAR / REMOVER / JÁ EXISTE NO RUST.

## 1. Grupos de cálculo (`functions/calculationGroups.ts`)
| Item | Quem usa | No .pbip real? | Classe |
|---|---|---|---|
| `SELECTEDMEASURE`, `SELECTEDMEASURENAME`, `SELECTEDMEASUREFORMATSTRING`, `ISSELECTEDMEASURE` | `GovernanceView.tsx` (aba "Grupos de Cálculo"): cria/lista/remove `CalculationGroup`/`CalculationItem` no store (`calculationGroups`, `setCalculationGroups`) e são avaliadas pelo `daxEngine.ts` (`DaxEngine.calculationGroups`, `setCalculationGroups`, `getCalculationGroups`) | Não (Rhino não tem `calculationGroup` no TMDL) | **PORTAR** — recurso de UI real e funcional, mas **não portado nesta rodada** (ver §5) |

**Por que não portou agora:** exige (a) ler blocos `calculationGroup`/`calculationItem` do
TMDL (`src-tauri/src/pbi/tmdl.rs` não tem parser para isso hoje), (b) guardar os grupos no
`DaxModel`/`DaxTableInput`/payload de sync — um campo novo nessas structs quebra o `--lib` do
corpus se todo construtor não for atualizado (12+ ocorrências em `mod.rs`/testes), (c) alterar
a resolução de `[Medida]` no evaluator para aplicar o item de cálculo ativo por precedência
(constructor de contexto, não função isolada) — toca `evaluator.rs`/`evaluator/*.rs`, território
também usado pela Frente B em paralelo nesta mesma rodada. Risco de conflito e de quebrar o
harness do corpus era maior do que o tempo disponível nesta sessão. Fica como item prioritário
de follow-up, com o parser TMDL como primeiro passo (não depende do evaluator).

## 2. RLS / papéis (`DaxEngine.applyRlsRoleToFilterContext`, `GovernanceView.tsx`)
| Item | Quem usa | No .pbip real? | Classe |
|---|---|---|---|
| Papéis RLS (`RlsRole`), "visualizar como papel" | `GovernanceView.tsx` (aba RLS): `rlsRoles`, `activeRole`, `setActiveRole`, `activeUser`, `setActiveUser` no store; aplicado em `dataEngine.ts:255-312` via `DaxEngine.getActiveRole()` + `applyRlsRoleToFilterContext` | Não (sem pasta `definition/roles/`) | **PORTAR** — mas **não portado** (ver abaixo) |

**Achado importante para o relatório:** `rlsRoles` no store **não vêm de nenhum `.pbip`** —
são seed de demonstração (`useBiStore.ts:3022`) criados/editados só pela UI. O Rust
(`pbi/pbip.rs`, `pbi/tmdl.rs`) **não lê `definition/roles/*.tmdl`**. Isso significa que hoje,
quando o motor principal é o Rust (desktop), "visualizar como papel" **não filtra nada** —
o filtro de papel só existe no caminho `daxEngine.ts` (TS). Isso é uma lacuna de paridade
real, não só um gap de inventário.

**Por que não portou agora:** precisa de (a) parser TMDL para `definition/roles/<Nome>.tmdl`
(formato `tablePermission 'Tabela' = <expressão DAX>`) em `pbi/tmdl.rs`, (b) um lugar para
guardar os papéis no `DaxModel` e no payload de sync vindo do frontend, (c) um comando Tauri
novo (`set_active_role` ou semelhante) que troque o filtro ativo e invalide o cache de visuais,
e (d) aplicar esse filtro extra no início de toda avaliação (`evaluate_dax`/`build_filter_context`).
É superfície grande o bastante para merecer sua própria rodada curta, sem o risco de alterar
assinaturas usadas pelas Frentes B/C no meio do trabalho delas.

## 3. `GENERATESERIES`
| Item | Quem usa | No .pbip real? | Classe |
|---|---|---|---|
| `GENERATESERIES` (parâmetros what-if) | `GovernanceView.tsx` aba "What-if" (`whatIfParameters`) | Não verificado no Rhino (sem parâmetro what-if) | **JÁ EXISTE NO RUST** |

Achado: `GENERATESERIES` **já estava implementado** em
`src-tauri/src/dax/evaluator/table.rs:200-234` (não precisou de porte). O item do contrato
estava desatualizado — corrigido aqui no inventário.

## 4. `NAMEOF` e parâmetros de campo
| Item | Quem usa | No .pbip real? | Classe |
|---|---|---|---|
| `NAMEOF` (`functions/table.ts`, `functions/utility.ts` — duplicada em dois arquivos no TS) | Nenhum componente de UI chama `NAMEOF` diretamente; é uma função DAX de uso geral (parâmetros de campo são `NAMEOF` dentro de uma tabela calculada, sem UI dedicada hoje) | Não (sem tabela de parâmetro de campo no Rhino) | **PORTADO** nesta rodada |

**Porte feito:** `src-tauri/src/dax/evaluator/scalar.rs::eval_nameof` + despacho em
`evaluator.rs` (`"NAMEOF" => scalar::eval_nameof(...)`). Resolve `Expr::TableColRef` →
`"Tabela[Coluna]"` e `Expr::BracketRef` (medida) → `"[Medida]"`, sem avaliar o valor
referenciado (igual ao DAX real). Casos novos no corpus: `scalar.info.nameof.column`,
`scalar.info.nameof.measure` (`tests/dax-corpus/cases/scalar.json`), baseline atualizada.
Não precisou de campo novo em `DaxMeasureInput`/`DaxTableInput`.

**Parâmetros de campo:** não há UI dedicada (sem diálogo "criar parâmetro de campo"); o
recurso de produto que usaria `NAMEOF` nessa forma ainda não existe na interface. Fica
**REMOVER do escopo desta rodada por falta de consumidor** — a função está pronta no Rust
para quando a UI for construída.

## 5. `INFO.*` (`functions/info.ts`, despachado em `expr/evaluator.ts:700`)
| Item | Quem usa | No .pbip real? | Classe |
|---|---|---|---|
| `INFO.TABLES`, `INFO.COLUMNS`, `INFO.MEASURES`, `INFO.RELATIONSHIPS`, `INFO.CALCULATIONGROUPS`, `INFO.PERSPECTIVES`, etc. (DMVs) | `DaxComplianceView.tsx` (catálogo de conformidade, não é funcionalidade de produto para o usuário final) | Não (Rhino não usa `INFO.*`) | **REMOVER** (nenhum, incl. `INFO.PERSPECTIVES`) |

Nenhuma função `INFO.*` existe no Rust hoje. Único consumidor é a própria tela de catálogo de
conformidade (lista o que existe, não é usada para consultas reais de usuário). Como não há
UI de produto nem `.pbip` real usando, e **perspectivas não aparecem em lugar nenhum da UI**
(`grep` por `perspective`/`Perspective` em `src/components` e `src/store` não encontrou nada
fora deste arquivo de inventário), a recomendação é **não portar** nesta rodada. Se uma tela de
metadados/DMV for pedida como funcionalidade de produto, portar então.

## 6. Demais funções TS vs. Rust (dispatch geral)
Comparando os ~230 nomes de função cobertos pelos arquivos de `src/engine/functions/*.ts`
(aggregation, dateTime, filter, info, mathTrig, parentChild, relationships, security,
table, text, timeIntelligence, utility, visualCalculations, windowAndRanking) com
`functions.rs`/`evaluator.rs`/`evaluator/*.rs`:

- A grande maioria (agregação, texto, matemática, lógica, data/hora, janela/ranking,
  parent-child `PATH*`, relacionamentos, filtro) **já existe no Rust** — confirmado por
  `grep` cruzado função a função; nenhuma lacuna de UI encontrada nesse grupo.
- `security.ts` (`USERNAME`, `USEROBJECTID`, `CUSTOMDATA`, `USERCULTURE`,
  `USERPRINCIPALNAME`): sem UI que leia essas funções fora de RLS dinâmica (que depende do
  item 2, não portado) — **REMOVER do escopo desta rodada**, revisitar junto com RLS.
- `utility.ts` (`COLUMNSTATISTICS`, `DEPENDON`, `EVALUATEANDLOG`, `EXTERNALMEASURE`,
  `FILTERCLUSTER`, `GROUPCROSSAPPLY*`, `HASH`, `KEYWORDMATCH`, `SAMPLEAXISWITHLOCALMINMAX`,
  `SAMPLECARTESIANPOINTSBYCOVER`, `SHADOWCLUSTER`, `TABLEOF`, `TOCSV`, `TOJSON`): funções
  experimentais/novas do DAX sem nenhum consumidor de UI e sem uso no Rhino — **REMOVER**.
- `financial.ts`, `statistical.ts`: arquivos vazios no TS (placeholders) — nada a portar.

## 7. Recursos de modelo (`dataEngine.ts` / `daxEngine.ts`)
| Recurso | Status |
|---|---|
| Tabelas de data automáticas (`DateTableTemplate_*`, `LocalDateTable_*`) | **JÁ EXISTE NO RUST** — `pbi/m_loader.rs`/`pbi/mod.rs`/`pbi/pbip.rs` já tratam essas tabelas na importação; Rhino as usa e abre corretamente hoje. |
| Grupos de cálculo | PORTAR, não feito (§1) |
| RLS/papéis | PORTAR, não feito (§2) |
| Parâmetros de campo | REMOVER por falta de UI consumidora (§4) |
| Perspectivas | REMOVER (§5) |

## Resumo por classe (contagem de itens, não de funções individuais dentro de um item)
- **JÁ EXISTE NO RUST**: 3 (GENERATESERIES, tabelas de data automáticas, grosso das ~230
  funções escalares/tabulares do TS — agregação/texto/matemática/data/janela/parent-child/filtro).
- **PORTADO nesta rodada**: 1 (NAMEOF, com 2 casos novos no corpus).
- **PORTAR, pendente (risco/tamanho, vai para follow-up)**: 2 (grupos de cálculo, RLS/papéis).
- **REMOVER (sem consumidor de UI e sem uso no `.pbip` real)**: 4 grupos (`INFO.*` incl.
  perspectivas, parâmetros de campo, `security.ts` dinâmico, `utility.ts` experimentais).

## Risco de merge com as Frentes B e C
- Toquei apenas `src-tauri/src/dax/evaluator.rs` (1 linha de despacho) e
  `src-tauri/src/dax/evaluator/scalar.rs` (função nova). Não toquei
  `query_planner.rs`, `pushdown/**` (Frente B) nem `etl/**`/`src/components/query/**`
  (Frente C).
- Os itens pendentes (grupos de cálculo, RLS) exigiriam tocar `evaluator.rs`/`evaluator/*.rs`
  de forma mais ampla (contexto de medida ativa, filtro de papel). Recomendo fazer isso **depois**
  que a Frente B mesclar o trabalho dela em agrupamento, para reduzir conflito de merge.
