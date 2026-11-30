import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { dropPhosphorWeights, PHOSPHOR_WEIGHTS } from "./phosphorWeights";

const require = createRequire(import.meta.url);
const defsDir = join(dirname(require.resolve("@phosphor-icons/react")), "defs");
const defs = readdirSync(defsDir).filter((f) => f.endsWith(".es.js"));

/** Load a defs module without React: what comes back is its Map of weights. */
async function weightsOf(code: string): Promise<string[]> {
  const stubbed = code.replace(
    /^import \* as (\w+) from "react";/m,
    "const $1 = { createElement: (...a) => a, Fragment: 'F' };"
  );
  const mod = await import(`data:text/javascript,${encodeURIComponent(stubbed)}`);
  return [...(mod.default as Map<string, unknown>).keys()].sort();
}

describe("phosphorWeights", () => {
  it("keeps the drawn weights of every glyph the package ships, and only those", async () => {
    expect(defs.length).toBeGreaterThan(1000);
    const kept = [...PHOSPHOR_WEIGHTS].sort();
    for (const file of defs) {
      const code = readFileSync(join(defsDir, file), "utf8");
      expect(await weightsOf(code), `${file} as shipped`).toHaveLength(6);
      expect(await weightsOf(dropPhosphorWeights(code)), file).toEqual(kept);
    }
  });

  /// A weight the build dropped draws nothing, so every weight the app asks for must be kept.
  it("keeps every weight the app's source asks for", () => {
    const src = resolve(import.meta.dirname, "../src");
    const sources = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) =>
      /\.tsx?$/.test(f)
    );
    const asked = new Set<string>();
    for (const file of sources) {
      const text = readFileSync(join(src, file), "utf8");
      for (const m of text.matchAll(/\bweight(?:=|:\s*)\{?\s*['"]([a-z]+)['"]/g)) {
        asked.add(m[1] as string);
      }
    }
    expect(asked.has("regular")).toBe(true);
    for (const weight of asked) expect(PHOSPHOR_WEIGHTS, weight).toContain(weight);
  });
});
