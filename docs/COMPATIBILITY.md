# Matriz de Compatibilidade DAX, Visuais e Fontes (VetroBI `v0.15`, em desenvolvimento)

Este documento resume o nível atual de compatibilidade do **VetroBI** com projetos do Microsoft Power BI (`.pbip` / `.pbix`) e a especificação pública **DAX**.

---

## 1. Compatibilidade DAX

> **Número de conformidade que vale:** [`DAX_CONFORMANCE.md`](./DAX_CONFORMANCE.md), medido no corpus com resultado esperado verificado de forma independente (o total de casos e o placar ficam só naquele arquivo, que é gerado). Desde a `v0.12.0` o Rust é o único motor DAX do app (o motor TypeScript saiu — ver `docs/V012.md`); a tabela abaixo é o inventário de funções reconhecidas.

| Categoria | Motor Rust Nativo (único) | Observações |
| :--- | :--- | :--- |
| **Agregação & Iteradores** | `SUM`, `SUMX`, `AVERAGE`, `AVERAGEA`, `AVERAGEX`, `MIN`, `MINA`, `MINX`, `MAX`, `MAXA`, `MAXX`, `COUNT`, `COUNTA`, `COUNTAX`, `COUNTBLANK`, `COUNTROWS`, `DISTINCTCOUNT`, `DISTINCTCOUNTNOBLANK`, `PRODUCT`, `PRODUCTX`, `CONCATENATEX` | Avaliados sobre colunas e filtros propagados pelo grafo de relacionamentos |
| **Filtro & Relacionamentos** | `CALCULATE`, `CALCULATETABLE`, `FILTER`, `ALL`, `ALLSELECTED`, `ALLEXCEPT`, `REMOVEFILTERS`, `KEEPFILTERS`, `VALUES`, `DISTINCT`, `TOPN`, `SELECTEDVALUE`, `RELATED`, `RELATEDTABLE`, `LOOKUPVALUE`, `USERELATIONSHIP`, `CROSSFILTER`, `TREATAS`, `CONTAINSROW`, `ISEMPTY`, `HASONEVALUE`, `HASONEFILTER`, `ISFILTERED`, `ISCROSSFILTERED`, `ISINSCOPE`, `EARLIER`, `EARLIEST`, `SUMMARIZE`, `SUMMARIZECOLUMNS` | Transição de contexto e propagação bidirecional sem loop; `CALCULATETABLE`/`EARLIER`/`SUMMARIZE*` migraram para Rust na `v0.11.0` |
| **Inteligência de Tempo** | `DATEADD`, `TOTALYTD`, `TOTALQTD`, `TOTALMTD`, `DATESYTD`, `DATESQTD`, `DATESMTD`, `SAMEPERIODLASTYEAR`, `PREVIOUSDAY/MONTH/QUARTER/YEAR`, `NEXTDAY/MONTH/QUARTER/YEAR`, `PARALLELPERIOD`, `DATESBETWEEN`, `DATESINPERIOD`, `STARTOF*/ENDOF*`, `FIRSTDATE`, `LASTDATE`, `FIRSTNONBLANK`, `LASTNONBLANK`, `OPENINGBALANCE*`, `CLOSINGBALANCE*` | Suporte à expansão mensal completa mesmo sob filtros de rótulo (`Mes/Ano`). **Não suportado:** `TOTALWTD`, `DATESWTD`, `PREVIOUSWEEK`, `NEXTWEEK`, `STARTOFWEEK`, `ENDOFWEEK` (granularidade semanal — só existiam no motor TS, removido na `v0.12.0` sem porte) |
| **Estatística & Ranking** | `MEDIAN`, `MEDIANX`, `PERCENTILE.INC/EXC`, `PERCENTILEX.INC/EXC`, `STDEV.S/P`, `STDEVX.S/P`, `VAR.S/P`, `VARX.S/P`, `GEOMEAN`, `GEOMEANX`, `RANKX`, `GENERATESERIES`, `WINDOW`, `OFFSET`, `INDEX`, `RANK`, `ROWNUMBER` | `WINDOW`/`OFFSET`/`INDEX`/`RANK`/`ROWNUMBER` migraram para Rust na `v0.11.0` |
| **Matemática, Texto, Data, Info, Financeira & Parent-Child** | `ROUND*`, `MROUND`, `GCD`, `LCM`, `FACT`, `COMBIN*`, `PERMUT`, `SIN/COS/TAN/ASIN/ACOS/ATAN`, `*H`, `BITAND/OR/XOR/LSHIFT/RSHIFT`, `FORMAT`, `MID`, `FIND`, `SEARCH`, `SUBSTITUTE`, `CONTAINSSTRING*`, `DATE`, `EDATE`, `EOMONTH`, `DATEDIFF`, `NETWORKDAYS`, `PMT`, `PV`, `FV`, `NPER`, `NPV`, `IPMT`, `PPMT`, `SLN`, `SYD`, `DB`, `DDB`, `EFFECT`, `NOMINAL`, `RATE`, `PATH*`, `ISBOOLEAN`, `ISINT64`, `ISDOUBLE`, `ISNUMERIC`, `ISSTRING`, `ISCURRENCY`, `ISDATETIME`, `COALESCE`, `CONVERT` | Alinhado à referência `dax.guide` |
| **DMVs de Metadados (`INFO.*`)** | — | **Não suportado:** `INFO.TABLES`, `INFO.COLUMNS`, `INFO.MEASURES`, `INFO.RELATIONSHIPS`, `INFO.CULTURES`, `INFO.PERSPECTIVES`, `INFO.VIEW.*` e as demais 60+ DMVs só existiam no motor TS; sem porte para Rust, saíram do app na `v0.12.0` |
| **UDFs (`DEFINE FUNCTION`)** | Total (desde a `v0.13`) | Chamadas em medidas, colunas e na DAX Query View, parâmetros `VAL`/`EXPR`, recursão recusada com erro claro, leitura e gravação de `functions.tmdl` |
| **Grupos de Cálculo (`SELECTEDMEASURE`), RLS (papéis) & `NAMEOF`** | Total | Portados do motor TS para o Rust na Rodada 1 da `v0.12.0`: `SELECTEDMEASURE`/`SELECTEDMEASURENAME`/`ISSELECTEDMEASURE`/`SELECTEDMEASUREFORMATSTRING` (grupos de cálculo, com precedência e guarda contra recursão), papéis de RLS importados do TMDL (`definition/roles/*.tmdl`) ou definidos na UI e aplicados como "visualizar como papel" sem precisar ressincronizar o modelo, e `NAMEOF` (parâmetros de campo) |

