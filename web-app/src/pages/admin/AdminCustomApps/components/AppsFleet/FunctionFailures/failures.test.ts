import { describe, expect, it } from "vitest";
import type { FunctionFailureGroup, FunctionFailureSummary } from "@/types/appPauses";
import {
  emptySentence,
  failureHref,
  failureRange,
  headline,
  headlineParts,
  orderGroups,
  pausedBy,
  visibleGroups
} from "./failures";

const group = (over: Partial<FunctionFailureGroup> = {}): FunctionFailureGroup => ({
  org_id: "o1",
  org_slug: "acme",
  org_name: "Acme",
  app_id: "a1",
  app_slug: "books",
  app_name: "Books",
  function_name: "post-je",
  failures: 5,
  first_failed_at: "2026-12-20T00:00:00Z",
  last_failed_at: "2026-12-20T02:00:00Z",
  kinds: ["timeout"],
  fingerprints: 1,
  sample_error: "boom",
  functions_paused: false,
  function_paused: false,
  ...over
});

const summary = (
  groups: FunctionFailureGroup[],
  over: Partial<FunctionFailureSummary> = {}
): FunctionFailureSummary => ({
  since: "2026-12-19T03:00:00Z",
  until: "2026-12-20T03:00:00Z",
  groups,
  total_failures: groups.reduce((n, g) => n + g.failures, 0),
  truncated: false,
  ...over
});

describe("failureRange", () => {
  it("ends at the anchor and starts a window earlier", () => {
    const anchor = Date.parse("2026-12-20T03:00:00Z");
    expect(failureRange("24h", anchor)).toEqual({
      since: "2026-12-19T03:00:00.000Z",
      until: "2026-12-20T03:00:00.000Z"
    });
    expect(failureRange("7d", anchor).since).toBe("2026-12-13T03:00:00.000Z");
  });
});

describe("orderGroups", () => {
  it("puts the most failures first, then the most recent, then a fixed order", () => {
    const rows = orderGroups([
      group({ function_name: "b", failures: 3, last_failed_at: "2026-12-20T01:00:00Z" }),
      group({ function_name: "a", failures: 3, last_failed_at: "2026-12-20T02:00:00Z" }),
      group({ function_name: "z", failures: 41 }),
      group({ function_name: "d", failures: 3, last_failed_at: "2026-12-20T01:00:00Z" })
    ]);
    expect(rows.map((g) => g.function_name)).toEqual(["z", "a", "b", "d"]);
  });

  it("does not reorder the response it was given", () => {
    const given = [group({ failures: 1 }), group({ failures: 9, function_name: "x" })];
    orderGroups(given);
    expect(given.map((g) => g.failures)).toEqual([1, 9]);
  });
});

describe("narrowing to an org", () => {
  const rows = [
    group({ org_slug: "acme", app_id: "a1", failures: 4 }),
    group({ org_slug: "globex", org_id: "o2", app_id: "a2", failures: 10 })
  ];

  it("keeps only that org's rows, and all of them with no org", () => {
    expect(visibleGroups(summary(rows), "acme").map((g) => g.app_id)).toEqual(["a1"]);
    expect(visibleGroups(summary(rows), null).map((g) => g.app_id)).toEqual(["a2", "a1"]);
  });

  it("takes the server's total when the server did the narrowing, the rows' sum when it did not", () => {
    const s = summary(rows, { total_failures: 99 });
    expect(headline(s, null, false).failures).toBe(99);
    expect(headline(s, "acme", true).failures).toBe(99);
    // The server was not told which org: 99 counts globex too, so it is not acme's number.
    expect(headline(s, "acme", false).failures).toBe(4);
  });
});

describe("the headline", () => {
  it("counts functions and distinct apps from the rows, the failures from the total", () => {
    const s = summary(
      [
        group({ app_id: "a1", function_name: "x", failures: 5 }),
        group({ app_id: "a1", function_name: "y", failures: 2 }),
        group({ app_id: "a2", function_name: "x", failures: 1 })
      ],
      { total_failures: 57 }
    );
    expect(headline(s, null, true)).toEqual({
      failures: 57,
      functions: 3,
      apps: 2,
      atLeast: false
    });
    expect(headlineParts(headline(s, null, true))).toEqual({
      value: "57",
      rest: "failures in 3 functions across 2 apps"
    });
  });

  it("uses the singular, and says 'at least' when the response was cut", () => {
    expect(headlineParts({ failures: 1, functions: 1, apps: 1, atLeast: false }).rest).toBe(
      "failure in 1 function across 1 app"
    );
    expect(headlineParts({ failures: 1200, functions: 200, apps: 40, atLeast: true })).toEqual({
      value: "1,200",
      rest: "failures in at least 200 functions across 40 apps"
    });
  });
});

describe("a row's destination, pause and empty sentence", () => {
  it("opens the app's Functions page on the function", () => {
    expect(failureHref(group({ function_name: "post-je" }))).toBe(
      "/admin/apps/acme/books/functions?fn=post-je"
    );
  });

  it("has no link, and still sorts, when the org could not be read", () => {
    expect(failureHref(group({ org_slug: null }))).toBeNull();
    const rows = orderGroups([
      group({ org_slug: null, app_slug: "b" }),
      group({ org_slug: null, app_slug: "a" })
    ]);
    expect(rows.map((r) => r.app_slug)).toEqual(["a", "b"]);
  });

  it("names which pause holds the function, the app's first", () => {
    expect(pausedBy(group())).toBeNull();
    expect(pausedBy(group({ function_paused: true }))).toBe("function");
    expect(pausedBy(group({ functions_paused: true, function_paused: true }))).toBe("app");
  });

  it("states the window in the empty line", () => {
    expect(emptySentence("24h")).toBe("No function failed in production in the last 24 hours.");
    expect(emptySentence("7d")).toBe("No function failed in production in the last 7 days.");
  });
});
