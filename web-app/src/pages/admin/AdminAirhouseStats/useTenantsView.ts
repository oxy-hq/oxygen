import { useSearchParams } from "react-router-dom";
import { parseSort, type SortKey } from "./tenantsModel";

/** The tenants list's filter and sort, kept in the URL so a view can be shared. */
export function useTenantsView() {
  const [params, setParams] = useSearchParams();
  const q = params.get("q") ?? "";
  const sort = parseSort(params.get("sort"));

  const update = (key: "q" | "sort", value: string | null) => {
    const next = new URLSearchParams(params);
    if (value) next.set(key, value);
    else next.delete(key);
    setParams(next, { replace: true });
  };

  return {
    q,
    sort,
    setQ: (value: string) => update("q", value),
    /** Choosing the sorted column again goes back to the server's order. */
    toggleSort: (key: SortKey) => update("sort", key === sort ? null : key)
  };
}
