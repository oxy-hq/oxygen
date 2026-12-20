import { describe, expect, it } from "vitest";
import { auditChange } from "./auditChange";

describe("auditChange", () => {
  it("says nothing for a row that recorded no change", () => {
    expect(auditChange(null, null)).toEqual([]);
    expect(auditChange(undefined, undefined)).toEqual([]);
  });

  it("lists only the fields that differ", () => {
    expect(
      auditChange(
        { role: "app_operator", scope_all: true, scope_org_ids: [] },
        { role: "app_operator", scope_all: false, scope_org_ids: ["o-1"] }
      )
    ).toEqual([
      { key: "scope_all", before: "true", after: "false" },
      { key: "scope_org_ids", before: "[]", after: '["o-1"]' }
    ]);
  });

  it("reads a grant as from none and a removal as to none", () => {
    expect(auditChange(null, { role: "member" })).toEqual([
      { key: "role", before: "none", after: "member" }
    ]);
    expect(auditChange({ role: "member" }, null)).toEqual([
      { key: "role", before: "member", after: "none" }
    ]);
  });

  it("shows a value that is not an object whole", () => {
    expect(auditChange("org", "members")).toEqual([{ key: "", before: "org", after: "members" }]);
    expect(auditChange(["a"], ["a"])).toEqual([]);
  });

  it("is empty when both sides are equal", () => {
    expect(auditChange({ role: "admin" }, { role: "admin" })).toEqual([]);
  });
});
