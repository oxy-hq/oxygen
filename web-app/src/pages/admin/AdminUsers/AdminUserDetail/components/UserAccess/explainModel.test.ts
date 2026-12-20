import { describe, expect, it } from "vitest";
import type { CatalogAction, ExplainResult, UserAccess } from "@/types/accessControl";
import {
  buildExplainRequest,
  defaultTargetId,
  explainBlocker,
  explainView,
  targetKindOf,
  targetOptions
} from "./explainModel";

const actions: CatalogAction[] = [
  { id: "manage_platform_grants", target: "platform" },
  { id: "org_delete", target: "org" },
  { id: "workspace_read", target: "workspace" },
  { id: "app_open", target: "app" },
  { id: "thread_view", target: "other" }
];

const access = {
  user: { id: "u1", email: "a@x.io", name: "A", status: "active" },
  orgs: [
    {
      org_id: "o1",
      org_name: "Acme",
      role: "admin",
      workspaces: [{ id: "w1", name: "Main", role: "admin", source: "org" }],
      apps: [{ app_id: "a1", name: "Store Ops", slug: "store-ops", visibility: "org", role: null }]
    },
    { org_id: "o2", org_name: "Beta", role: "member" }
  ]
} as UserAccess;

describe("targetKindOf", () => {
  it("reads the kind from the catalog, and null for an action it does not list", () => {
    expect(targetKindOf(actions, "org_delete")).toBe("org");
    expect(targetKindOf(actions, "nope")).toBeNull();
    expect(targetKindOf(undefined, "org_delete")).toBeNull();
  });
});

describe("targetOptions", () => {
  it("offers the person's orgs, and their workspaces and apps named by org", () => {
    expect(targetOptions("org", access)).toEqual([
      { value: "o1", label: "Acme" },
      { value: "o2", label: "Beta" }
    ]);
    expect(targetOptions("workspace", access)).toEqual([{ value: "w1", label: "Acme · Main" }]);
    expect(targetOptions("app", access)).toEqual([{ value: "a1", label: "Acme · Store Ops" }]);
    expect(targetOptions("platform", access)).toEqual([]);
  });

  it("copes with an access response that has no orgs", () => {
    expect(targetOptions("org", { user: access.user } as UserAccess)).toEqual([]);
    expect(targetOptions("org", undefined)).toEqual([]);
  });

  it("defaults an org action to their first org and nothing else", () => {
    expect(defaultTargetId("org", access)).toBe("o1");
    expect(defaultTargetId("workspace", access)).toBe("");
  });
});

describe("buildExplainRequest", () => {
  const base = { userId: "u1", action: "x", targetId: " o1 ", environment: "staging" as const };

  it("names no target id for a platform action, and no environment off an app", () => {
    expect(buildExplainRequest({ ...base, kind: "platform" })).toEqual({
      user_id: "u1",
      action: "x",
      target: { kind: "platform", id: null },
      environment: null
    });
    expect(buildExplainRequest({ ...base, kind: "org" }).environment).toBeNull();
  });

  it("trims a pasted id and sends the environment for an app", () => {
    const body = buildExplainRequest({ ...base, kind: "app" });
    expect(body.target).toEqual({ kind: "app", id: "o1" });
    expect(body.environment).toBe("staging");
  });
});

describe("explainBlocker", () => {
  it("blocks what cannot be asked and lets the rest through", () => {
    expect(explainBlocker("", null, "")).toBe("Pick an action.");
    expect(explainBlocker("thread_view", "other", "")).toBe("Not explainable here");
    expect(explainBlocker("org_delete", "org", "  ")).toBe("Pick or paste a target.");
    expect(explainBlocker("org_delete", "org", "o1")).toBeNull();
    expect(explainBlocker("manage_platform_grants", "platform", "")).toBeNull();
  });
});

describe("explainView", () => {
  const fact = (fact: string) => ({ fact, label: fact });
  const result: ExplainResult = {
    allowed: false,
    action: "org_delete",
    ring: "OrgOwner",
    admits: "Owners of the org.",
    necessary: [],
    sufficient: [fact("org_owner"), fact("global_admin")],
    blocked_by: [fact("not_a_member")],
    holds: [],
    caveats: ["Needs an assume session."]
  };

  it("says Denied, and lists Any one of only while nothing is necessary", () => {
    const view = explainView(result);
    expect(view.verdict).toBe("Denied");
    expect(view.sections.map((s) => s.id)).toEqual(["sufficient", "blocked_by"]);
    const withNecessary = explainView({ ...result, necessary: [fact("signed_in")] });
    expect(withNecessary.sections.map((s) => s.id)).toEqual(["necessary", "blocked_by"]);
  });

  it("leaves out an empty section and treats missing arrays as empty", () => {
    const view = explainView({ allowed: true, action: "a", ring: "R" });
    expect(view.verdict).toBe("Allowed");
    expect(view.sections).toEqual([]);
    expect(view.caveats).toEqual([]);
    expect(view.admits).toBe("");
  });
});
