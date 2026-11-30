import { UserDefinedFunction } from '../../types/bi';
import { DaxError } from '../errors';

/**
 * Manages User Defined Function (UDF) METADATA (create/import/export/list).
 *
 * v0.12 Rodada 2, Frente D1: the Rust DAX engine has no `DEFINE FUNCTION` /
 * UDF support (checked `src-tauri/src/dax/**`), and Luis's real project
 * (`~/Documents/Power BI/Rhino`) defines none, so there is no real usage to
 * port. `UdfManager.evaluate()` (the only thing that needed the TS
 * evaluator -- `Evaluator`/`Parser`/`Lexer`/`ASTNode` from
 * `src/engine/expr/**`) was removed rather than reimplemented in Rust. The
 * UDF LIBRARY UI (`UdfLibraryModal`) keeps working as pure metadata
 * management (create/edit/import/export JSON), but a UDF can no longer be
 * CALLED from a formula: `dax_validate` reports it as an unknown function.
 * See the v0.12 Rodada 2 Frente D1 report for the full writeup; a future
 * round should either add minimal Rust support (scalar-only, expanded at
 * the call site) or drop the library UI if Luis never needs it.
 */
export class UdfManager {
  private static globalUdfs: Map<string, UserDefinedFunction> = new Map();

  public static setFunctions(functions: UserDefinedFunction[]): void {
    this.globalUdfs.clear();
    for (const fn of functions) {
      this.globalUdfs.set(fn.name.toUpperCase().trim(), fn);
    }
  }

  public static getFunctions(): UserDefinedFunction[] {
    return Array.from(this.globalUdfs.values());
  }

  public static getFunction(name: string): UserDefinedFunction | undefined {
    return this.globalUdfs.get(name.toUpperCase().trim());
  }

  public static addOrUpdateFunction(fn: UserDefinedFunction): void {
    const key = fn.name.toUpperCase().trim();
    this.globalUdfs.set(key, fn);
  }

  public static removeFunction(name: string): boolean {
    const key = name.toUpperCase().trim();
    return this.globalUdfs.delete(key);
  }

  /**
   * Imports UDFs from a JSON string.
   */
  public static importFromJson(jsonString: string): { imported: number; functions: UserDefinedFunction[] } {
    try {
      const parsed: unknown = JSON.parse(jsonString);
      const isObjWithFunctions = (val: unknown): val is { functions: unknown[] } =>
        typeof val === 'object' && val !== null && 'functions' in val && Array.isArray((val as { functions: unknown[] }).functions);
      const list: unknown[] = Array.isArray(parsed) ? parsed : (isObjWithFunctions(parsed) ? parsed.functions : []);
      const valid: UserDefinedFunction[] = [];

      for (const item of list) {
        if (item && typeof item === 'object') {
          const rec = item as Record<string, unknown>;
          if (typeof rec.name === 'string' && typeof rec.body === 'string') {
            valid.push({
              id: typeof rec.id === 'string' ? rec.id : `udf_${Math.random().toString(36).substring(2, 9)}`,
              name: rec.name.trim(),
              parameters: Array.isArray(rec.parameters)
                ? rec.parameters.filter((p): p is string => typeof p === 'string')
                : [],
              body: rec.body,
              description: typeof rec.description === 'string' ? rec.description : '',
              category: typeof rec.category === 'string' ? rec.category : 'Geral',
              returnType: typeof rec.returnType === 'string' ? rec.returnType : 'Variant',
              updatedAt: new Date().toISOString(),
            });
          }
        }
      }

      for (const fn of valid) {
        this.addOrUpdateFunction(fn);
      }

      return { imported: valid.length, functions: this.getFunctions() };
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e);
      throw new DaxError('Execution', `Falha ao importar biblioteca de UDFs: ${msg}`);
    }
  }

  /**
   * Exports current UDFs to formatted JSON.
   */
  public static exportToJson(): string {
    return JSON.stringify(
      {
        version: '1.0',
        exportedAt: new Date().toISOString(),
        functions: this.getFunctions(),
      },
      null,
      2
    );
  }
}
