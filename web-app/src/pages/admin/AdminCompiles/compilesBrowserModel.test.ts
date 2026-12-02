import { describe, expect, it } from "vitest";
import type { CompileRow, WorkspaceCompileRow } from "@/services/api/compiles";
import {
  canPromote,
  compilesHref,
  compilesPath,
  compilesSummary,
  cutNote,
  repeatedNames,
  revisionSignal,
  workspaceCount,
  workspaceSignal,
  workspacesInOrder
} from "./compilesBrowserModel";

const ws = (over: Partial<WorkspaceCompileRow> = {}): WorkspaceCompileRow => ({
  workspace_id: "w-1",
  workspace_name: "Demo",
  org_name: "Local",
  workspace_path: null,
  current_revision_id: "r-1",
  current_status: "ready",
  current_git_sha: "abc",
  latest_revision_id: "r-1",
  latest_status: "ready",
  latest_started_at: "2026-12-01T00:00:00Z",
  last_ready_at: "2026-12-01T00:00:00Z",
  revision_count: 18,
  ready_count: 18,
  failed_count: 0,
  current_is_latest_ready: true,
  ...over
});

const rev = (over: Partial<CompileRow> = {}): CompileRow => ({
  revision_id: "r-1",
  workspace_id: "w-1",
  git_sha: "0123456789abcdef0123",
  branch: "main",
  status: "ready",
  kind: "main",
  owner_user_id: null,
  compiler_version: "1",
  schema_version: 1,
  started_at: "2026-12-01T00:00:00Z",
  finished_at: null,
  duration_ms: 10,
  file_count_seen: 1,
  file_count_compiled: 1,
  file_count_failed: 0,
  is_current_for_workspace: false,
  ...over
});

describe("workspaceSignal", () => {
  it("tones only the two states that need a person", () => {
    expect(workspaceSignal(ws({ latest_status: "failed" }))).toEqual({
      kind: "problem",
      problem: { label: "failing", tone: "danger" }
    });
    expect(workspaceSignal(ws({ current_is_latest_ready: false }))).toEqual({
      kind: "problem",
      problem: { label: "behind", tone: "warn" }
    });
  });

  it("says a compile in flight quietly, and a healthy workspace's count faintly", () => {
    expect(workspaceSignal(ws({ latest_status: "compiling" }))).toEqual({
      kind: "quiet",
      text: "compiling"
    });
    expect(workspaceSignal(ws())).toEqual({ kind: "quiet", text: "18" });
  });

  // The state reads the latest run against the last good one, not the served revision's
  // own status: a workspace still serving last week's revision while every compile since
  // failed is failing, however "ready" its current revision is.
  it("calls a workspace failing while it still serves a ready revision", () => {
    const row = ws({ current_status: "ready", latest_status: "failed" });
    expect(workspaceSignal(row)?.kind).toBe("problem");
  });
});

describe("workspacesInOrder", () => {
  it("is alphabetical by name, ignoring case, so type-ahead lands", () => {
    const rows = [
      ws({ workspace_id: "1", workspace_name: "vandelay" }),
      ws({ workspace_id: "2", workspace_name: "Acme" }),
      ws({ workspace_id: "3", workspace_name: "demo", latest_status: "failed" })
    ];
    expect(workspacesInOrder(rows).map((r) => r.workspace_id)).toEqual(["2", "3", "1"]);
  });

  it("breaks a repeated name by org, and leaves its input alone", () => {
    const rows = [
      ws({ workspace_id: "b", workspace_name: "pokehouse-oxy", org_name: "Poke House" }),
      ws({ workspace_id: "a", workspace_name: "pokehouse-oxy", org_name: "Acme" })
    ];
    expect(workspacesInOrder(rows).map((r) => r.workspace_id)).toEqual(["a", "b"]);
    expect(rows[0].workspace_id).toBe("b");
  });

  it("orders a nameless workspace by its id", () => {
    const rows = [
      ws({ workspace_id: "zz", workspace_name: null }),
      ws({ workspace_id: "x", workspace_name: "m" })
    ];
    expect(workspacesInOrder(rows).map((r) => r.workspace_id)).toEqual(["x", "zz"]);
  });
});

