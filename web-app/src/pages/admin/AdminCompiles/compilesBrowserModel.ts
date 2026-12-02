import ROUTES from "@/libs/utils/routes";
import type { CompileRow, WorkspaceCompileRow } from "@/services/api/compiles";
import type { AdminProblem } from "../components/AdminToneTag";
import { compileState } from "./compileState";

/**
 * The compile browser's derived state, kept pure so the rules are tested rather than
 * screenshotted. Two tiers and a pane: workspaces, then the selected workspace's
 * revisions, then whatever is selected.
 *
 * **No organization tier.** An org has exactly one workspace, so a tier of orgs would be
 * a column of one-row folders: a click per workspace that tells you nothing the
 * workspace row could not. The org rides on the workspace row instead.
 */

/** What a column row ends with: a toned word when something is wrong, else quiet text. */
export type RowSignal =
  | { kind: "problem"; problem: AdminProblem }
  | { kind: "quiet"; text: string }
  | null;

/**
 * A workspace's one trailing signal. Failing and behind are the two states that need a
 * person, so they are the only ones that take a tone; a compile in flight is doing its
 * job, so it is a quiet word; a healthy workspace shows its revision count, faintly.
 */
export function workspaceSignal(row: WorkspaceCompileRow): RowSignal {
  switch (compileState(row)) {
    case "failing":
      return { kind: "problem", problem: { label: "failing", tone: "danger" } };
    case "behind":
      return { kind: "problem", problem: { label: "behind", tone: "warn" } };
    case "compiling":
      return { kind: "quiet", text: "compiling" };
    case "none":
      return { kind: "quiet", text: "none" };
    case "ok":
      return { kind: "quiet", text: String(row.revision_count) };
  }
}

/** The name a workspace row reads as, and what type-ahead matches. */
export function workspaceLabel(row: WorkspaceCompileRow): string {
  return row.workspace_name ?? row.workspace_id;
}

/**
 * The Workspaces tier, alphabetical by name and then by org.
 *
 * **Alphabetical, not worst-first**, the OLTP browser's rule: a column is for finding a
 * name, and type-ahead only works when the order is the one the name implies. "Which is
 * failing" is answered by the toned word on its row, by the count on `All workspaces`,
 * and by the overview's sentence. The org breaks ties because one name can repeat
 * across orgs (`pokehouse-oxy`, four times on dev).
 */
export function workspacesInOrder(rows: readonly WorkspaceCompileRow[]): WorkspaceCompileRow[] {
  const cmp = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" });
  return [...rows].sort(
    (a, b) => cmp(workspaceLabel(a), workspaceLabel(b)) || cmp(a.org_name ?? "", b.org_name ?? "")
  );
}

/**
 * The workspace names that appear more than once in the list, ignoring case. Only those
 * rows show their org: the org exists on the row to tell `pokehouse-oxy` from
 * `pokehouse-oxy`, and printed on every row it pushed every name into truncation.
 */
export function repeatedNames(rows: readonly WorkspaceCompileRow[]): Set<string> {
  const seen = new Set<string>();
  const repeated = new Set<string>();
  for (const row of rows) {
    const key = workspaceLabel(row).toLowerCase();
    if (seen.has(key)) repeated.add(key);
    seen.add(key);
  }
  return repeated;
}

/**
 * How many workspaces the rollup asks for: the server's maximum. The server orders
 * failing first and then by recency before it cuts, so a smaller page dropped the quiet,
 * least recently compiled workspaces from the middle of an alphabetical column that reads
 * as a complete A–Z index.
 */
export const WORKSPACE_LIMIT = 200;

export interface CompilesSummary {
  total: number;
  failing: number;
  behind: number;
  /** Failing plus behind: what the `All workspaces` row's tag counts. */
  attention: number;
  /** The server cut the list at the limit, so there may be more than `total`. */
  truncated: boolean;
}

export function compilesSummary(
  rows: readonly WorkspaceCompileRow[],
  limit = WORKSPACE_LIMIT
): CompilesSummary {
  const failing = rows.filter((r) => compileState(r) === "failing").length;
  const behind = rows.filter((r) => compileState(r) === "behind").length;
  return {
    total: rows.length,
    failing,
    behind,
    attention: failing + behind,
    truncated: rows.length >= limit
  };
}

/** The workspace count as a person should read it: `200+` when the list was cut. */
export function workspaceCount(s: CompilesSummary): string {
  return s.truncated ? `${s.total}+` : String(s.total);
}

/**
 * Said once, beside the summary, when the list was cut: which workspaces it holds and how
 * to reach the rest. `null` when the list is complete.
 */
export function cutNote(s: CompilesSummary): string | null {
  return s.truncated
    ? `Showing the first ${s.total}, failing first; search to find the others.`
    : null;
}

/**
 * Whether a revision can be promoted by hand: a ready main build that the workspace is
 * not already serving. Drafts are custom-app preview builds and are never promoted.
 */
export function canPromote(rev: CompileRow): boolean {
  return rev.status === "ready" && rev.kind === "main" && !rev.is_current_for_workspace;
}

/**
 * A revision's one trailing signal. A failed build is the only one with a tone. Which
 * revision is being served is the next most useful word, then what kind of build it is.
 */
export function revisionSignal(rev: CompileRow): RowSignal {
  if (rev.status === "failed") {
    return { kind: "problem", problem: { label: "failed", tone: "danger" } };
  }
  if (rev.is_current_for_workspace) return { kind: "quiet", text: "current" };
  if (rev.status !== "ready") return { kind: "quiet", text: rev.status };
  if (rev.kind === "draft") return { kind: "quiet", text: "draft" };
  return null;
}

/** A revision row's name: the commit it built, which is what an operator recognises. */
export function revisionLabel(rev: CompileRow): string {
  return rev.git_sha.slice(0, 12);
}

/** The pane's selection: workspace, revision, and the two filters the URL carries. */
export interface CompilesLocation {
  workspace: string | null;
  revision: string | null;
  query: string;
  status: string;
}

/**
 * The URL for a selection. `null` clears a level and a revision never outlives its
 * workspace; the filters are carried, never dropped, so moving between rows keeps them.
 */
export function compilesHref(loc: CompilesLocation): string {
  const params = new URLSearchParams();
  if (loc.query) params.set("q", loc.query);
  if (loc.status) params.set("status", loc.status);
  if (loc.workspace) params.set("ws", loc.workspace);
  if (loc.workspace && loc.revision) params.set("rev", loc.revision);
  const qs = params.toString();
  return qs ? `${ROUTES.ADMIN.COMPILES}?${qs}` : ROUTES.ADMIN.COMPILES;
}

export interface CompilesPathSegment {
  label: string;
  to?: string;
}

/**
 * The path bar: All workspaces › workspace › revision, the last one not a link.
 *
 * The workspace segment reads from the row when the list has it and falls back to the
 * id when it does not: a pasted link to a workspace that the current filter hides must
 * still say where it is.
 */
export function compilesPath(
  loc: CompilesLocation,
  row: WorkspaceCompileRow | null,
  rev: CompileRow | null
): CompilesPathSegment[] {
  const segments: CompilesPathSegment[] = [{ label: "All workspaces" }];
  if (!loc.workspace) return segments;
  segments[0].to = compilesHref({ ...loc, workspace: null, revision: null });
  segments.push({ label: row ? workspaceLabel(row) : loc.workspace.slice(0, 8) });
  if (!loc.revision) return segments;
  segments[1].to = compilesHref({ ...loc, revision: null });
  segments.push({ label: rev ? revisionLabel(rev) : loc.revision.slice(0, 8) });
  return segments;
}
