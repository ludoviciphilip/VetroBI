// SPDX-License-Identifier: 0BSD
// v0.15 Frente N: cada `invoke` da ponte precisa de um comando Rust registrado,
// com os mesmos nomes de argumento (camelCase ↔ snake_case). Um nome errado só
// aparece em tempo de execução, como falha da ação inteira.
import { describe, it, expect } from 'vitest';
import { readFileSync, readdirSync, statSync } from 'fs';
import { join } from 'path';

const root = join(__dirname, '../../..');

function files(dir: string, ext: RegExp): string[] {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) return n === '__tests__' ? [] : files(p, ext);
    return ext.test(n) ? [p] : [];
  });
}

const read = (p: string) => readFileSync(p, 'utf8').replace(/\r\n/g, '\n');

/** Divide por vírgulas de primeiro nível. */
function split(s: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let cur = '';
  let prev = '';
  for (const ch of s) {
    if ('([{<'.includes(ch)) depth++;
    if (')]}'.includes(ch) || (ch === '>' && prev !== '=' && prev !== '-')) depth--;
    if (ch === ',' && depth === 0) {
      out.push(cur);
      cur = '';
    } else cur += ch;
    prev = ch;
  }
  out.push(cur);
  return out.map((x) => x.trim()).filter(Boolean);
}

/** Texto entre o delimitador em `open` e o par dele. */
function balanced(src: string, open: number): string {
  const [a, b] = src[open] === '{' ? ['{', '}'] : ['(', ')'];
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === a) depth++;
    if (src[i] === b && --depth === 0) return src.slice(open + 1, i);
  }
  throw new Error('sem par');
}

const camel = (s: string) => s.replace(/^_+/, '').replace(/_([a-z0-9])/g, (_, c) => c.toUpperCase());

function rustCommands() {
  const cmds = new Map<string, { required: string[]; all: string[] }>();
  const registered = new Set<string>();
  for (const f of files(join(root, 'src-tauri/src'), /\.rs$/)) {
    const src = read(f).replace(/^\s*\/\/.*$/gm, '');
    const handler = src.indexOf('generate_handler![');
    if (handler >= 0) {
      const list = src.slice(handler + 'generate_handler!['.length, src.indexOf(']', handler));
      split(list).forEach((n) => registered.add(n.split('::').pop()!));
    }
    for (const m of src.matchAll(/#\[tauri::command[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([a-z]+\))?\s+)?(?:async\s+)?fn\s+(\w+)\s*\(/g)) {
      const params = split(balanced(src, m.index! + m[0].length - 1))
        .map((p) => p.split(/:(?!:)/))
        .filter(([, ...ty]) => !/\b(State|Window|AppHandle|WebviewWindow)\b/.test(ty.join(':')))
        .map(([n, ...ty]) => ({ name: camel(n.trim().replace(/^mut /, '')), optional: /^\s*Option</.test(ty.join(':')) }));
      cmds.set(m[1], { required: params.filter((p) => !p.optional).map((p) => p.name), all: params.map((p) => p.name) });
    }
  }
  return { cmds, registered };
}

function frontendCalls() {
  const calls: { file: string; command: string; keys: string[]; spread: boolean }[] = [];
  for (const f of files(join(root, 'src'), /\.tsx?$/)) {
    const src = read(f);
    for (const m of src.matchAll(/\binvoke(?:<[^()]*?>)?\(\s*'([a-z0-9_]+)'/g)) {
      let rest = src.slice(m.index! + m[0].length).replace(/^\s*/, '');
      let keys: string[] = [];
      let spread = false;
      if (rest.startsWith(',')) {
        rest = rest.slice(1).replace(/^\s*/, '');
        if (rest.startsWith('{')) {
          const entries = split(balanced(rest, 0).replace(/\/\/.*$/gm, ''));
          spread = entries.some((e) => e.startsWith('...'));
          keys = entries.filter((e) => !e.startsWith('...')).map((e) => e.split(':')[0].trim());
        } else if (!rest.startsWith(')')) spread = true;
      }
      calls.push({ file: f.slice(root.length + 1), command: m[1], keys, spread });
    }
  }
  return calls;
}

describe('contrato ponte ↔ comandos Tauri', () => {
  const { cmds, registered } = rustCommands();
  const calls = frontendCalls();

  it('lê os dois lados', () => {
    expect(cmds.size).toBeGreaterThan(50);
    expect(calls.length).toBeGreaterThan(50);
  });

  it('todo comando chamado existe e está registrado', () => {
    const missing = calls.filter((c) => !cmds.has(c.command) || !registered.has(c.command));
    expect(missing.map((c) => `${c.file}: ${c.command}`)).toEqual([]);
  });

  it('os argumentos têm os nomes que o Rust espera', () => {
    const wrong = calls.flatMap((c) => {
      const cmd = cmds.get(c.command);
      if (!cmd) return [];
      const unknown = c.keys.filter((k) => !cmd.all.includes(k));
      const absent = c.spread ? [] : cmd.required.filter((k) => !c.keys.includes(k));
      return unknown.length || absent.length
        ? [`${c.file}: ${c.command} sobra [${unknown}] falta [${absent}]`]
        : [];
    });
    expect(wrong).toEqual([]);
  });
});
