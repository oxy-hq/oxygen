// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { hasNextLink, parseLinkHeader, readAdminPage, toApiPath, totalCount } from "./adminList";

describe("parseLinkHeader", () => {
  it("reads every rel", () => {
    expect(
      parseLinkHeader('</api/admin/audit?offset=100>; rel="next", </api/admin/audit>; rel="first"')
    ).toEqual({ next: "/api/admin/audit?offset=100", first: "/api/admin/audit" });
  });

  it("keeps an encoded comma inside the URL", () => {
    expect(parseLinkHeader('</api/admin/users?search=a%2Cb&page=1>; rel="next"').next).toBe(
      "/api/admin/users?search=a%2Cb&page=1"
    );
  });

  it("answers nothing for a missing or malformed header", () => {
    expect(parseLinkHeader(undefined)).toEqual({});
    expect(parseLinkHeader("garbage")).toEqual({});
  });

  it("tells a last page from one with more", () => {
    expect(hasNextLink('</api/admin/audit>; rel="first"')).toBe(false);
    expect(
      hasNextLink('</api/admin/audit?offset=1>; rel="next", </api/admin/audit>; rel="first"')
    ).toBe(true);
  });
});

describe("totalCount", () => {
  it("is null when the server does not count", () => {
    expect(totalCount({})).toBeNull();
    expect(totalCount({ "x-total-count": "" })).toBeNull();
    expect(totalCount({ "x-total-count": "abc" })).toBeNull();
    expect(totalCount(undefined)).toBeNull();
  });

  it("reads zero as zero", () => {
    expect(totalCount({ "x-total-count": "0" })).toBe(0);
    expect(totalCount({ "x-total-count": "312" })).toBe(312);
  });
});

describe("toApiPath", () => {
  it("drops the client's /api prefix once, keeping the query", () => {
    expect(toApiPath("/api/admin/orgs-meta?page=2&search=acme")).toBe(
      "/admin/orgs-meta?page=2&search=acme"
    );
  });

  it("leaves a path that is not under /api alone", () => {
    expect(toApiPath("/other/thing?x=1")).toBe("/other/thing?x=1");
  });
});

describe("readAdminPage", () => {
  it("has no next page on the last one", () => {
    const page = readAdminPage([1, 2], { link: '</api/admin/x>; rel="first"' });
    expect(page).toEqual({ items: [1, 2], next: null, total: null });
  });
});
