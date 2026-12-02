// `@oxy-hq/sdk/decision`: the types a decision module is written against, and
// the one value it exports, `DecisionRowError`, whose shape the decision
// isolate's bootstrap reads (`name === "DecisionRowError"`, an integer `row`).

import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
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
const RADISH = join(REPO, "crates/decision/tests/integration/radish/radish.decision.ts");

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
            rootDir: REPO,
            paths: { "@oxy-hq/sdk/decision": [join(HERE, "index.ts")] }
          },
          files: [join(HERE, "fixture.decision.ts"), RADISH],
          include: []
        })
      );
      let output = "";
      try {
        execFileSync(join(PKG, "node_modules/.bin/tsc"), ["-p", config], {
          cwd: PKG,
          encoding: "utf8",
          stdio: "pipe"
        });
      } catch (e) {
        const err = e as { stdout?: string; stderr?: string };
        output = `${err.stdout ?? ""}${err.stderr ?? ""}` || String(e);
      }
      expect(output).toBe("");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 60_000);
});
