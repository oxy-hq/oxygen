import { useEffect, useRef, useState } from "react";
import { useNavigate, useParams, useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { DEFAULT_WINDOW, isWindow, type WindowDays } from "./components/WindowPicker";
import { type ObsPageId, obsHref, pageFrom } from "./observabilityBrowserModel";

/** How long a keyboard move waits before it commits — the custom-app browser's figure. */
const COMMIT_MS = 180;

export interface ObservabilitySelection {
  /** The org the route names; `null` is the fleet. */
  orgId: string | null;
  /** The org tier's highlight, which runs ahead of the URL while the keyboard moves. */
  highlightedOrgId: string | null;
  /** `null` when the URL names a page the console does not have. */
  page: ObsPageId | null;
  days: WindowDays;
  query: string;
  selectOrg: (orgId: string | null, how: SelectHow) => void;
  selectPage: (page: ObsPageId, how: SelectHow) => void;
  setQuery: (query: string) => void;
  setDays: (days: WindowDays) => void;
}

/**
 * The browser's selection, all of it in the URL: the org and page in the path
 * (`/admin/observability/orgs/:orgId/:consolePage`), the window and filter in `?days=`
 * and `?q=`, so a link pasted into a thread opens what its sender was looking at.
 *
 * **Clicks push history, keys replace it**, the custom-app browser's rule: walking down a
 * hundred orgs with ↓ must not leave a hundred entries for Back to step through.
 *
 * **Arrowing through orgs is debounced; the highlight is not.** Each committed org mounts
 * its page and runs that page's reads, so a keyboard move paints at once and commits when
 * the keys stop. A click commits at once.
 *
 * **Selecting an org keeps the page you are on**, which is the trip this browser exists to
 * shorten: walking the orgs with Apps open walks every org's Apps.
 *
 * Changing the window or the filter replaces: adjusting the view is not navigating.
 */
export function useObservabilitySelection(): ObservabilitySelection {
  const navigate = useNavigate();
  const { orgId = null, consolePage } = useParams<{ orgId?: string; consolePage?: string }>();
  const [params, setParams] = useSearchParams();

  const parsed = Number(params.get("days"));
  const days: WindowDays = isWindow(parsed) ? parsed : DEFAULT_WINDOW;
  // A retired `?view=scale` from the old toggle is ignored, not an error.
  const query = params.get("q") ?? "";
  const page = orgId ? pageFrom(consolePage) : null;
  const view = { days, query };

  const [pending, setPending] = useState<string | null>(null);
  // `navigate` returns a promise in React Router 7; nothing here waits on it.
  const goTo = (next: string | null, how: SelectHow): void => {
    void navigate(obsHref(next, page, view), { replace: how === "key" });
  };

  // The ref keeps `pending` the only dependency: re-running on `page` or the window would
  // restart the timer mid-scan, which is the one thing it must not do.
  const goToRef = useRef(goTo);
  goToRef.current = goTo;
  useEffect(() => {
    if (pending === null) return;
    const timer = setTimeout(() => {
      goToRef.current(pending, "key");
      setPending(null);
    }, COMMIT_MS);
    return () => clearTimeout(timer);
  }, [pending]);

  const write = (mutate: (next: URLSearchParams) => void) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next, { replace: true });
  };

  return {
    orgId,
    highlightedOrgId: pending ?? orgId,
    page,
    days,
    query,
    selectOrg: (next, how) => {
      // The fleet is a parent: going up is never debounced, there is nothing to mount.
      if (how === "key" && next !== null) {
        setPending(next);
        return;
      }
      setPending(null);
      goTo(next, how);
    },
    selectPage: (next, how) => {
      if (!orgId) return;
      void navigate(obsHref(orgId, next, view), { replace: how === "key" });
    },
    setQuery: (q) =>
      write((next) => {
        if (q) next.set("q", q);
        else next.delete("q");
      }),
    setDays: (d) => write((next) => next.set("days", String(d)))
  };
}
