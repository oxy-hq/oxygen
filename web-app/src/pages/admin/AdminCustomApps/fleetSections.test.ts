import { describe, expect, it } from "vitest";
import type { CustomApp } from "@/types/apps";
import type { HealthIndex } from "./appStatus";
import { fleetSections } from "./fleetSections";

const app = (id: string): CustomApp =>
  ({ id, name: id, slug: id, org_slug: "acme", published_at: "2026-12-01T00:00:00Z" }) as CustomApp;

const health = (pairs: [string, "down" | "operational" | "not_measured"][]): HealthIndex =>
  new Map(pairs.map(([id, h]) => [id, { health: h }]));

describe("fleetSections", () => {
  it("leads with the apps that want a person, keeping each group's order", () => {
    const rows = [app("a"), app("b"), app("c"), app("d")];
    const h = health([
      ["a", "down"],
      ["b", "operational"],
      ["c", "not_measured"],
      ["d", "operational"]
    ]);
    expect(fleetSections(rows, h).map((s) => [s.id, s.apps.map((a) => a.id)])).toEqual([
      ["attention", ["a", "c"]],
      ["rest", ["b", "d"]]
    ]);
  });

  it("draws no headings when there is nothing to split", () => {
    const rows = [app("a"), app("b")];
    const fine = fleetSections(
      rows,
      health([
        ["a", "operational"],
        ["b", "operational"]
      ])
    );
    expect(fine).toEqual([{ id: "all", title: null, apps: rows }]);
    const allBad = fleetSections(
      rows,
      health([
        ["a", "down"],
        ["b", "down"]
      ])
    );
    expect(allBad.map((s) => s.title)).toEqual([null]);
  });

  it("never files an app whose health is unknown under attention", () => {
    const rows = [app("a"), app("b")];
    const sections = fleetSections(rows, health([["a", "down"]]));
    expect(sections[0].apps.map((a) => a.id)).toEqual(["a"]);
    expect(sections[1].apps.map((a) => a.id)).toEqual(["b"]);
  });
});

describe("fleetSections with a paused app", () => {
  it("files a paused app under what wants a look, not under everything else", () => {
    const rows = [{ ...app("p"), functions_paused: true } as CustomApp, app("b"), app("c")];
    const h = health([
      ["p", "operational"],
      ["b", "operational"],
      ["c", "operational"]
    ]);
    expect(fleetSections(rows, h).map((s) => [s.id, s.apps.map((a) => a.id)])).toEqual([
      ["attention", ["p"]],
      ["rest", ["b", "c"]]
    ]);
  });
});
