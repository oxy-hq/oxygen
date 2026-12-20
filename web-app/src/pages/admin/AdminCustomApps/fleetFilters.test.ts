import { describe, expect, it } from "vitest";
import type { AppHealth, CustomApp } from "@/types/apps";
import type { HealthIndex } from "./appStatus";
import { appliedStatus, discriminatingFilters, type FleetFilter } from "./fleetFilters";

/**
 * The specification for "All 3 · Needs attention 3 · Not measured 3" — three chips
 * that all selected the same three apps.
 *
 * The rule under test is `0 < n < total`. Everything else here is a consequence of it.
 */

const app = (id: string, over: Partial<CustomApp> = {}): CustomApp =>
  ({
    id,
    slug: `app-${id}`,
    name: `App ${id}`,
    org_slug: "acme",
    published_at: "2026-09-19T17:30:27Z",
    ...over
  }) as CustomApp;

const health = (...pairs: Array<[string, AppHealth]>): HealthIndex =>
  new Map(pairs.map(([id, h]) => [id, { health: h }]));

describe("discriminatingFilters", () => {
  it("offers nothing when every app shares one status — the case that shipped", () => {
    // Today's seeded fleet exactly: three apps, all not_measured. A chip here cannot
    // change what is on screen, so the row does not render at all.
    const apps = [app("a"), app("b"), app("c")];
    const h = health(["a", "not_measured"], ["b", "not_measured"], ["c", "not_measured"]);
    expect(discriminatingFilters(apps, h)).toEqual([]);
  });

  it("offers a chip that selects a proper subset", () => {
    const apps = [app("a"), app("b"), app("c")];
    const h = health(["a", "down"], ["b", "operational"], ["c", "operational"]);
    const filters = discriminatingFilters(apps, h);
    expect(filters.map((f) => [f.status, f.count])).toEqual([
      ["down", 1],
      ["operational", 2]
    ]);
  });

  it("never offers an All chip, because clearing a filter is the absence of one", () => {
    const apps = [app("a"), app("b")];
    const h = health(["a", "down"], ["b", "operational"]);
    const filters = discriminatingFilters(apps, h);
    expect(filters.map((f) => f.label)).not.toContain("All");
    // and no chip may match the whole fleet under another name
    for (const f of filters) expect(f.count).toBeLessThan(apps.length);
  });

  it("sorts worst first, so the chip worth clicking is the leftmost", () => {
    const apps = [app("a"), app("b"), app("c"), app("d")];
    const h = health(["a", "operational"], ["b", "degraded"], ["c", "down"], ["d", "operational"]);
    expect(discriminatingFilters(apps, h).map((f) => f.status)).toEqual([
      "down",
      "degraded",
      "operational"
    ]);
  });

  it("does not offer a chip for apps whose status is not known yet", () => {
    // `statusOf` returns null while health is in flight. A chip for that would invite
    // filtering on the absence of an answer — and would flicker into existence and
    // back out as the fetch lands.
    const apps = [app("a"), app("b"), app("c")];
    const h = health(["a", "down"]); // b and c unknown
    const filters = discriminatingFilters(apps, h);
    expect(filters.map((f) => f.status)).toEqual(["down"]);
    expect(filters.reduce((n, f) => n + f.count, 0)).toBe(1);
  });

  it("counts an unpublished app as a draft rather than by its health", () => {
    const apps = [app("a", { published_at: null }), app("b"), app("c")];
    const h = health(["a", "operational"], ["b", "operational"], ["c", "operational"]);
    expect(discriminatingFilters(apps, h).map((f) => [f.status, f.count])).toEqual([
      ["operational", 2],
      ["draft", 1]
    ]);
  });

  it("offers nothing for a fleet of one, whatever its status", () => {
    // One app cannot be narrowed to a proper subset of itself.
    expect(discriminatingFilters([app("a")], health(["a", "down"]))).toEqual([]);
  });
});

describe("appliedStatus", () => {
  const chip = (status: FleetFilter["status"]): FleetFilter => ({
    status,
    label: status,
    count: 1
  });

  it("applies a filter this scope offers", () => {
    expect(appliedStatus("draft", [chip("draft"), chip("down")])).toBe("draft");
  });

  it("drops one this scope does not offer", () => {
    // The bug this exists for: the column browser changes the scope under a chosen
    // filter, and the fleet re-renders rather than remounts, so the choice survives. On
    // the seeded deployment, "Draft" chosen over all apps and then `pokehouse-local`
    // opened gave zero rows, "Nothing matches" and NO chip to switch off.
    expect(appliedStatus("draft", [chip("down")])).toBe(null);
    expect(appliedStatus("draft", [])).toBe(null);
  });

  it("is null when nothing was chosen", () => {
    expect(appliedStatus(null, [chip("draft")])).toBe(null);
  });

  it("brings the choice back in a scope that can honour it", () => {
    // Deriving rather than clearing: passing through an org without drafts does not
    // forget that drafts were what you asked for.
    const chosen = "draft" as const;
    expect(appliedStatus(chosen, [])).toBe(null);
    expect(appliedStatus(chosen, [chip("draft")])).toBe("draft");
  });
});

describe("the Paused chip", () => {
  const paused = (id: string) => app(id, { functions_paused: true });

  it("is offered when it selects a proper subset, ranked after down and degraded", () => {
    const apps = [app("a"), paused("b"), app("c")];
    const h = health(["a", "down"], ["b", "operational"], ["c", "operational"]);
    expect(discriminatingFilters(apps, h).map((f) => [f.status, f.label, f.count])).toEqual([
      ["down", "Down", 1],
      ["paused", "Paused", 1],
      ["operational", "Operational", 1]
    ]);
  });

  it("is not offered when every app is paused: it would be the default by another name", () => {
    const apps = [paused("a"), paused("b")];
    expect(discriminatingFilters(apps, health(["a", "operational"], ["b", "quiet"]))).toEqual([]);
  });

  it("is not offered when none is", () => {
    const apps = [app("a"), app("b")];
    const filters = discriminatingFilters(apps, health(["a", "down"], ["b", "operational"]));
    expect(filters.map((f) => f.status)).not.toContain("paused");
  });
});