describe("repeatedNames", () => {
  it("names only the workspaces whose name another row shares, ignoring case", () => {
    const rows = [
      ws({ workspace_id: "1", workspace_name: "pokehouse-oxy" }),
      ws({ workspace_id: "2", workspace_name: "Pokehouse-Oxy" }),
      ws({ workspace_id: "3", workspace_name: "Demo" })
    ];
    expect([...repeatedNames(rows)]).toEqual(["pokehouse-oxy"]);
  });
});

describe("compilesSummary", () => {
  it("counts failing and behind, and their sum as attention", () => {
    const rows = [
      ws({ latest_status: "failed" }),
      ws({ current_is_latest_ready: false }),
      ws({ latest_status: "compiling" }),
      ws()
    ];
    expect(compilesSummary(rows)).toEqual({
      total: 4,
      failing: 1,
      behind: 1,
      attention: 2,
      truncated: false
    });
  });

  // The server orders failing-first and cuts at the limit, so a full page is not the
  // fleet: the column must not present it as a complete A–Z index.
  it("says when the server cut the list at the limit, and how to reach the rest", () => {
    const full = compilesSummary([ws(), ws(), ws()], 3);
    expect(full.truncated).toBe(true);
    expect(workspaceCount(full)).toBe("3+");
    expect(cutNote(full)).toBe("Showing the first 3, failing first; search to find the others.");

    const short = compilesSummary([ws(), ws()], 3);
    expect(workspaceCount(short)).toBe("2");
    expect(cutNote(short)).toBeNull();
  });
});

describe("revisions", () => {
  it("promotes only a ready main build that is not already served", () => {
    expect(canPromote(rev())).toBe(true);
    expect(canPromote(rev({ is_current_for_workspace: true }))).toBe(false);
    expect(canPromote(rev({ kind: "draft" }))).toBe(false);
    expect(canPromote(rev({ status: "failed" }))).toBe(false);
  });

  it("tones a failed build only, and says which one is served", () => {
    expect(revisionSignal(rev({ status: "failed", is_current_for_workspace: true }))).toEqual({
      kind: "problem",
      problem: { label: "failed", tone: "danger" }
    });
    expect(revisionSignal(rev({ is_current_for_workspace: true }))).toEqual({
      kind: "quiet",
      text: "current"
    });
    expect(revisionSignal(rev({ status: "compiling" }))).toEqual({
      kind: "quiet",
      text: "compiling"
    });
    expect(revisionSignal(rev({ kind: "draft" }))).toEqual({ kind: "quiet", text: "draft" });
    expect(revisionSignal(rev())).toBeNull();
  });
});

describe("compilesHref and compilesPath", () => {
  const loc = { workspace: "w-1", revision: "r-1", query: "demo", status: "failed" };

  it("carries the filters and never a revision without its workspace", () => {
    expect(compilesHref(loc)).toBe("/admin/compiles?q=demo&status=failed&ws=w-1&rev=r-1");
    expect(compilesHref({ ...loc, workspace: null })).toBe("/admin/compiles?q=demo&status=failed");
    expect(compilesHref({ workspace: null, revision: null, query: "", status: "" })).toBe(
      "/admin/compiles"
    );
  });

  it("links every segment but the last", () => {
    const segments = compilesPath(loc, ws(), rev());
    expect(segments.map((s) => s.label)).toEqual(["All workspaces", "Demo", "0123456789ab"]);
    expect(segments.map((s) => s.to)).toEqual([
      "/admin/compiles?q=demo&status=failed",
      "/admin/compiles?q=demo&status=failed&ws=w-1",
      undefined
    ]);
  });

  it("still names a workspace the current list does not hold", () => {
    const segments = compilesPath(
      { ...loc, workspace: "0b1c2d3e-aaaa", revision: null },
      null,
      null
    );
    expect(segments.map((s) => s.label)).toEqual(["All workspaces", "0b1c2d3e"]);
  });
});
