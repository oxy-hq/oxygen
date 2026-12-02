import { describe, expect, it } from "vitest";
import type { Fleet, FleetRow } from "@/services/api/adminObservability";
import { summarizeFleet } from "./fleetSummary";
import {
  ACTIVE_GROUP,
  DEFAULT_PAGE,
  IDLE_GROUP,
  obsHref,
  obsPath,
  orgColumnRows,
  pageFrom
} from "./observabilityBrowserModel";

function row(name: string, cost: number, prior: number | null = null): FleetRow {
  return {
    org_id: `id-${name}`,
    org_name: name,
    org_slug: name.toLowerCase(),
    cost_usd: cost,
    run_count: cost > 0 ? 1 : 0,
    unpriced_runs: 0,
    input_tokens: 0,
    output_tokens: 0,
    cost_per_run_usd: null,
    monthly_run_rate_usd: null,
    unattended_run_share: null,
    cache_hit_share: null,
    requests: 0,
    sessions: 0,
    people: 0,
    apps: 0,
    p95_ms: null,
    failure_rate: null,
    function_compute_gbs: null,
    egress_gb: null,
    storage_gib_month: null,
    storage_usd: null,
    egress_usd: 0,
    compute_usd: null,
    cost_to_serve_usd: cost,
    prior_cost_to_serve_usd: prior
  };
}

function summary(rows: FleetRow[]) {
  const fleet: Fleet = {
    window_days: 30,
    apps_measured: true,
    storage_read: true,
    compute_priced: false,
    prior_read: true,
    prior_missing: null,
    provisioned_memory_mb: 128,
    rows
  };
  return summarizeFleet(fleet);
}

const VIEW = { days: 30, query: "" };

describe("pageFrom", () => {
  it("opens a bare org link on the default page, so links minted before pages still work", () => {
    expect(pageFrom(undefined)).toBe(DEFAULT_PAGE);
    expect(pageFrom("")).toBe(DEFAULT_PAGE);
  });

  it("reads each page the console has", () => {
    expect(pageFrom("cost")).toBe("cost");
    expect(pageFrom("resources")).toBe("resources");
    expect(pageFrom("apps")).toBe("apps");
  });

  it("says a page the console does not have, rather than showing another", () => {
    expect(pageFrom("performance")).toBeNull();
  });
});

describe("orgColumnRows", () => {
  it("lists active orgs most expensive first, then idle ones by name", () => {
    const rows = orgColumnRows(
      summary([row("Zeta", 0), row("Cheap", 3), row("Dear", 400), row("Alpha", 0)]),
      ""
    );
    expect(rows.map((r) => [r.row.org_name, r.group])).toEqual([
      ["Dear", ACTIVE_GROUP],
      ["Cheap", ACTIVE_GROUP],
      ["Alpha", IDLE_GROUP],
      ["Zeta", IDLE_GROUP]
    ]);
  });

  it("ends an active row in its cost, and an idle row in nothing", () => {
    const [dear, idle] = orgColumnRows(summary([row("Dear", 400), row("Idle", 0)]), "");
    expect(dear.trailing).toEqual({ text: "$400", problem: null });
    expect(idle.trailing).toEqual({ text: "", problem: null });
  });

  it("tones the cost only when it more than doubled on a figure that matters", () => {
    const rows = orgColumnRows(
      summary([row("Jumped", 100, 20), row("Steady", 90, 80), row("Tiny", 3, 0.5)]),
      ""
    );
    const by = Object.fromEntries(rows.map((r) => [r.row.org_name, r.trailing.problem]));
    expect(by.Jumped).toEqual({ label: "$100", tone: "warn" });
    expect(by.Steady).toBeNull();
    // $0.50 to $3 is a sixfold rise on pocket change: no colour for it.
    expect(by.Tiny).toBeNull();
  });

  it("filters both groups by name or slug", () => {
    const rows = orgColumnRows(
      summary([row("Acme", 10), row("Globex", 20), row("Acme Labs", 0)]),
      "acme"
    );
    expect(rows.map((r) => r.row.org_name)).toEqual(["Acme", "Acme Labs"]);
  });
});

describe("obsHref", () => {
  it("spells the default page as the bare org path every older link already uses", () => {
    expect(obsHref("o1", "cost", VIEW)).toBe("/admin/observability/orgs/o1?days=30");
    expect(obsHref("o1", "apps", VIEW)).toBe("/admin/observability/orgs/o1/apps?days=30");
  });

  it("carries the window and the filter, and drops an empty filter", () => {
    expect(obsHref(null, null, { days: 7, query: "acme" })).toBe(
      "/admin/observability?days=7&q=acme"
    );
    expect(obsHref(null, null, VIEW)).toBe("/admin/observability?days=30");
  });
});

describe("obsPath", () => {
  it("is one unlinked segment on the fleet", () => {
    expect(obsPath(null, null, VIEW)).toEqual([{ label: "All organizations" }]);
  });

  it("links every tier above the page you are on, and not the page", () => {
    expect(obsPath({ id: "o1", name: "Acme" }, "apps", VIEW)).toEqual([
      { label: "All organizations", to: "/admin/observability?days=30" },
      { label: "Acme", to: "/admin/observability/orgs/o1?days=30" },
      { label: "Apps" }
    ]);
  });

  it("ends at the org when the page is one the console does not have", () => {
    expect(obsPath({ id: "o1", name: "Acme" }, null, VIEW)).toEqual([
      { label: "All organizations", to: "/admin/observability?days=30" },
      { label: "Acme" }
    ]);
  });
});
