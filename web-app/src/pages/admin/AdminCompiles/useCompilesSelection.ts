import { useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";
import type { CompilesLocation } from "./compilesBrowserModel";

export type CompileView = "workspace" | "revisions";

/** What the URL says: `?ws=`, `?rev=`, the filters `?q=` and `?status=`, and `?view=`. */
export interface CompilesSelection extends CompilesLocation {
  view: CompileView;
  selectWorkspace: (id: string | null, how: SelectHow) => void;
  selectRevision: (id: string | null, how: SelectHow) => void;
  setQuery: (query: string) => void;
  setStatus: (status: string) => void;
  setView: (view: CompileView) => void;
}

/**
 * The compile browser's selection, held in the URL so a workspace or a revision is a link
 * someone can paste into a thread.
 *
 * `?q=` keeps the meaning it always had: Internal jobs' "Compile history" and a failing
 * workspace's "failed jobs" links open this page already searched, and they still do.
 *
 * **Clicks push history, keys replace it** — the custom-app browser's rule, so walking
 * down forty workspaces with ↓ does not leave forty entries for Back. Choosing a
 * workspace clears the revision: a revision belongs to one workspace.
 */
export function useCompilesSelection(): CompilesSelection {
  const [params, setParams] = useSearchParams();
  const workspace = params.get("ws");
  const revision = workspace ? params.get("rev") : null;

  const write = (mutate: (next: URLSearchParams) => void, replace: boolean) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next, { replace });
  };
  const put = (next: URLSearchParams, key: string, value: string | null) => {
    if (value) next.set(key, value);
    else next.delete(key);
  };

  return {
    workspace,
    revision,
    query: params.get("q") ?? "",
    status: params.get("status") ?? "",
    view: params.get("view") === "revisions" ? "revisions" : "workspace",
    selectWorkspace: (id, how) =>
      write((next) => {
        next.delete("rev");
        put(next, "ws", id);
      }, how === "key"),
    selectRevision: (id, how) => write((next) => put(next, "rev", id), how === "key"),
    // Typing replaces: every keystroke in the search is not a place to go Back to.
    setQuery: (q) => write((next) => put(next, "q", q), true),
    setStatus: (s) => write((next) => put(next, "status", s), true),
    setView: (v) => write((next) => put(next, "view", v === "revisions" ? v : null), false)
  };
}
