import { describe, expect, it } from "vitest";
import type { CatalogEntry, CatalogInstallRow } from "@/services/api/catalog";
import {
  APP_ROW,
  catalogHref,
  catalogPath,
  catalogSummary,
  INSTALLED_GROUP,
  installsInOrder,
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
