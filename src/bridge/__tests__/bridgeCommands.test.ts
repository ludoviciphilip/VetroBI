// SPDX-License-Identifier: 0BSD
/**
 * Contrato ponte <-> Rust: cada `invoke` de `tauriBridge.ts` tem de chamar um
 * comando registrado em `generate_handler!`, com os nomes de argumento que o
 * Tauri espera (camelCase dos parâmetros Rust). Um erro aqui só apareceria
 * com o app aberto.
 */
import { readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push({ cmd, args: args ?? {} });
    return [];
  }),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(async () => null), save: vi.fn(async () => null) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'main' }) }));
vi.mock('@tauri-apps/api/webviewWindow', () => ({ WebviewWindow: class { once() {} } }));

const src = (p: string) => readFileSync(resolve(__dirname, '../../..', p), 'utf8').replace(/\r\n/g, '\n');
const libRs = src('src-tauri/src/lib.rs');
/** Há comandos fora de `lib.rs` (ex.: `etl/commands.rs`). */
const allRust = (readdirSync(resolve(__dirname, '../../../src-tauri/src'), { recursive: true }) as string[])
  .filter(f => f.endsWith('.rs'))
  .map(f => src(join('src-tauri/src', f)))
  .join('\n');
const bridge = src('src/bridge/tauriBridge.ts');

const camel = (s: string) => s.replace(/_+([a-z])/g, (_, c) => c.toUpperCase());

/** Parâmetros que o frontend envia: tudo menos o que o Tauri injeta. */
function commandParams(name: string): { name: string; optional: boolean }[] {
  const m = allRust.match(new RegExp(`command[^\\]]*\\]\\s*(?:(?:#\\[[^\\]]*\\]|///[^\\n]*)\\s*)*(?:pub(?:\\([a-z]+\\))? )?(?:async )?fn ${name}\\s*(?:<[^>]*>)?\\(([\\s\\S]*?)\\)\\s*(?:->|\\{)`));
  if (!m) throw new Error(`comando ${name} sem #[command] no crate`);
  const parts: string[] = [];
  let depth = 0;
  let cur = '';
  for (const ch of m[1]) {
    if (ch === '<' || ch === '(') depth++;
    if (ch === '>' || ch === ')') depth--;
    if (ch === ',' && depth === 0) { parts.push(cur); cur = ''; } else cur += ch;
  }
  parts.push(cur);
  return parts
    .map(p => p.replace(/\/\/.*$/gm, '').trim())
    .filter(Boolean)
    .map(p => {
      const [n, ...t] = p.split(':');
      return { name: camel(n.trim().replace(/^mut /, '')), type: t.join(':').trim() };
    })
    .filter(p => !/(^|::)(Window|WebviewWindow|AppHandle|State<)/.test(p.type))
    .map(p => ({ name: p.name, optional: p.type.startsWith('Option<') }));
}

const registered = libRs
  .match(/generate_handler!\[([\s\S]*?)\]/)![1]
  .replace(/\/\/.*$/gm, '')
  .split(',')
  .map(s => s.trim().split('::').pop()!)
  .filter(Boolean);

const invoked = [...bridge.matchAll(/invoke(?:<[^()]*?>)?\(\s*'([a-z0-9_]+)'/g)].map(m => m[1]);

describe('tauriBridge <-> lib.rs', () => {
  beforeEach(() => {
    calls.length = 0;
  });

  it('todo comando chamado pela ponte está registrado', () => {
    expect(invoked.length).toBeGreaterThan(30);
    expect(invoked.filter(c => !registered.includes(c))).toEqual([]);
  });

  it('cada função exportada envia os argumentos que o comando declara', async () => {
    (globalThis as any).window = { __TAURI_INTERNALS__: {} };
    const api: Record<string, unknown> = await import('../tauriBridge');
    const problems: string[] = [];
    for (const [fnName, fn] of Object.entries(api)) {
      if (typeof fn !== 'function') continue;
      calls.length = 0;
      try {
        // Valores distintos e não nulos: `JSON` descartaria um `undefined`.
        // As que esperam um evento nunca resolvem: o invoke já foi registrado.
        await Promise.race([
          (fn as (...a: unknown[]) => unknown)('a', 'b', 'c', 'd', 'e', 'f'),
          new Promise(r => setTimeout(r, 50)),
        ]);
      } catch {
        // Funções que não são de comando podem recusar argumentos falsos.
      }
      for (const { cmd, args } of calls) {
        const params = commandParams(cmd);
        const sent = Object.keys(args);
        const unknown = sent.filter(k => !params.some(p => p.name === k));
        const missing = params.filter(p => !p.optional && !sent.includes(p.name)).map(p => p.name);
        if (unknown.length || missing.length) {
          problems.push(`${fnName} -> ${cmd}: sobrando [${unknown}] faltando [${missing}]`);
        }
      }
    }
    delete (globalThis as any).window;
    expect(problems).toEqual([]);
  });
});
