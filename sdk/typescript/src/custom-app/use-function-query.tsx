// `useFunctionQuery`: declarative reads of a `readOnly` Oxy Function.
//
// ```tsx
// const orders = useFunctionQuery<Order[]>("orders", { status: "open" });
// if (orders.isLoading) return <Skeleton />;
// ```
//
// Shared by key (function name + the input's canonical JSON), stale-while-
// revalidate, and kept current by the platform's invalidation stream. See
// `function-query.ts` for the store and `function-events.ts` for the stream.
// Nothing is kept on the device: results live in memory for the page's life.

import * as React from "react";
import { retainFunctionEvents } from "./function-events";
import {
  getFunctionQuery,
  getSnapshot,
  mountFunctionQuery,
  type QuerySnapshot,
  revalidateFunctionQuery,
  subscribeFunctionQuery
} from "./function-query";
import { readInjectedAppConfig } from "./inject";
import { useOxyApp } from "./react";
import { FN_EVENTS_PATH } from "./read-plane-wire";

export interface UseFunctionQueryResult<D> {
  /** The latest successful result, or undefined before the first. Kept while a refresh fails. */
  data: D | undefined;
  /** The last request's error, or null. `data` may still hold the previous result. */
  error: Error | null;
  /** No result yet and none failed. */
  isLoading: boolean;
  /** A request is in flight, the first or a revalidation. */
  isFetching: boolean;
  /** `data` is held but may be out of date; a revalidation is due or running. */
  isStale: boolean;
  /** Ask the platform to run the function again (`?refresh`) and resolve to the new result. */
  refetch(): Promise<D>;
}

export function useFunctionQuery<D, I = unknown>(
  name: string,
  input?: I,
  opts?: { enabled?: boolean }
): UseFunctionQueryResult<D> {
  const enabled = opts?.enabled !== false;
  const { orgSlug, appSlug, fetcher } = useOxyApp();
  const entry = getFunctionQuery(name, input);
  const root =
    orgSlug && appSlug
      ? `${readInjectedAppConfig()?.apiBaseUrl || ""}/customer-apps/${encodeURIComponent(
          orgSlug
        )}/${encodeURIComponent(appSlug)}`
      : null;
  const url = root ? `${root}/fn/${encodeURIComponent(name)}` : null;

  const subscribe = React.useCallback(
    (listener: () => void) => subscribeFunctionQuery(entry, listener),
    [entry]
  );
  const snap: QuerySnapshot = React.useSyncExternalStore(
    subscribe,
    () => getSnapshot(entry),
    () => getSnapshot(entry)
  );

  React.useEffect(() => {
    if (!enabled || !root || !url) return;
    const releaseEvents = retainFunctionEvents(`${root}/${FN_EVENTS_PATH}`);
    const unmount = mountFunctionQuery(entry, { fetcher, url });
    return () => {
      unmount();
      releaseEvents();
    };
  }, [enabled, entry, fetcher, root, url]);

  const refetch = React.useCallback(async (): Promise<D> => {
    if (!url)
      throw new Error("useFunctionQuery.refetch called before the manifest finished loading");
    if (entry.req === null) entry.req = { fetcher, url };
    return (await revalidateFunctionQuery(entry, true)) as D;
  }, [entry, fetcher, url]);

  return {
    data: snap.data as D | undefined,
    error: snap.error,
    isLoading: enabled && !snap.hasData && snap.error === null,
    isFetching: snap.isFetching,
    isStale: snap.isStale,
    refetch
  };
}
