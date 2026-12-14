import { describe, expect, it } from "vitest";
import { versionLookup } from "./buildVersion";

describe("versionLookup", () => {
  const versionOf = versionLookup([
    { id: "row-1", build_id: "pulse-r4-5aef289ebb37" },
    { id: "row-2", build_id: "2e7ae899f6ee1234abcd" }
  ]);

  it("names a build by the id it was published as, a commit cut to seven", () => {
    expect(versionOf("row-1")).toBe("pulse-r4-5aef289ebb37");
    expect(versionOf("row-2")).toBe("2e7ae89");
  });

  it("names a build gone from the history by the start of its uuid", () => {
    expect(versionOf("9f3c2a10-0000-4000-8000-000000000000")).toBe("9f3c2a10");
  });

  it("names nothing for a session that carried no build", () => {
    expect(versionOf("")).toBeNull();
  });
});
