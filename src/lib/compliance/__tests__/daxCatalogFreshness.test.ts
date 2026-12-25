import { describe, it, expect } from 'vitest';
import { DAX_GUIDE_INDEX, TOTAL_DAX_GUIDE_FUNCTIONS } from '../daxGuideIndex';
import { DAX_CATALOG_GENERATED, DAX_CONFORMANCE_SUMMARY, ENGINE_FUNCTIONS } from '../daxEngineCatalog';
import { DAX_FUNCTIONS_LIST, lookupDaxFunction } from '../../daxFunctionCatalog';
import { getDaxCompletions } from '../../intellisense';

describe('DAX catalog follows the Rust engine', () => {
  it('covers all functions from the canonical dax.guide index', () => {
    const catalogNames = new Set(DAX_CATALOG_GENERATED.map(c => c.name));
    for (const entry of DAX_GUIDE_INDEX) {
      expect(catalogNames.has(entry.name)).toBe(true);
    }
    expect(DAX_CONFORMANCE_SUMMARY.totalInDaxGuide).toBe(TOTAL_DAX_GUIDE_FUNCTIONS);
  });

  it('has a documentation entry for every engine function', () => {
    const documented = new Set(DAX_CATALOG_GENERATED.map(c => c.name.toUpperCase()));
    expect([...ENGINE_FUNCTIONS.keys()].filter(name => !documented.has(name))).toEqual([]);
  });

  it('marks a function as supported only when the engine executes it', () => {
    for (const item of DAX_CATALOG_GENERATED) {
      expect(item.status === 'not_supported').toBe(!ENGINE_FUNCTIONS.has(item.name.toUpperCase()));
      if (item.status === 'full') expect(item.testCount).toBeGreaterThan(0);
    }
  });

  it('never offers an unsupported function in autocomplete or signature help', () => {
    expect(DAX_FUNCTIONS_LIST.map(f => f.name).sort()).toEqual([...ENGINE_FUNCTIONS.keys()].sort());
    const offered = getDaxCompletions('', [], []).filter(i => i.kind === 'function').map(i => i.label);
    expect(offered.filter(name => !ENGINE_FUNCTIONS.has(name))).toEqual([]);
    expect(lookupDaxFunction('LINEST')).toBeUndefined();
    expect(lookupDaxFunction('time')?.name).toBe('TIME');
  });
});
