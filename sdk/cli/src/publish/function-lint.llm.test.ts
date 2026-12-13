/**
 * The `ctx.llm.complete` rows of the Oxy Functions lint, kept beside
 * `function-lint.test.ts`: the capability map answers `llm.enabled`, and the
 * violating fixture's `ctx.llm.complete(` line is reported as missing it.
 */

import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { capabilitiesFor } from "./capabilities.js";
import { lintAppFunctions } from "./function-lint.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = resolve(HERE, "..", "..", "fixtures", "function-lint", "capability-violating");

describe("ctx.llm.complete in the capability lint", () => {
  it("is gated by llm.enabled", () => {
    expect(capabilitiesFor("llm.complete").map((c) => c.manifest)).toEqual(["llm.enabled"]);
  });

  it("reports a call whose manifest entry lacks the gate", () => {
    const manifest = JSON.parse(readFileSync(join(FIXTURE, "oxy-app.json"), "utf8"));
    const issues = lintAppFunctions(FIXTURE, manifest).issues.filter(
      (i) => i.rule === "capability"
    );
    const llm = issues.filter((i) => i.message.includes("`llm.enabled` capability"));
    expect(llm.map((i) => i.path)).toEqual(["line 13"]);
  });
});

describe("the invoice-reader example", () => {
  it("lints clean, and the lint read its ctx.llm.complete call", () => {
    const dir = resolve(
      HERE,
      "..",
      "..",
      "..",
      "..",
      "customer-apps",
      "examples",
      "invoice-reader"
    );
    const manifest = JSON.parse(readFileSync(join(dir, "oxy-app.json"), "utf8"));
    const result = lintAppFunctions(dir, manifest);
    expect(result.issues).toEqual([]);
    expect(result.skipped).toEqual([]);
    expect(result.files).not.toEqual([]);
  });
});
