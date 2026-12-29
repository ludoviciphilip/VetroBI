#!/usr/bin/env node
// Converte tests/dax-corpus/.report-rust.json em docs/DAX_CONFORMANCE.md.
// Uso: rode o harness Rust e depois `node scripts/dax-conformance-report.mjs`.
// v0.12 Rodada 2 (passo final): só o motor Rust — saiu o harness/coluna TS.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const corpus = path.join(root, 'tests/dax-corpus');

const load = engine => {
  const p = path.join(corpus, `.report-${engine}.json`);
  if (!fs.existsSync(p)) throw new Error(`Relatório ausente: ${p} (rode o harness do motor ${engine})`);
  return JSON.parse(fs.readFileSync(p, 'utf8'));
};

const rust = load('rust');
const rustMap = new Map(rust.results.map(r => [r.id, r]));
const ids = [...rustMap.keys()].sort();

const cats = new Map();
for (const id of ids) {
  const cat = rustMap.get(id).category;
  const c = cats.get(cat) ?? { total: 0, rust: 0 };
  c.total += 1;
  if (rustMap.get(id)?.pass) c.rust += 1;
  cats.set(cat, c);
}

const pct = (a, b) => (b ? `${((100 * a) / b).toFixed(1)}%` : '—');
const fmt = v => (v === undefined ? '—' : JSON.stringify(v));
const lines = [];
lines.push('# Conformidade DAX medida (corpus)');
lines.push('');
lines.push('> Gerado por `scripts/dax-conformance-report.mjs` a partir de `tests/dax-corpus/`. Não edite à mão.');
lines.push('> Cada caso tem resultado esperado conferido de forma independente do motor.');
lines.push('> Até a v0.11 havia também um motor TypeScript (legado) rodando os mesmos');
lines.push('> casos para comparação; saiu na v0.12 Rodada 2 — o motor único agora é o Rust.');
lines.push('');
lines.push(`**Casos:** ${ids.length} · **Rust:** ${rust.passing}/${rust.total} (${pct(rust.passing, rust.total)})`);
lines.push('');
lines.push('| Categoria | Casos | Rust |');
lines.push('| :--- | ---: | ---: |');
for (const [cat, c] of [...cats.entries()].sort()) {
  lines.push(`| ${cat} | ${c.total} | ${c.rust} (${pct(c.rust, c.total)}) |`);
}
lines.push('');
const failing = ids.filter(id => !rustMap.get(id)?.pass);
lines.push(`## Casos com falha (${failing.length})`);
lines.push('');
if (failing.length) {
  lines.push('| Caso | Rust |');
  lines.push('| :--- | :--- |');
  for (const id of failing) {
    const cell = r => (!r ? '—' : r.pass ? '✅' : `❌ ${r.error ? `erro: ${String(r.error).slice(0, 60)}` : fmt(r.actual)}`);
    lines.push(`| \`${id}\` | ${cell(rustMap.get(id))} |`);
  }
} else {
  lines.push('Nenhuma. 🎉');
}
lines.push('');

const out = path.join(root, 'docs/DAX_CONFORMANCE.md');
fs.writeFileSync(out, lines.join('\n'));

// Casos aprovados que usam cada função (mostrado na tela de conformidade).
const functions = {};
for (const file of fs.readdirSync(path.join(corpus, 'cases')).filter(f => f.endsWith('.json')).sort()) {
  for (const c of JSON.parse(fs.readFileSync(path.join(corpus, 'cases', file), 'utf8')).cases) {
    if (!rustMap.get(c.id)?.pass) continue;
    const names = [...c.expr.replace(/"[^"]*"/g, '""').matchAll(/([A-Za-z][A-Za-z0-9_.]*)\s*\(/g)];
    for (const name of new Set(names.map(m => m[1].toUpperCase()))) functions[name] = (functions[name] ?? 0) + 1;
  }
}

// Número exibido no app (tela inicial). Um teste garante que acompanha a baseline.
fs.writeFileSync(
  path.join(root, 'src/data/daxConformance.json'),
  JSON.stringify(
    { engine: 'rust', passing: rust.passing, total: rust.total, functions: Object.fromEntries(Object.entries(functions).sort()) },
    null,
    2
  ) + '\n'
);
console.log(`Escrito ${path.relative(root, out)} — Rust ${rust.passing}/${rust.total}`);
