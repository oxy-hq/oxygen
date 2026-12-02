import { useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { DATABASE_ROW } from "./oltpBrowserModel";

/** What the URL says is selected: `?org=`, `?schema=` and the filter `?q=`. */
export interface OltpSelection {
  org: string | null;
  schema: string | null;
  query: string;
  selectOrg: (orgId: string | null, how: SelectHow) => void;
  selectSchema: (schema: string, how: SelectHow) => void;
  setQuery: (query: string) => void;
}

/**
 * The browser's selection, held in the URL so a tenant or a schema is a link someone can
 * paste into a thread.
 *
 * **Clicks push history, keys replace it** — the custom-app browser's rule. Walking down
 * forty orgs with ↓ must not leave forty entries for Back to step through; a click is a
 * deliberate move and Back should undo it.
 *
 * Choosing an org clears the schema: `app_bookings` under one tenant names nothing under
 * the next, so carrying it over would open a "no such schema" pane on every move.
 */
export function useOltpSelection(): OltpSelection {
  const [params, setParams] = useSearchParams();
  const org = params.get("org");
  const schema = org ? params.get("schema") : null;
  const query = params.get("q") ?? "";

  const write = (mutate: (next: URLSearchParams) => void, replace: boolean) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next, { replace });
  };

  return {
    org,
    schema,
    query,
    selectOrg: (orgId, how) =>
      write((next) => {
        next.delete("schema");
        if (orgId) next.set("org", orgId);
        else next.delete("org");
      }, how === "key"),
    selectSchema: (name, how) =>
      write((next) => {
        if (name === DATABASE_ROW) next.delete("schema");
        else next.set("schema", name);
      }, how === "key"),
    // Typing replaces: every keystroke in the filter is not a place to go Back to.
    setQuery: (q) =>
      write((next) => {
        if (q) next.set("q", q);
        else next.delete("q");
      }, true)
  };
}
