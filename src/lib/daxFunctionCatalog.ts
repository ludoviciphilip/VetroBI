/**
 * Static DAX function documentation for the UI (autocomplete, signature help).
 * Which functions exist comes from the engine registry
 * (`src/data/daxEngineFunctions.json`): documentation for anything the Rust
 * engine does not execute is dropped here, so the UI never offers it.
 */
import catalogJson from './daxFunctionCatalog.generated.json';
import engineJson from '../data/daxEngineFunctions.json';
import guideDocs from './compliance/daxGuideDocs.json';

export interface StaticDaxFunction {
  name: string;
  category: string;
  syntax: string;
  description: string;
  example: string;
}

const documented = catalogJson as Record<string, StaticDaxFunction>;
const guide = new Map(
  (guideDocs as { name: string; category: string; syntax?: string; description?: string }[]).map(d => [d.name, d])
);

/** One entry per function the engine executes. */
export const DAX_FUNCTIONS_LIST: StaticDaxFunction[] = (engineJson as { name: string }[]).map(({ name }) => {
  const doc = documented[name];
  if (doc) {
    const { category, syntax, description, example } = doc;
    return { name, category, syntax, description, example };
  }
  const entry = guide.get(name);
  return {
    name,
    category: entry?.category ?? 'DAX',
    syntax: entry?.syntax ?? `${name}()`,
    description: entry?.description ?? `Função DAX ${name}.`,
    example: entry?.syntax ?? `${name}()`,
  };
});

export const DAX_FUNCTION_CATALOG: Record<string, StaticDaxFunction> = Object.fromEntries(
  DAX_FUNCTIONS_LIST.map(fn => [fn.name, fn])
);

const BY_NAME = new Map(DAX_FUNCTIONS_LIST.map(fn => [fn.name.toLowerCase(), fn]));

export function lookupDaxFunction(name: string): StaticDaxFunction | undefined {
  return BY_NAME.get(name.trim().toLowerCase());
}

export function getAllDaxFunctionNames(): string[] {
  return DAX_FUNCTIONS_LIST.map(fn => fn.name);
}