---

## 2. Catálogo de Visuais

| Visual Power BI (`visualType`) | Status no VetroBI | Observações |
| :--- | :--- | :--- |
| Cartão (`card`, `cardVisual`), Multi-Card (`multiRowCard`), `kpi` | Total | `columnCount`, unidades compactas (`Mil`/`Mi`/`Bi`), cores por sinal |
| Colunas e barras agrupadas (`clusteredColumnChart`, `clusteredBarChart`) e empilhadas (`columnChart`, `barChart`), linhas, área, combinado | Total | Legenda, rótulos de dados e cross-filtering |
| 100% empilhado (`hundredPercentStackedColumnChart`, `hundredPercentStackedBarChart`) | Desenhado | Eixo em %, tooltip com valor real e fatia; negativos entram pelo valor absoluto no total |
| Faixa de opções (`ribbonChart`) | Desenhado | Maior valor no topo de cada categoria, faixas entre categorias; com valor negativo mostra colunas agrupadas |
| Pizza e rosca, funil, cascata, treemap, dispersão, medidor | Total | |
| Tabela e matriz (`tableEx`, `pivotTable`) | Total | Hierarquia em N níveis (linhas e colunas) e `Total Geral` |
| Segmentador (`slicer`, `advancedSlicerVisual`) | Total | Lista, dropdown e blocos |
| Caixa de texto e botão (`textbox`, `actionButton`) | Total | Navegação entre páginas e botão Voltar |
| Forma (`shape`, `basicShape`) | Estático | Retângulo/elipse, cor literal e texto; outras geometrias aparecem como retângulo, cor de tema como cinza |
| Imagem (`image`) | Estático | Imagem registrada em `StaticResources/RegisteredResources` (até 5 MB); imagem por URL ou ligada a dados mostra um marcador |
| Qualquer outro (mapas, árvore de decomposição, visuais personalizados...) | Não desenhado | Marcador com o nome do tipo, mesma posição e tamanho; aviso na importação; volta intacto na exportação |

### Exportação `.pbip` do relatório

- Visual e página importados e não editados voltam **byte a byte**; numa edição, só o que mudou é reescrito sobre o original.
- `report.json`, `definition.pbir` e `.pbip` existentes não são regenerados. Por isso, a troca de tema feita no VetroBI **não** é gravada num relatório que já tem `report.json`.
- Exportar para outra pasta copia a `.Report` de origem (imagens, visuais personalizados, grupos) e os arquivos do modelo que o app não gera. Se o projeto de origem foi movido ou apagado, essa cópia não acontece.
- **Projetos salvos antes da 0.15:** não guardam o original. Exportando **por cima** da pasta original, o tipo dos visuais não suportados é reconhecido no disco e preservado.
- **`.pbix`:** visuais não suportados levam o tipo e os campos para o `.pbip`; a formatação deles, das formas e das imagens não é convertida. O `.pbix` nunca é alterado.

