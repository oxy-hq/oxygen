import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * The `design-reference` scope (the shell and the home) is the SDK theme written on a class
 * instead of `:root`. Its values are copied by hand, so this fails the moment
 * one stops matching the web app's copy of the SDK theme (`sdk-theme.css`, which
 * the SDK's generator keeps byte-identical to the shipped theme).
 */
const here = path.dirname(fileURLToPath(import.meta.url));
const read = (file: string) => readFileSync(path.join(here, file), "utf8");
const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");

/** The declarations of the first rule whose selector is exactly `selector`. */
function block(css: string, selector: string): Map<string, string> {
  const start = css.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`no rule for ${selector}`);
  const open = css.indexOf("{", start);
  const body = css.slice(open + 1, css.indexOf("\n}", open));
  const out = new Map<string, string>();
  for (const [, name, value] of body.matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)) {
    out.set(name, value.replace(/\s+/g, " ").trim());
  }
  return out;
}

const sdk = strip(read("../shadcn/sdk-theme.css"));
const scope = strip(read("theme.css"));
const modes = [
  { mode: "light", sdk: block(sdk, ":where(:root)"), scope: block(scope, ".design-reference") },
  {
    mode: "dark",
    sdk: block(sdk, ':where(:root.dark, :root[data-oxy-mode="dark"])'),
    scope: block(scope, ".dark .design-reference,\n.dark.design-reference")
  }
];

/**
 * Names the scope sets to something other than the SDK's value, or that the SDK
 * does not have, and why. Anything else must equal the SDK's value.
 */
const ON_PURPOSE: Record<string, string> = {
  "--border": "shadcn's `border` utility draws every card: the hairline, not the 3:1 edge",
  "--input": "shadcn's input edge: the SDK's field edge",
  "--ring": "shadcn's focus ring: the SDK's focus ring colour",
  "--sidebar-background": "the web app's rail and top bar read this name; the SDK has `--sidebar`",
  "--control-border": "a quiet control's edge, which the SDK has no name for",
  "--radius": "shadcn's radius: square, as every SDK radius is",
  "--success": "the SDK's derived name (sdk-theme.css @layer theme), for the app's `text-success`",
  "--warning": "the SDK's derived name (sdk-theme.css @layer theme), for the app's `text-warning`",
  "--error": "the SDK's derived name (sdk-theme.css @layer theme), for the app's `text-error`",
  "--info": "the SDK's derived name (sdk-theme.css @layer theme): the link blue",
  "--status-info-bg": "the SDK's derived name (sdk-theme.css @layer theme): the brand tint",
  "--font-sans":
    "the design system names Inter ahead of the SDK's system stack (customer-tooling oxy-design-system, 'The face is Inter, everywhere')"
};

/**
 * The web app's own aliases of the status family (light.css / dark.css), which the SDK
 * does not have, and shadcn's chart colours, which the SDK derives from its ramp in its
 * `@layer theme`. The scope takes each again from its own tokens, or it would keep the
 * value `:root` resolved from the old palette.
 */
const ALIASES =
  /^--(status-(success|warning|error|neutral)-text|badge-(success|warning|error|neutral)-(bg|text)|chart-(pass|fail|[1-5])|pct-p(50|95|99)|input-border-error)$/;

describe("the design-reference scope", () => {
  for (const { mode, sdk: theirs, scope: ours } of modes) {
    it(`matches the SDK theme in ${mode} mode`, () => {
      expect(ours.size).toBeGreaterThan(30);
      for (const [name, value] of ours) {
        if (name in ON_PURPOSE) continue;
        if (ALIASES.test(name)) {
          const to = value.match(/^var\((--[a-z0-9-]+)\)$/)?.[1];
          expect(!!to && ours.has(to) && theirs.has(to), `${name} (${mode}): ${value}`).toBe(true);
          continue;
        }
        expect(theirs.has(name), `${name} (${mode}) is not an SDK theme token`).toBe(true);
        expect(value, `${name} (${mode}) differs from sdk-theme.css`).toBe(theirs.get(name));
      }
    });
  }

  it("keeps its corners square, as the SDK theme's are", () => {
    expect(modes[0]?.sdk.get("--radius-surface")).toBe("0px");
    // A dot keeps its round: every `*-full` corner class, and React Flow's handles.
    const kept = scope.match(
      /\.design-reference\s+\*:not\(([^)]*)\)\s*\{\s*border-radius: 0;/
    )?.[1];
    for (const exempt of ["rounded-full", "rounded-l-full", "rounded-r-full", "rounded-t-full"]) {
      expect(kept, exempt).toContain(`[class*="${exempt}"]`);
    }
    expect(kept).toContain(".react-flow__handle");
  });

  it("takes the status aliases again, so none keeps the old palette", () => {
    const light = modes[0]?.scope;
    for (const name of [
      "--status-warning-text",
      "--badge-error-text",
      "--chart-fail",
      "--chart-1"
    ]) {
      expect(light?.has(name), name).toBe(true);
    }
  });
});
