/**
 * @license
 * SPDX-License-Identifier: Apache-2.0
 */

// v0.14 Rodada 1, Frente G: persistência por janela. Testa só a função
// pura que decide o nome do IndexedDB por janela (`resolveDbNameForWindowLabel`)
// — abrir um IndexedDB de verdade exigiria jsdom + um polyfill
// (fake-indexeddb, não presente no projeto); a lógica que importa para o
// isolamento é inteiramente esta decisão de nome, testável sem nenhum DOM.
import { describe, it, expect } from 'vitest';
import { resolveDbNameForWindowLabel, orphanWindowDbNames } from '../storage';

describe('resolveDbNameForWindowLabel (v0.14-G: persistência por janela)', () => {
  it('a janela "main" usa o nome de sempre (compat com quem já tinha projeto salvo)', () => {
    expect(resolveDbNameForWindowLabel('main')).toBe('InsightHubDB');
  });

  it('fora do Tauri (label nulo/undefined — dev no navegador, testes) usa o nome de sempre', () => {
    expect(resolveDbNameForWindowLabel(null)).toBe('InsightHubDB');
    expect(resolveDbNameForWindowLabel(undefined)).toBe('InsightHubDB');
  });

  it('uma janela extra (window-*) grava num banco próprio, sufixado pelo label', () => {
    expect(resolveDbNameForWindowLabel('window-abc123-1')).toBe('InsightHubDB__window-abc123-1');
  });

  it('duas janelas extras diferentes nunca resolvem para o mesmo nome', () => {
    const a = resolveDbNameForWindowLabel('window-a');
    const b = resolveDbNameForWindowLabel('window-b');
    expect(a).not.toBe(b);
  });

  it('é determinístico: o mesmo label sempre resolve para o mesmo nome', () => {
    expect(resolveDbNameForWindowLabel('window-xyz')).toBe(resolveDbNameForWindowLabel('window-xyz'));
  });
});

describe('orphanWindowDbNames (limpeza dos bancos de janelas fechadas)', () => {
  it('apaga só bancos de janelas extras que não estão mais abertas', () => {
    const all = ['InsightHubDB', 'InsightHubDB__window-a', 'InsightHubDB__window-b', 'OutroDB'];
    expect(orphanWindowDbNames(all, ['main', 'window-b'])).toEqual(['InsightHubDB__window-a']);
  });

  it('nunca apaga o banco da janela principal nem bancos alheios', () => {
    expect(orphanWindowDbNames(['InsightHubDB', 'OutroDB'], [])).toEqual([]);
  });
});
