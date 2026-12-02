import { useLocation, useSearchParams } from "react-router-dom";
import type { SelectHow } from "../AdminCustomApps/components/AppBrowser/useColumnKeys";
import { type CauseLocation, causesHref } from "./failureCauses";

export interface FailureSelection extends CauseLocation {
  /** The URL for a selection, carrying every other param (the console's `?q=`). */
  hrefFor: (loc: CauseLocation) => string;
  params: URLSearchParams;
  pathname: string;
  selectCause: (id: string | null, how: SelectHow) => void;
  selectJob: (id: string | null, how: SelectHow) => void;
}

/**
 * The failure browser's selection, in the URL (`?cause=`, `?job=`) so a cause is a link
 * someone can paste into an incident thread. Clicks push history, keys replace it, the
 * custom-app browser's rule. Choosing a cause clears the job: a job belongs to one cause.
 *
 * Every other param is carried untouched, so the jobs console's `?q=` below the browser
 * keeps its own state, and links into this page with `?q=` still land filtered.
 */
export function useFailureSelection(): FailureSelection {
  const [params, setParams] = useSearchParams();
  const { pathname } = useLocation();
  const cause = params.get("cause");
  const job = cause ? params.get("job") : null;
  const go = (loc: CauseLocation, how: SelectHow) => {
    const next = new URL(causesHref(pathname, params, loc), window.location.origin);
    setParams(next.searchParams, { replace: how === "key" });
  };
  return {
    cause,
    job,
    params,
    pathname,
    hrefFor: (loc) => causesHref(pathname, params, loc),
    selectCause: (id, how) => go({ cause: id, job: null }, how),
    selectJob: (id, how) => go({ cause, job: id }, how)
  };
}
