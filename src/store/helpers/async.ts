/** Nenhuma chamada ao backend pode deixar "Atualizando..." preso para sempre. */
export const REFRESH_STEP_TIMEOUT_MS = 120_000;

/** v0.12.1 (rede de segurança extra): mesmo que cada passo individual de
 * `refreshAllData` já tenha seu próprio `withTimeout`, uma fonte com
 * muitas tabelas poderia encadear vários desses timeouts e deixar o botão
 * "Atualizar" preso por tempo demais, lido pelo usuário como "infinito".
 * Isto é um teto GLOBAL sobre a operação inteira — nunca o único
 * mecanismo (os timeouts por passo continuam sendo o que dá a mensagem de
 * erro específica), só a garantia de que `isRefreshingData` sempre volta a
 * `false` num tempo previsível, aconteça o que acontecer dentro.
 */
export const REFRESH_ALL_CEILING_MS = 10 * 60_000;

export function withTimeout<T>(p: Promise<T>, label: string, ms = REFRESH_STEP_TIMEOUT_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label}: sem resposta em ${Math.round(ms / 1000)}s`)), ms);
  });
  return Promise.race([p, timeout]).finally(() => clearTimeout(timer)) as Promise<T>;
}
