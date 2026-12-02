import { describe, expect, it } from "vitest";
import type { CatalogEntry, CatalogInstallRow } from "@/services/api/catalog";
import {
  APP_ROW,
  appProblem,
  appsInOrder,
  catalogHref,
  catalogPath,
  catalogSummary,
  DEFAULT_GROUP,
  INSTALLED_GROUP,
  installProblem,
  installsInOrder,
  LISTED_GROUP,
  matchesQuery,
  NOT_INSTALLED_GROUP,
  pendingId,
  resolveInstall
} from "./catalogBrowserModel";

const install = (org: string, store: CatalogInstallRow["store"]): CatalogInstallRow => ({
  install_id: `i-${org}`,
  org_id: `org-${org}`,
  org_slug: org,
  slug: "people",
  store,
  pinned_build_id: null,
  last_error: null
});

const entry = (over: Partial<CatalogEntry>): CatalogEntry => ({
  app_id: "app-people",
  slug: "people",
  name: "People",
  publisher_org_slug: "oxy",
  is_default: false,
  writer: "app:cat__people",
  installs: [],
  not_installed: [],
  ...over
});

describe("installProblem", () => {
  it("tones a failed migration above a missing store, and says nothing otherwise", () => {
    expect(installProblem(install("a", "failed"))).toEqual({ label: "failed", tone: "danger" });
    expect(installProblem(install("a", "needs_store"))).toEqual({
      label: "needs store",
      tone: "warn"
    });
    expect(installProblem(install("a", "ready"))).toBeNull();
    // An install older than the record is not something to chase.
    expect(installProblem(install("a", "unknown"))).toBeNull();
  });
});

describe("appProblem", () => {
  it("names the worst problem, with a count once it is shared", () => {
    expect(appProblem(entry({ installs: [install("a", "ready")] }))).toBeNull();
    expect(
      appProblem(entry({ installs: [install("a", "needs_store"), install("b", "failed")] }))
    ).toEqual({ label: "failed", tone: "danger" });
    expect(
      appProblem(entry({ installs: [install("a", "needs_store"), install("b", "needs_store")] }))
    ).toEqual({ label: "2 need store", tone: "warn" });
    expect(
      appProblem(entry({ installs: [install("a", "failed"), install("b", "failed")] }))?.label
    ).toBe("2 failed");
  });
});

describe("appsInOrder", () => {
  it("lists default apps first, each group alphabetical regardless of case", () => {
    const order = appsInOrder(
      [
        entry({ app_id: "z", name: "zines" }),
        entry({ app_id: "p", name: "People", is_default: true }),
        entry({ app_id: "a", name: "Atlas" }),
        entry({ app_id: "d", name: "docs", is_default: true })
      ],
      ""
    );
    expect(order.map((o) => [o.entry.name, o.group])).toEqual([
      ["docs", DEFAULT_GROUP],
      ["People", DEFAULT_GROUP],
      ["Atlas", LISTED_GROUP],
      ["zines", LISTED_GROUP]
    ]);
  });

  it("keeps an app when an org it is installed in matches the filter", () => {
    const people = entry({ installs: [install("acme", "ready")] });
    const docs = entry({ app_id: "d", name: "Docs", slug: "docs" });
    expect(appsInOrder([people, docs], "ACME").map((o) => o.entry.name)).toEqual(["People"]);
  });
});

describe("matchesQuery", () => {
  it("matches name, slug, publisher, installed and not-installed orgs", () => {
    const e = entry({
      installs: [install("acme", "ready")],
      not_installed: [{ org_id: "org-g", org_slug: "globex", reason: "pending" }]
    });
    for (const q of ["", "peop", "PEOPLE", "oxy", "acme", "globex"])
      expect(matchesQuery(e, q)).toBe(true);
    expect(matchesQuery(e, "initech")).toBe(false);
  });
});

describe("installsInOrder and resolveInstall", () => {
  const e = entry({
    installs: [install("poke", "ready"), install("acme", "failed")],
    not_installed: [{ org_id: "org-g", org_slug: "globex", reason: "no_workspace" }]
  });

  it("puts installs before the orgs the app has not reached, each by org", () => {
    expect(installsInOrder(e).map((r) => [r.id, r.group])).toEqual([
      ["i-acme", INSTALLED_GROUP],
      ["i-poke", INSTALLED_GROUP],
      [pendingId("org-g"), NOT_INSTALLED_GROUP]
    ]);
  });

  it("resolves an install id and a pending org id, and nothing else", () => {
    expect(resolveInstall(e, "i-acme")?.kind).toBe("install");
    const pending = resolveInstall(e, pendingId("org-g"));
    expect(pending?.kind === "pending" && pending.org.reason).toBe("no_workspace");
    expect(resolveInstall(e, "i-gone")).toBeNull();
    // The app row is the tier's own row, never an install.
    expect(resolveInstall(e, APP_ROW)).toBeNull();
  });

  it("follows a pending link to the install its org has since received", () => {
    // `acme` was pending; after Install now it is an install, and the old link still lands.
    const row = resolveInstall(e, pendingId("org-acme"));
    expect(row?.kind === "install" && row.install.install_id).toBe("i-acme");
    expect(resolveInstall(e, pendingId("org-nowhere"))).toBeNull();
  });
});

describe("catalogSummary", () => {
  it("counts attention over installs, not apps", () => {
    const summary = catalogSummary([
      entry({ is_default: true, installs: [install("a", "failed"), install("b", "needs_store")] }),
      entry({
        app_id: "d",
        installs: [install("c", "ready")],
        not_installed: [{ org_id: "o", org_slug: "o", reason: "pending" }]
      })
    ]);
    expect(summary).toEqual({
      apps: 2,
      defaults: 1,
      installs: 3,
      failed: 1,
      needsStore: 1,
      attention: 2,
      notInstalled: 1
    });
  });
});

describe("catalogHref and catalogPath", () => {
  it("carries the filter and drops an install without an app", () => {
    expect(catalogHref(null, null, "")).toBe("/admin/catalog");
    expect(catalogHref("app-people", "i-acme", "ac")).toBe(
      "/admin/catalog?q=ac&app=app-people&install=i-acme"
    );
    expect(catalogHref(null, "i-acme", "")).toBe("/admin/catalog");
  });

  it("links every segment but the last, naming the org for either kind of row", () => {
    const e = entry({
      installs: [install("acme", "ready")],
      not_installed: [{ org_id: "org-g", org_slug: "globex", reason: "pending" }]
    });
    expect(catalogPath(null, null, "")).toEqual([{ label: "All apps" }]);
    expect(catalogPath(e, resolveInstall(e, "i-acme"), "")).toEqual([
      { label: "All apps", to: "/admin/catalog" },
      { label: "People", to: "/admin/catalog?app=app-people" },
      { label: "acme" }
    ]);
    expect(catalogPath(e, resolveInstall(e, pendingId("org-g")), "").at(-1)).toEqual({
      label: "globex"
    });
  });
});