---

## 3. Formatos de Arquivo e Fontes de Dados

- **Projetos Power BI:** `.pbip` (leitura e round-trip `v0.7.0` com TMDL + PBIR) e `.pbix` (leitura de `DataModelSchema`, `Report/Layout` UTF-16LE e `DataMashup` multi-query).
- **Exportação:** `.pbip` (modelo e relatório, incluindo grupos de cálculo, papéis de RLS, hierarquias de drill e relacionamentos; ver limites na seção 2) e snapshots `.insight` (modelo + layout do relatório, para abrir depois sem precisar reimportar).
- **Arquivos Locais via DuckDB Nativo:** Excel (`.xlsx` / `.xls`), CSV / TSV, Parquet, JSON / NDJSON e snapshots `.insight`.
- **APIs & Fontes Externas:** REST JSON (atualizável via botão **Atualizar Dados**).
- **Conectores Nativos de Banco de Dados (`v0.8.0`, via `ATTACH` do DuckDB):**
  - **`.duckdb` nativo:** suportado e testado de ponta a ponta (schemas, tabelas, pré-visualização, importação, `DETACH`) 100% offline.
  - **SQLite:** suportado via extensão `sqlite` do DuckDB; testado de ponta a ponta contra um arquivo `.sqlite` real criado neste mesmo ambiente (requer rede na primeira execução para `INSTALL sqlite`, depois funciona offline com a extensão em cache).
  - **PostgreSQL / MySQL & MariaDB:** suportados via `ATTACH ... (TYPE POSTGRES/MYSQL, SECRET ..., READ_ONLY)`; a senha fica num `TEMPORARY SECRET` em memória (não aparece em `duckdb_databases()` nem em mensagens de erro). Testes de integração ponta a ponta (listar → pré-visualizar → SQL → importar) rodam contra **PostgreSQL 16 e MariaDB 11 reais** no CI (`connectors_duckdb_sqlite.rs`, `--include-ignored` com as variáveis `VETROBI_TEST_PG_*`/`VETROBI_TEST_MYSQL_*`).
  - **SQL livre:** roda com o banco conectado como catálogo padrão (`USE`), então `SELECT * FROM schema.tabela` funciona e o SQL salvo continua válido no **Atualizar Dados** após reconectar.
  - **Parquet particionado / HTTP(S) / S3:** `read_parquet(..., hive_partitioning=true)` via extensão `httpfs`; geração de SQL coberta por testes unitários, não exercitada contra um bucket S3 real (requer credenciais externas).
  - **Credenciais:** senhas nunca tocam `.insight`/`.pbip`/localStorage; ficam no chaveiro Linux Secret Service (`keyring` v3, serviço `dev.vetrobi.app`, com fallback de leitura legado em `dev.prismbi.app`), referenciadas por uma `credentialKey` opaca salva no modelo. A chave de IA (Gemini) também migra de `localStorage` para o keyring sob Tauri.
  - **Navegador visual + editor SQL:** schema tree, pré-visualização e aba de SQL livre na nova aba "PostgreSQL / MySQL / SQLite / DuckDB" do modal de fontes de dados; **não coberto por teste de UI/e2e** (sem GUI disponível no ambiente de desenvolvimento usado) — a lógica por trás (construção de config, validação de formulário, mapeamento de payload) é coberta por testes unitários de `src/adapters/dbConnector.ts`.
  - **"Atualizar Dados":** tabelas carregadas de um conector de banco reconectam via `db_refresh_import`, buscando a senha no keyring pela `credentialKey` — coberto por teste de store (mockando a bridge Tauri).

---

## 4. Motor e Modelo

- **Um motor só, em Rust:** desde a `v0.12.0` não existe mais o motor DAX/ETL em TypeScript nem um "modo navegador" (DuckDB-WASM incluso) — o app é **somente desktop** (Tauri). Fora do Tauri a UI mostra uma tela "abra pelo app" em vez de computar localmente.
- **Membro em branco:** linhas do fato sem correspondência na dimensão (chave estrangeira órfã) aparecem agrupadas sob **"(Em branco)"** nos visuais, na matriz e nos totais — o total do visual bate com o total da medida sem filtro, como no Power BI.
- **Relacionamentos ativos:** no máximo **um relacionamento ativo por par de tabelas**; se um projeto antigo chegar com mais de um marcado como ativo no mesmo par, o motor mantém só o primeiro e desativa os demais na propagação (evita que a interseção dos dois zere o resultado).
- **Agrupamento de texto:** não diferencia maiúsculas de minúsculas ("a" e "A" caem no mesmo grupo, com o rótulo do primeiro valor encontrado), igual ao VertiPaq — no motor DAX, no caminho rápido e no pushdown.
