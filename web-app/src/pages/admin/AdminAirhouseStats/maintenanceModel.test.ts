import { describe, expect, it } from "vitest";
import { forTenant, mergedNothing, tenantOptions } from "./maintenanceModel";
import { ACME, INITECH, POKEHOUSE, run } from "./monitorFixtures";

describe("mergedNothing", () => {
  it("is a run that had files waiting and merged none", () => {
    expect(mergedNothing(run())).toBe(true);
    expect(mergedNothing(run({ files_eliminated: 3 }))).toBe(false);
  });

  it("is not a run with nothing to merge, nor a dry run", () => {
    expect(mergedNothing(run({ backlog_files_before: 0, stop_reason: "Drained" }))).toBe(false);
    expect(mergedNothing(run({ dry_run: true }))).toBe(false);
  });

  it("is a run that stopped as stalled even with an empty backlog", () => {
    expect(mergedNothing(run({ backlog_files_before: 0, stop_reason: "stalled" }))).toBe(true);
  });
});

describe("tenantOptions", () => {
  it("lists each tenant once, by name", () => {
    const options = tenantOptions([POKEHOUSE, ACME, POKEHOUSE, INITECH], null);
    expect(options.map((o) => o.label)).toEqual([
      "Acme / default",
      "oxy-ws-initech",
      "Poke House / prod"
    ]);
  });

  it("offers a selected tenant that has no rows", () => {
    expect(tenantOptions([ACME], "oxy-ws-gone").map((o) => o.id)).toContain("oxy-ws-gone");
  });
});

describe("forTenant", () => {
  it("narrows to one tenant, or keeps everything", () => {
    const rows = [{ tenant_id: "a" }, { tenant_id: "b" }];
    expect(forTenant(rows, "b")).toEqual([{ tenant_id: "b" }]);
    expect(forTenant(rows, null)).toBe(rows);
  });
});
