import { useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  ALL_ITEMS,
  type OrgPageId,
  readTenantSelection,
  type TenantSelection,
  type TenantType
} from "./tenantBrowserModel";

export interface TenantSelectionActions extends TenantSelection {
  selectEntity: (id: string | null, how: SelectHow) => void;
  selectPage: (page: OrgPageId, how: SelectHow) => void;
  selectItem: (item: string, how: SelectHow) => void;
  setType: (type: TenantType) => void;
  setQuery: (query: string) => void;
  setFilter: (filter: string | null) => void;
  setPartner: (partnerId: string | null) => void;
  setView: (view: "list" | "map") => void;
  /** Open an entity of any type, from the map or a partner's client list. */
  focus: (type: TenantType, id: string) => void;
}

/**
 * The browser's selection, held in the URL (`?type=&id=&page=&item=`, the filter `?q=`,
 * the chip `?filter=`, `?partner=`, `?view=map`) so any tenant, page or workspace is a
 * link someone can paste into a thread.
 *
 * **Clicks push history, keys replace it** — the custom-app browser's rule. Walking down
 * forty orgs with ↓ must not leave forty entries for Back to step through.
 *
 * **Choosing an org keeps the page and drops the item.** Moving from Globex's Activity to
 * Initech's Activity is one ↓, which is the point of the shape; but a member or a
 * workspace belongs to one org, so carrying it over would open a "not in this org" pane.
 */
export function useTenantSelection(): TenantSelectionActions {
  const [params, setParams] = useSearchParams();
  const selection = readTenantSelection(params);

  const write = (mutate: (next: URLSearchParams) => void, replace: boolean) => {
    const next = new URLSearchParams(params);
    // `section` is the old org page's deep link: once read, it becomes `page`.
    next.delete("section");
    mutate(next);
    setParams(next, { replace });
  };

  return {
    ...selection,
    selectEntity: (id, how) =>
      write((next) => {
        next.delete("item");
        next.delete("tab");
        if (id) next.set("id", id);
        else {
          next.delete("id");
          next.delete("page");
        }
      }, how === "key"),
    selectPage: (page, how) =>
      write((next) => {
        next.delete("item");
        next.delete("tab");
        if (page === "overview") next.delete("page");
        else next.set("page", page);
      }, how === "key"),
    selectItem: (item, how) =>
      write((next) => {
        // A workspace's own tabs (`?tab=`) belong to that workspace.
        next.delete("tab");
        if (item === ALL_ITEMS) next.delete("item");
        else next.set("item", item);
      }, how === "key"),
    // A different list: nothing selected in the old one means anything in this one.
    setType: (type) =>
      write((next) => {
        for (const key of ["id", "page", "item", "tab", "q", "filter", "partner", "view"])
          next.delete(key);
        next.set("type", type);
      }, false),
    // Typing replaces: every keystroke in the filter is not a place to go Back to.
    setQuery: (query) =>
      write((next) => {
        if (query) next.set("q", query);
        else next.delete("q");
      }, true),
    setFilter: (filter) =>
      write((next) => {
        if (filter) next.set("filter", filter);
        else next.delete("filter");
      }, true),
    setPartner: (partnerId) =>
      write((next) => {
        next.set("type", "orgs");
        if (partnerId) next.set("partner", partnerId);
        else next.delete("partner");
      }, false),
    setView: (view) =>
      write((next) => {
        if (view === "map") next.set("view", "map");
        else next.delete("view");
      }, false),
    focus: (type, id) =>
      write((next) => {
        for (const key of ["page", "item", "tab", "q", "filter", "partner", "view"])
          next.delete(key);
        next.set("type", type);
        next.set("id", id);
      }, false)
  };
}
