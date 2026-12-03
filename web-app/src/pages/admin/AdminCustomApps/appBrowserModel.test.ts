import { describe, expect, it } from "vitest";
import type { AppHealth, CustomApp } from "@/types/apps";
import { type OrgRow, orgRollups, scopeFrom, typeAheadTarget } from "./appBrowserModel";

/**
 * The specification for the column browser's two derived tiers.
 *
 * Written against the *reasons* in `appBrowserModel`'s header rather than against the
 * current output: that unknown health is never an all-clear, that a column's order does
 * not depend on health (because health repolls under the cursor), and that a stale
 * `?org=` cannot produce a tier with nothing in it.
 */

const app = (over: Partial<CustomApp> = {}): CustomApp =>
  ({
    id: over.id ?? over.slug ?? "a",
    slug: "oxy-starter",
    name: "Oxy Starter",
    org_slug: "acme",
    published_at: "2026-09-19T17:30:27Z",
    ...over
  }) as CustomApp;

describe("scopeFrom", () => {
  const orgs: OrgRow[] = [
    { orgSlug: "acme", appCount: 2, attention: 0, worst: null },
    { orgSlug: "mars", appCount: 1, attention: 0, worst: null }
  ];

  it("follows the selected app, ignoring a stale ?org=", () => {
    const selected = app({ org_slug: "mars" });
    expect(scopeFrom(selected, "acme", orgs)).toEqual({ kind: "org", orgSlug: "mars" });
  });

  it("reads ?org= only when no app is selected", () => {
    expect(scopeFrom(null, "acme", orgs)).toEqual({ kind: "org", orgSlug: "acme" });
    expect(scopeFrom(null, null, orgs)).toEqual({ kind: "all" });
  });

  it("falls back to All apps for an org nothing is filed under", () => {
    // A stale link should land somewhere real, not open a tier that cannot have rows.
    expect(scopeFrom(null, "deleted-org", orgs)).toEqual({ kind: "all" });
  });
});

describe("typeAheadTarget", () => {
  const labels = ["acme", "local", "mars", "mars-eu"];

  it("cycles through the matches when one key is pressed repeatedly", () => {
    expect(typeAheadTarget(labels, "m", 0)).toBe(2);
    expect(typeAheadTarget(labels, "m", 2)).toBe(3);
    // …and wraps rather than stopping at the end.
    expect(typeAheadTarget(labels, "m", 3)).toBe(2);
  });

  it("refines onto the row it is already on once the buffer grows", () => {
    // Pressing m-a-r-s from row 2 must stay on `mars`, not skip to `mars-eu`.
    expect(typeAheadTarget(labels, "mars", 2)).toBe(2);
  });

  it("reaches a row before the cursor by wrapping", () => {
    expect(typeAheadTarget(labels, "a", 3)).toBe(0);
  });

  it("matches on a prefix, case-insensitively, and nothing else", () => {
    expect(typeAheadTarget(["Store Ops"], "st", 0)).toBe(0);
    // Not a substring search: "ops" does not select "Store Ops". Finder's behaviour, and
    // the one that makes repeated keys predictable.
    expect(typeAheadTarget(["Store Ops"], "ops", 0)).toBe(null);
  });

  it("answers null rather than guessing", () => {
    expect(typeAheadTarget(labels, "zz", 0)).toBe(null);
    expect(typeAheadTarget([], "a", 0)).toBe(null);
    expect(typeAheadTarget(labels, "", 0)).toBe(null);
  });
});

describe("orgRollups", () => {
  const measured = (entries: [string, string, AppHealth][]) =>
    new Map(entries.map(([id, org, h]) => [id, { org_slug: org, health: h }]));

  it("rolls each org up from the server's counts and the health filed under it", () => {
    const { rows, all } = orgRollups(
      [
        { org_slug: "mars", app_count: 2, published_count: 2 },
        { org_slug: "acme", app_count: 3, published_count: 2 }
      ],
      measured([
        ["a1", "acme", "down"],
        ["a2", "acme", "operational"],
        ["m1", "mars", "operational"],
        ["m2", "mars", "operational"]
      ])
    );
    expect(rows.map((r) => [r.orgSlug, r.appCount, r.attention, r.worst])).toEqual([
      ["acme", 3, 1, "down"],
      ["mars", 2, 0, "operational"]
    ]);
    expect(all).toEqual({ appCount: 5, attention: 1, worst: "down" });
  });

  it("never reads published apps health did not report on as healthy", () => {
    // Two published, neither measured: unknown, not an all-clear and not a draft. An
    // all-clear here is the bug `statusOf` exists to prevent.
    const { rows } = orgRollups(
      [{ org_slug: "acme", app_count: 3, published_count: 2 }],
      measured([])
    );
    expect(rows[0]).toMatchObject({ attention: 0, worst: null });
  });

  it("lets a draft be the worst thing only when nothing else is there", () => {
    const { rows } = orgRollups(
      [{ org_slug: "acme", app_count: 1, published_count: 0 }],
      undefined
    );
    expect(rows[0]).toMatchObject({ appCount: 1, attention: 0, worst: "draft" });
  });
});
