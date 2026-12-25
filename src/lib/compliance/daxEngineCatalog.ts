// SPDX-License-Identifier: 0BSD
/**
 * Conformance view of the DAX functions. Support status comes only from
 * `src/data/daxEngineFunctions.json`, generated from the Rust registry
 * (`src-tauri/src/dax/registry.rs`); test counts come from the corpus
 * (`pnpm dax:report`). `daxGuideDocs.json` only documents names.
 */
import engine from '../../data/daxEngineFunctions.json';
import conformance from '../../data/daxConformance.json';
import docs from './daxGuideDocs.json';
import { DAX_GUIDE_INDEX_FETCHED_AT, TOTAL_DAX_GUIDE_FUNCTIONS } from './daxGuideIndex';

export interface EngineFunction {
  name: string;
  kinds: string[];
  limitation: string | null;
}

interface GuideDoc {
  name: string;
  category: string;
  guideUrl: string;
  syntax?: string;
  description?: string;
  isOutsideIndex?: boolean;
}

export interface DaxGeneratedItem extends GuideDoc {
  status: 'full' | 'partial' | 'not_supported';
  testCount: number;
  notes: string;
  partialReason?: 'support_status' | 'low_tests';
}

export const ENGINE_FUNCTIONS: ReadonlyMap<string, EngineFunction> = new Map(
  (engine as EngineFunction[]).map(f => [f.name, f])
);

const testCounts: Record<string, number> = (conformance as { functions?: Record<string, number> }).functions ?? {};

function toItem(doc: GuideDoc): DaxGeneratedItem {
  const fn = ENGINE_FUNCTIONS.get(doc.name.toUpperCase());
  const testCount = testCounts[doc.name.toUpperCase()] ?? 0;
  if (!fn) {
    return { ...doc, testCount, status: 'not_supported', notes: 'O motor não executa esta função: usá-la dá erro.' };
  }
  if (fn.limitation) {
    return { ...doc, testCount, status: 'partial', partialReason: 'support_status', notes: `Suporte parcial: ${fn.limitation}.` };
  }
  if (testCount === 0) {
    return { ...doc, testCount, status: 'partial', partialReason: 'low_tests', notes: 'Executada pelo motor, sem caso no corpus.' };
  }
  return { ...doc, testCount, status: 'full', notes: '' };
}

export const DAX_CATALOG_GENERATED: DaxGeneratedItem[] = (docs as GuideDoc[]).map(toItem);

const count = (predicate: (i: DaxGeneratedItem) => boolean) => DAX_CATALOG_GENERATED.filter(predicate).length;
const implemented = count(i => i.status !== 'not_supported' && !i.isOutsideIndex);

export const DAX_CONFORMANCE_SUMMARY = {
  totalInDaxGuide: TOTAL_DAX_GUIDE_FUNCTIONS,
  totalCatalog: DAX_CATALOG_GENERATED.length,
  outsideIndexCount: count(i => Boolean(i.isOutsideIndex)),
  implementedCount: implemented,
  fullCount: count(i => i.status === 'full'),
  partialCount: count(i => i.status === 'partial'),
  partialByStatusCount: count(i => i.partialReason === 'support_status'),
  partialByTestsCount: count(i => i.partialReason === 'low_tests'),
  stubCount: 0,
  notSupportedCount: count(i => i.status === 'not_supported'),
  testedCount: count(i => i.testCount > 0),
  coveragePercent: Math.round((implemented / TOTAL_DAX_GUIDE_FUNCTIONS) * 100),
  indexFetchedAt: DAX_GUIDE_INDEX_FETCHED_AT,
};
