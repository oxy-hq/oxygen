import { describe, expect, it } from "vitest";
import { concurrencyRule } from "./manifest-concurrency-rule";
import { validateOxyAppManifest } from "./manifest-validate";

const errors = (functions: Record<string, unknown>) =>
  concurrencyRule({ functions }).map((i) => `${i.path}: ${i.message}`);

const manifestErrors = (functions: Record<string, unknown>) =>
  validateOxyAppManifest({ schemaVersion: 2, slug: "x", functions })
    .filter((i) => i.level === "error")
    .map((i) => i.path);

describe("concurrency rule", () => {
  it("accepts functions that share a group with one max", () => {
    const model = { task: true, concurrency: { group: "model", max: 3 } };
    expect(
      errors({ a: model, b: model, c: { concurrency: { group: "export", max: 1 } }, d: {} })
    ).toEqual([]);
  });

  it("refuses one group with two maxes, naming both functions", () => {
    const found = errors({
      a: { concurrency: { group: "model", max: 3 } },
      b: { concurrency: { group: "model", max: 2 } }
    });
    expect(found).toHaveLength(1);
    expect(found[0]).toMatch(/^functions\.b\.concurrency\.max: /);
    expect(found[0]).toContain('Functions "a" and "b" both name concurrency group "model"');
  });

  it("the validator refuses what publish refuses", () => {
    expect(manifestErrors({ a: { concurrency: { group: "model", max: 16 } } })).toEqual([]);
    for (const bad of [
      { group: "model", max: 0 },
      { group: "model", max: 17 },
      { group: "model", max: 2.5 },
      { group: "Model", max: 3 },
      { group: "a/b", max: 3 },
      { group: "model" },
      { max: 3 },
      { group: "model", max: 3, priority: 1 },
      "model"
    ]) {
      expect(manifestErrors({ a: { concurrency: bad } }), JSON.stringify(bad)).not.toEqual([]);
    }
    expect(
      manifestErrors({
        a: { concurrency: { group: "model", max: 3 } },
        b: { concurrency: { group: "model", max: 2 } }
      })
    ).toEqual(["functions.b.concurrency.max"]);
  });
});
