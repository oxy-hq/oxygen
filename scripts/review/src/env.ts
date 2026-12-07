// Reading tunables out of the environment. Two shapes, in a module that imports nothing,
// so `config.ts` and the resolvers above it can both use them without an import cycle.

export type Env = Record<string, string | undefined>;

/** The value of the first of `names` that is set to something non-empty, else `""`. */
export function first(env: Env, names: readonly string[]): string {
  for (const name of names) {
    const value = env[name];
    if (value) return value;
  }
  return "";
}

/**
 * A dollar amount from `env`, or `fallback`.
 *
 * Anything that is not a finite number above zero is the fallback, because these numbers
 * are spend limits: `Number("2 usd")` is `NaN`, and a `NaN` cap is not a cap at all --
 * every comparison against it is false. A typo in a CI variable must not quietly remove
 * the limit it was trying to set.
 */
export function usd(env: Env, name: string, fallback: number): number {
  const raw = env[name];
  if (raw === undefined || raw.trim() === "") return fallback;
  const value = Number(raw);
  return Number.isFinite(value) && value > 0 ? value : fallback;
}
