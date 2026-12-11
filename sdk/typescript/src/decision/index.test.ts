// `@oxy-hq/sdk/decision`: the types a decision module is written against, and
// the one value it exports, `DecisionRowError`, whose shape the decision
// isolate's bootstrap reads (`name === "DecisionRowError"`, an integer `row`).

import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { DecisionRowError } from "./index";

const HERE = dirname(fileURLToPath(import.meta.url));
const PKG = resolve(HERE, "../..");
const REPO = resolve(PKG, "../..");
/** The Radish gate's module (design §5), written as an app's would be, importing the
 * published path `@oxy-hq/sdk/decision`, resolved here to this package's source. */
const RADISH = join(REPO, "crates/decision/core/tests/integration/radish/radish.decision.ts");
/** Runs as the server serializes them (`a run as the server serializes it…`). */
const CONTRACT = join(HERE, "contract");

describe("@oxy-hq/sdk/decision", () => {
  it("DecisionRowError carries row", () => {
    const e = new DecisionRowError("stock is negative", 3);
    expect(e).toBeInstanceOf(Error);
    expect(e).toBeInstanceOf(DecisionRowError);
    expect(e.name).toBe("DecisionRowError");
    expect(e.row).toBe(3);
    expect(e.message).toBe("stock is negative");
    // What the bootstrap reads off a thrown value, and nothing else.
    const thrown: unknown = (() => {
      try {
        throw e;
      } catch (caught) {
        return caught;
      }
    })();
    const { name, row } = thrown as { name: unknown; row: unknown };
    expect(name).toBe("DecisionRowError");
    expect(Number.isInteger(row)).toBe(true);
  });

  it("decision types compile", () => {
    // The fixtures alone, under the package's compiler options: a module that
    // satisfies the types, with `@ts-expect-error` on what they must refuse, and
    // Radish's module.
    expect(typecheck([join(HERE, "fixture.decision.ts"), RADISH])).toBe("");
  }, 60_000);

  it("a run as the server serializes it is a DecisionRun", () => {
    // `contract/run.*.json` are runs as the poll route and `ctx.math.run` send
    // them. Each is assigned, as an object literal, to `DecisionRun`: a field
    // the types call `number` that the server sends as `null`, or a field the
    // types do not declare, fails the check.
    const dir = mkdtempSync(join(tmpdir(), "oxy-decision-contract-"));
    try {
      const files = readdirSync(CONTRACT)
        .filter((f) => /^run\..+\.json$/.test(f))
        .map((f) => {
          const file = join(dir, `${f.replace(/\W/g, "_")}.ts`);
          const json = readFileSync(join(CONTRACT, f), "utf8");
          writeFileSync(
            file,
            `import type { DecisionRun } from "@oxy-hq/sdk/decision";\nexport const run: DecisionRun = ${json};\n`
          );
          return file;
        });
      expect(files.length).toBeGreaterThan(0);
      expect(typecheck(files)).toBe("");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 60_000);
});

/** `tsc`'s complaints about `files`, under the package's compiler options; `""` when none. */
function typecheck(files: string[]): string {
  const dir = mkdtempSync(join(tmpdir(), "oxy-decision-types-"));
  try {
    const config = join(dir, "tsconfig.json");
    writeFileSync(
      config,
      JSON.stringify({
        extends: join(PKG, "tsconfig.json"),
        compilerOptions: {
          noEmit: true,
          declaration: false,
          declarationMap: false,
          rootDir: "/",
          paths: { "@oxy-hq/sdk/decision": [join(HERE, "index.ts")] }
        },
        files,
        include: []
      })
    );
    try {
      execFileSync(join(PKG, "node_modules/.bin/tsc"), ["-p", config], {
        cwd: PKG,
        encoding: "utf8",
        stdio: "pipe"
      });
      return "";
    } catch (e) {
      const err = e as { stdout?: string; stderr?: string };
      return `${err.stdout ?? ""}${err.stderr ?? ""}` || String(e);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
