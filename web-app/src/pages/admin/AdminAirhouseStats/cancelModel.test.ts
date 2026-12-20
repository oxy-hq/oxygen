import { describe, expect, it } from "vitest";
import type { Statement, TenantNames } from "@/services/api/airhouseMonitor";
import { CANCEL_EXPLAINER, cancelTargetOf, deploymentCannotCancel, offReason } from "./cancelModel";
import { POKEHOUSE, statement } from "./monitorFixtures";

const row = (over: Partial<Statement & TenantNames> = {}): Statement & Partial<TenantNames> => ({
  ...statement({ pod_address: "10.0.0.7:8080" }),
  ...POKEHOUSE,
  ...over
});

describe("cancelTargetOf", () => {
  it("names the tenant, the pod's address and the statement", () => {
    const target = cancelTargetOf(row({ query_id: "q-9", pod: "dp-0" }));
    expect(target).toMatchObject({
      queryId: "q-9",
      tenant: POKEHOUSE.tenant_id,
      pod: "10.0.0.7:8080",
      podLabel: "dp-0",
      workspaceName: "prod"
    });
  });

  it.each(["queued", "waiting_write_lock", "running"] as const)(
    "offers a %s statement",
    (state) => {
      expect(cancelTargetOf(row({ state }))).not.toBeNull();
    }
  );

  it.each(["completed", "failed", "cancelled", ""])(
    "offers nothing for a %j statement a newer server might send",
    (state) => {
      // Outside the type on purpose: the list says what it knows today, and a
      // finished statement has nothing to signal.
      expect(cancelTargetOf(row({ state: state as never }))).toBeNull();
    }
  );

  it("offers nothing for a row with no pod address to aim at", () => {
    expect(cancelTargetOf(row({ pod_address: undefined }))).toBeNull();
    expect(cancelTargetOf(row({ pod_address: "" }))).toBeNull();
  });

  it("offers nothing for a row that names no tenant (the tenant page's rows)", () => {
    const { tenant_id: _omit, ...unnamed } = row();
    expect(cancelTargetOf(unnamed)).toBeNull();
  });

  it("falls back to no workspace name when Oxy has none for the tenant", () => {
    expect(cancelTargetOf(row({ workspace_name: null }))?.workspaceName).toBeNull();
  });
});

describe("deploymentCannotCancel", () => {
  it("is true for the two answers that hold for every statement", () => {
    expect(deploymentCannotCancel(409)).toBe(true);
    expect(deploymentCannotCancel(501)).toBe(true);
  });

  it.each([404, 400, 401, 403, 500, 502, 503, undefined])(
    "is false for %s, which is about one statement or one moment",
    (status) => {
      expect(deploymentCannotCancel(status)).toBe(false);
    }
  );
});

describe("the words", () => {
  it("puts the server's reason after the fact that cancel is off", () => {
    expect(offReason("This Airhouse version cannot cancel statements.")).toBe(
      "Cancel is off: This Airhouse version cannot cancel statements."
    );
  });

  it("says what a cancel does to the client and to a committed write", () => {
    const text = CANCEL_EXPLAINER.join(" ");
    expect(text).toContain("keeps its connection");
    expect(text).toContain("already committed stays committed");
  });
});
