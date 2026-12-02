import { useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { APP_ROW } from "./catalogBrowserModel";

/** What the URL says is selected: `?app=`, `?install=` and the filter `?q=`. */
export interface CatalogSelection {
  app: string | null;
  install: string | null;
  query: string;
  selectApp: (appId: string | null, how: SelectHow) => void;
  selectInstall: (id: string, how: SelectHow) => void;
  setQuery: (query: string) => void;
}

/**
 * The browser's selection, held in the URL so an app or one org's install of it is a
 * link someone can paste into a thread.
 *
 * **Clicks push history, keys replace it**, the custom-app browser's rule. Choosing an
 * app clears the install: an install id belongs to one app, so carrying it over would
 * open a "no such install" pane on every move.
 */
export function useCatalogSelection(): CatalogSelection {
  const [params, setParams] = useSearchParams();
  const app = params.get("app");
  const install = app ? params.get("install") : null;
  const query = params.get("q") ?? "";

  const write = (mutate: (next: URLSearchParams) => void, replace: boolean) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next, { replace });
  };

  return {
    app,
    install,
    query,
    selectApp: (appId, how) =>
      write((next) => {
        next.delete("install");
        if (appId) next.set("app", appId);
        else next.delete("app");
      }, how === "key"),
    selectInstall: (id, how) =>
      write((next) => {
        if (id === APP_ROW) next.delete("install");
        else next.set("install", id);
      }, how === "key"),
    // Typing replaces: every keystroke in the filter is not a place to go Back to.
    setQuery: (q) =>
      write((next) => {
        if (q) next.set("q", q);
        else next.delete("q");
      }, true)
  };
}
