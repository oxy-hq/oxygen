import { useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";

/** The row that stands for the whole org in the Workspaces tier. */
export const ORG_ROW = "__org__";

/** What the URL says is selected: `?org=`, `?ws=` and the filter `?q=`. */
export interface AirhouseSelection {
  org: string | null;
  workspace: string | null;
  query: string;
  selectOrg: (orgKey: string | null, how: SelectHow) => void;
  selectWorkspace: (workspaceId: string, how: SelectHow) => void;
  setQuery: (query: string) => void;
}

/**
 * The browser's selection, held in the URL so an org or a warehouse is a link someone
 * can paste into a thread.
 *
 * **Clicks push history, keys replace it**, the custom-app browser's rule: walking down
 * forty orgs with ↓ must not leave forty entries for Back to step through.
 *
 * Choosing an org clears the workspace: a workspace belongs to exactly one org, so
 * carrying it over would open a "no such workspace" pane on every move.
 */
export function useAirhouseSelection(): AirhouseSelection {
  const [params, setParams] = useSearchParams();
  const org = params.get("org");
  const workspace = org ? params.get("ws") : null;
  const query = params.get("q") ?? "";

  const write = (mutate: (next: URLSearchParams) => void, replace: boolean) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next, { replace });
  };

  return {
    org,
    workspace,
    query,
    selectOrg: (key, how) =>
      write((next) => {
        next.delete("ws");
        if (key) next.set("org", key);
        else next.delete("org");
      }, how === "key"),
    selectWorkspace: (id, how) =>
      write((next) => {
        if (id === ORG_ROW) next.delete("ws");
        else next.set("ws", id);
      }, how === "key"),
    // Typing replaces: every keystroke in the filter is not a place to go Back to.
    setQuery: (q) =>
      write((next) => {
        if (q) next.set("q", q);
        else next.delete("q");
      }, true)
  };
}
