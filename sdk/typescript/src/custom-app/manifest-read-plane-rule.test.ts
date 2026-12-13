import { describe, expect, it } from "vitest";
import { readPlaneRule } from "./manifest-read-plane-rule";
import { validateOxyAppManifest } from "./manifest-validate";

const errors = (functions: Record<string, unknown>) =>
  readPlaneRule({ functions }).map((i) => `${i.path}: ${i.message}`);

describe("readOnly / reactive rule", () => {
  it("accepts the documented shapes", () => {
    expect(
      errors({ a: { route: true, readOnly: true, reactive: { maxAgeSeconds: 300 } } })
    ).toEqual([]);
    expect(errors({ a: { readOnly: true, reactive: {} } })).toEqual([]);
    expect(errors({ a: { readOnly: false, destinations: ["x"] } })).toEqual([]);
    expect(errors({ a: {} })).toEqual([]);
  });

  it("reactive needs readOnly and a route", () => {
    expect(errors({ a: { reactive: {} } })[0]).toMatch(/reactive without readOnly: true/);
    expect(errors({ a: { readOnly: true, route: false, reactive: {} } })[0]).toMatch(
      /needs a route/
    );
  });

  it("maxAgeSeconds is 1..3600 and nothing else is a reactive setting", () => {
    for (const bad of [0, 3601, 1.5, "60", -1]) {
      expect(errors({ a: { readOnly: true, reactive: { maxAgeSeconds: bad } } })[0]).toMatch(
        /1 to 3600/
      );
    }
    expect(errors({ a: { readOnly: true, reactive: { maxAgeSeconds: 3600 } } })).toEqual([]);
    expect(errors({ a: { readOnly: true, reactive: { ttl: 1 } } })[0]).toMatch(
      /not a reactive setting/
    );
    expect(errors({ a: { readOnly: true, reactive: 5 } })[0]).toMatch(/must be an object/);
  });

  it("readOnly excludes every writing capability", () => {
    const clashes: Record<string, Record<string, unknown>> = {
      destinations: { destinations: ["w"] },
      customerWarehouseWrites: { customerWarehouseWrites: { w: "why" } },
      "secrets.write": { secrets: { write: true } },
      "email.send": { email: { send: true } },
      notify: { notify: { kinds: {} } },
      "events.publish": { events: { publish: ["e"] } },
      "storage.write": { storage: { write: true } },
      webhook: { webhook: { verify: {} } },
      cache: { cache: { ttlSeconds: 5 } },
      llm: { llm: { enabled: true } }
    };
    for (const [field, spec] of Object.entries(clashes)) {
      expect(errors({ a: { readOnly: true, ...spec } })[0]).toContain(
        `readOnly: true and ${field}.`
      );
    }
    expect(errors({ a: { readOnly: true, storage: { read: true }, secrets: {} } })).toEqual([]);
    expect(errors({ a: { readOnly: true, llm: { enabled: false } } })).toEqual([]);
  });

  it("readOnly must be a boolean, and the validator reports these", () => {
    expect(errors({ a: { readOnly: "yes" } })[0]).toMatch(/must be true or false/);
    const issues = validateOxyAppManifest({
      schemaVersion: 2,
      slug: "x",
      functions: { a: { readOnly: true, cache: { ttlSeconds: 5 } } }
    });
    expect(
      issues.some((i) => i.level === "error" && i.message.includes("readOnly: true and cache"))
    ).toBe(true);
  });
});
