/**
 * Ship only the Phosphor weights the app draws.
 *
 * Every `@phosphor-icons/react` glyph carries all six of its weights (`dist/defs/<Name>.es.js`
 * is a `Map` of bold, duotone, fill, light, regular and thin), and the component picks one at
 * render. The design system draws one weight, regular (set once on the `IconContext` provider
 * in `main.tsx`). Measured on the build's `ui-utils` chunk, which holds the app's ~220 glyphs:
 * 700 KB (157 KB gzip) with every weight, 190 KB (50 KB gzip) with regular alone — five sixths
 * of the glyphs' cost was weights never drawn.
 *
 * This drops the unused entries from each `defs` module, in the build and in the dev server's
 * dependency pre-bundle alike, so a page looks the same in both. A weight left out renders an
 * empty glyph, so `phosphorWeights.test.ts` fails on any `weight=` in `src/` that is not kept.
 * To draw another weight (`fill`, where a glyph is the data), add it to `PHOSPHOR_WEIGHTS`.
 */
import type { Plugin } from "vite";

export const PHOSPHOR_WEIGHTS = ["regular"] as const;

const ALL = ["bold", "duotone", "fill", "light", "regular", "thin"];
const DEFS = /[\\/]@phosphor-icons[\\/]react[\\/]dist[\\/]defs[\\/][^\\/]+\.es\.js$/;

/** A defs module with only `keep`'s entries. Each entry is one `[\n    "<weight>", … \n  ]`
 *  element of the Map's array, as the package's build lays it out; the test runs this over
 *  every defs module the package ships, so a layout change fails there, not in a browser. */
export function dropPhosphorWeights(
  code: string,
  keep: readonly string[] = PHOSPHOR_WEIGHTS
): string {
  const drop = ALL.filter((w) => !keep.includes(w));
  if (drop.length === 0) return code;
  const entry = new RegExp(`\\n  \\[\\n    "(?:${drop.join("|")})",\\n[\\s\\S]*?\\n  \\],?`, "g");
  return code.replace(entry, "");
}

const transform = (code: string, id: string) =>
  DEFS.test(id) ? { code: dropPhosphorWeights(code), map: null } : null;

/** For `plugins` (the build). */
export const phosphorWeights = (): Plugin => ({ name: "oxy:phosphor-weights", transform });

/** For `optimizeDeps.rolldownOptions.plugins` (the dev server's pre-bundle). */
export const phosphorWeightsPrebundle = () => ({ name: "oxy:phosphor-weights", transform });
