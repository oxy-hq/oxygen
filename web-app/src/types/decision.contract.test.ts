import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * `DecisionRunView` is the IDE's own copy of the decision run's poll shape: the
 * fleet image builds the web-app without the SDK's sources, so it cannot import
 * `@oxy-hq/sdk/decision`. It is held to the same runs the SDK's `DecisionRun` is:
 * `sdk/typescript/src/decision/contract/run.*.json`, blessed by `oxy-api-decision`
 * from the server's own serializers (`just bless-decision-contract`). Each is
 * assigned, as an object literal, to `DecisionRunView` under the app's compiler
 * options, so a field typed `number` that the server sends as `null`, or a field
 * the type does not declare, fails here.
 */
const here = path.dirname(fileURLToPath(import.meta.url));
const webApp = path.resolve(here, "../..");
const contract = path.resolve(webApp, "../sdk/typescript/src/decision/contract");
const tsc = path.join(webApp, "node_modules/.bin/tsc");

describe("DecisionRunView", () => {
  it("types every run the server serializes", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "oxy-web-decision-contract-"));
    try {
      const files = readdirSync(contract)
        .filter((f) => /^run\..+\.json$/.test(f))
        .map((f) => {
          const file = path.join(dir, `${f.replace(/\W/g, "_")}.ts`);
          const json = readFileSync(path.join(contract, f), "utf8");
          writeFileSync(
            file,
            `import type { DecisionRunView } from ${JSON.stringify(path.join(here, "decision"))};\n` +
              `export const run: DecisionRunView = ${json};\n`
          );
          return file;
        });
      expect(files.length).toBeGreaterThan(0);

      const config = path.join(dir, "tsconfig.json");
      writeFileSync(
        config,
        JSON.stringify({
          extends: path.join(webApp, "tsconfig.app.json"),
          compilerOptions: { noEmit: true },
          files,
          include: [],
          exclude: []
        })
      );
      let output = "";
      try {
        execFileSync(tsc, ["-p", config], { cwd: webApp, encoding: "utf8", stdio: "pipe" });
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
