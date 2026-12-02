import { describe, expect, it } from "vitest";
import { plainEvent } from "./auditFixtures";
import {
  AUDIT_PAGE_SIZE,
  auditRequest,
  pageRange,
  parseDay,
  parsePage,
  readAuditUrl,
  scopeLabel
} from "./auditQuery";

const url = (search: string) => readAuditUrl(new URLSearchParams(search));

describe("readAuditUrl", () => {
  it("hides system actors unless ?system=1", () => {
    expect(url("").showSystem).toBe(false);
    expect(url("?system=1").showSystem).toBe(true);
    expect(url("?system=true").showSystem).toBe(false);
  });

  it("reads only real days and whole pages", () => {
    expect(parseDay("2026-11-30")).toBe("2026-11-30");
    expect(parseDay("2026-02-30")).toBeNull();
    expect(parseDay("2026-1-3")).toBeNull();
    expect(parseDay("yesterday")).toBeNull();
    expect(parsePage("3")).toBe(3);
    for (const bad of [null, "0", "-1", "1.5", "two"]) expect(parsePage(bad)).toBe(1);
  });
});

describe("auditRequest", () => {
  it("asks for people only, the first page, by default", () => {
    expect(auditRequest(url(""), {})).toEqual({
      q: undefined,
      action: undefined,
      outcome: undefined,
      token_id: undefined,
      exclude_system: true,
      since: undefined,
      until: undefined,
      limit: AUDIT_PAGE_SIZE,
      offset: 0
    });
  });

  it("drops the system filter when asked to show them", () => {
    expect(auditRequest(url("?system=1"), {}).exclude_system).toBeUndefined();
  });

  it("bounds the window by whole local days, the last one included", () => {
    const req = auditRequest(url("?since=2026-11-01&until=2026-11-03"), {});
    expect(req.since).toBe(new Date(2026, 10, 1).toISOString());
    // Until the 3rd, inclusive: strictly before the 4th's local midnight.
    expect(req.until).toBe(new Date(2026, 10, 4).toISOString());
  });

  it("offsets by whole pages", () => {
    expect(auditRequest(url("?page=3"), {}).offset).toBe(2 * AUDIT_PAGE_SIZE);
  });

  it("carries the typed filters, and leaves empty ones out", () => {
    const req = auditRequest(url(""), { q: "orders", action: "", outcome: "failure" });
    expect(req).toMatchObject({ q: "orders", action: undefined, outcome: "failure" });
  });
});

describe("pageRange", () => {
  it("says which events this page holds", () => {
    expect(pageRange(1, 100)).toBe("1–100");
    expect(pageRange(3, 7)).toBe("201–207");
    expect(pageRange(2, 0)).toBe("none");
  });
});

describe("scopeLabel", () => {
  it("names the org, or the start of its id when its name is gone", () => {
    expect(scopeLabel(plainEvent({ org_name: "Poke House" }))).toBe("Poke House");
    expect(scopeLabel(plainEvent())).toBe("org·111111");
    expect(scopeLabel(plainEvent({ org_id: null, partner_id: "abcdef123" }))).toBe("ptnr·abcdef");
    expect(scopeLabel(plainEvent({ org_id: null }))).toBe("platform");
  });
});
