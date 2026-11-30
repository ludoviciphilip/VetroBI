/** Nenhuma chamada ao backend pode deixar "Atualizando..." preso para sempre. */
export const REFRESH_STEP_TIMEOUT_MS = 120_000;

export function withTimeout<T>(p: Promise<T>, label: string, ms = REFRESH_STEP_TIMEOUT_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label}: sem resposta em ${Math.round(ms / 1000)}s`)), ms);
  });
  return Promise.race([p, timeout]).finally(() => clearTimeout(timer)) as Promise<T>;
}
