import { useCallback, useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router-dom";
import type { TasksParams } from "@/services/api/internalJobs";
import {
  isFinishedView,
  type SinceId,
  sinceForRequest,
  sinceFromParam,
  statusParamForTab,
  type TabId,
  tabForStatusParam
} from "./tasksModel";

/** Quiet time after the last keystroke before the search reaches the URL and the server. */
const SEARCH_DEBOUNCE_MS = 300;

export interface TaskFilters {
  /** The `status` list the URL holds (`null`: the live view). */
  status: string | null;
  /** The tab that list stands for; `null` for a custom list such as `failed,dead`. */
  tab: TabId | null;
  kind: string | null;
  /** The time window of a finished view (`?since=`); the default when the URL has none. */
  since: SinceId;
  /** True when the statuses are finished ones, so the window applies. */
  showSince: boolean;
  /** What the search box shows (ahead of the URL while typing). */
  queryInput: string;
  /** What the list is filtered by: the URL's `?q=`. */
  query: string;
  /** The server filters for `useTasks`. */
  params: TasksParams;
  setTab: (tab: TabId) => void;
  clearStatus: () => void;
  setKind: (kind: string | null) => void;
  setSince: (since: SinceId) => void;
  setQueryInput: (q: string) => void;
}

/**
 * The tasks console's filters, kept in the URL (`?status=queued&kind=airway&q=acme`) so a
 * filtered view is a link. `?q=` is the param the page's links already carry. The search
 * box writes the URL only after a pause, so each keystroke is not a request.
 */
export function useTaskFilters(): TaskFilters {
  const [params, setParams] = useSearchParams();
  const status = params.get("status") || null;
  const kind = params.get("kind") || null;
  const query = params.get("q") ?? "";
  const sinceParam = params.get("since");
  const [queryInput, setQueryInput] = useState(query);

  const write = useCallback(
    (key: string, value: string | null) =>
      setParams(
        (previous) => {
          const next = new URLSearchParams(previous);
          if (value) next.set(key, value);
          else next.delete(key);
          return next;
        },
        { replace: true }
      ),
    [setParams]
  );

  // A link or the back button changed `?q=`: the box follows it.
  useEffect(() => setQueryInput(query), [query]);

  useEffect(() => {
    if (queryInput.trim() === query.trim()) return;
    const timer = window.setTimeout(
      () => write("q", queryInput.trim() || null),
      SEARCH_DEBOUNCE_MS
    );
    return () => window.clearTimeout(timer);
  }, [queryInput, query, write]);

  const filterParams = useMemo<TasksParams>(
    () => ({
      status: status ?? undefined,
      kind: kind ?? undefined,
      q: query.trim() || undefined,
      since: sinceForRequest(status, sinceParam)
    }),
    [status, kind, query, sinceParam]
  );

  return {
    status,
    tab: tabForStatusParam(status),
    kind,
    since: sinceFromParam(sinceParam),
    showSince: isFinishedView(status),
    queryInput,
    query,
    params: filterParams,
    setTab: (tab) => write("status", statusParamForTab(tab) ?? null),
    clearStatus: () => write("status", null),
    setKind: (next) => write("kind", next),
    setSince: (next) => write("since", sinceFromParam(next) === "24h" ? null : next),
    setQueryInput
  };
}
