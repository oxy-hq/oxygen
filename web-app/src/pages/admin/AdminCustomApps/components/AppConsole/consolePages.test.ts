import { describe, expect, it } from "vitest";
import { CONSOLE_PAGES, consolePageFrom, consolePagePath, consolePagesFor } from "./consolePages";

const app = { org_slug: "acme", slug: "store-ops" };

describe("consolePageFrom", () => {
  it("reads the bare app route as the overview", () => {
    expect(consolePageFrom(undefined)).toBe("overview");
    expect(consolePageFrom("")).toBe("overview");
  });

  it("reads each page's own segment as that page", () => {
    for (const page of CONSOLE_PAGES) {
      expect(consolePageFrom(page.segment || undefined)).toBe(page.id);
    }
  });

  it("lists Sessions right after Activity, and Feedback right after Sessions", () => {
    const ids = CONSOLE_PAGES.map((p) => p.id);
    expect(ids.indexOf("sessions")).toBe(ids.indexOf("activity") + 1);
    expect(ids.indexOf("feedback")).toBe(ids.indexOf("sessions") + 1);
    expect(consolePageFrom("feedback")).toBe("feedback");
    expect(consolePageFrom("sessions")).toBe("sessions");
    expect(consolePagePath(app, "sessions", "?env=staging")).toBe(
      "/admin/apps/acme/store-ops/sessions?env=staging"
    );
  });

  it("names no page for a segment none has, rather than falling back to the overview", () => {
    expect(consolePageFrom("logs")).toBeNull();
    expect(consolePageFrom("overview")).toBeNull();
  });
});

describe("consolePagesFor", () => {
  it("lists Mail only for an app that takes mail", () => {
    const ids = (takesMail: boolean) => consolePagesFor({ takesMail }).map((p) => p.id);
    expect(ids(true)).toEqual(CONSOLE_PAGES.map((p) => p.id));
    expect(ids(false)).toEqual(CONSOLE_PAGES.map((p) => p.id).filter((id) => id !== "mail"));
    expect(consolePagePath(app, "mail", "?env=staging")).toBe(
      "/admin/apps/acme/store-ops/mail?env=staging"
    );
  });
});

describe("consolePagePath", () => {
  it("puts the overview on the bare app route", () => {
    expect(consolePagePath(app, "overview")).toBe("/admin/apps/acme/store-ops");
  });

  it("puts every other page one segment under the app", () => {
    expect(consolePagePath(app, "events")).toBe("/admin/apps/acme/store-ops/events");
  });

  it("keeps the environment switch across pages", () => {
    expect(consolePagePath(app, "functions", "?env=staging")).toBe(
      "/admin/apps/acme/store-ops/functions?env=staging"
    );
  });

  it("drops one page's selection when moving to another", () => {
    expect(consolePagePath(app, "events", "?env=staging&fn=checkout&section=x")).toBe(
      "/admin/apps/acme/store-ops/events?env=staging"
    );
  });

  it("opens Sessions on one recording, keeping the environment", () => {
    expect(consolePagePath(app, "sessions", "?env=staging&tab=live", { recording: "r-1" })).toBe(
      "/admin/apps/acme/store-ops/sessions?env=staging&recording=r-1"
    );
  });

  it("adds a selection the link opens the page on", () => {
    expect(consolePagePath(app, "functions", "?env=dev-ana", { fn: "checkout" })).toBe(
      "/admin/apps/acme/store-ops/functions?env=dev-ana&fn=checkout"
    );
  });

  it("encodes the slugs it builds the path from", () => {
    expect(consolePagePath({ org_slug: "a b", slug: "c/d" }, "data")).toBe(
      "/admin/apps/a%20b/c%2Fd/data"
    );
  });

  it("gives every page a distinct address", () => {
    const paths = CONSOLE_PAGES.map((p) => consolePagePath(app, p.id));
    expect(new Set(paths).size).toBe(CONSOLE_PAGES.length);
  });
});
