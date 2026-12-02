import { describe, expect, it } from "vitest";
import {
  readTenantSelection,
  tenantHref,
  USER_FILTERS,
  USERS_PAGE_SIZE,
  usersListQuery,
  usersPageLabel
} from "./tenantBrowserModel";

describe("usersListQuery", () => {
  it("asks for one page, counted from 0 on the wire", () => {
    expect(usersListQuery({ query: "", filter: null }, 1)).toEqual({
      search: undefined,
      role: undefined,
      filter: undefined,
      page: 0,
      page_size: USERS_PAGE_SIZE
    });
    expect(usersListQuery({ query: "", filter: null }, 3).page).toBe(2);
    expect(usersListQuery({ query: "", filter: null }, 0).page).toBe(0);
  });

  it("sends a role chip as ?role= and no-org as ?filter=", () => {
    expect(usersListQuery({ query: "", filter: "global_admin" }, 1)).toMatchObject({
      role: "global_admin",
      filter: undefined
    });
    expect(usersListQuery({ query: "", filter: "no-org" }, 1)).toMatchObject({
      role: undefined,
      filter: "no-org"
    });
  });

  it("drops a filter it does not know rather than sending it", () => {
    expect(usersListQuery({ query: " ada ", filter: "org-less" }, 1)).toMatchObject({
      search: "ada",
      role: undefined,
      filter: undefined
    });
  });
});

describe("the no-org link Home's finding uses", () => {
  it("is ?type=users&filter=no-org, and the browser reads it back as the chip", () => {
    const href = tenantHref({ type: "users", filter: "no-org" });
    expect(href).toBe("/admin/tenants?type=users&filter=no-org");
    const selection = readTenantSelection(new URLSearchParams(href.split("?")[1]));
    expect(selection.filter).toBe("no-org");
    expect(USER_FILTERS.map((f) => f.id)).toContain("no-org");
    expect(usersListQuery(selection, 1).filter).toBe("no-org");
  });
});

describe("usersPageLabel", () => {
  it("states the range and the total", () => {
    expect(usersPageLabel(1, 50, 1240, true)).toBe("1–50 of 1,240");
    expect(usersPageLabel(25, 40, 1240, false)).toBe("1,201–1,240 of 1,240");
  });

  it("says only what is shown when the server sends no total", () => {
    expect(usersPageLabel(2, 50, null, true)).toBe("51–100 · more");
    expect(usersPageLabel(2, 10, null, false)).toBe("51–60");
  });

  it("says none for an empty page", () => {
    expect(usersPageLabel(1, 0, 0, false)).toBe("none");
  });
});
