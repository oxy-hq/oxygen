import type { InfiniteData, UseInfiniteQueryResult } from "@tanstack/react-query";
import { useCallback, useMemo } from "react";
import type { AdminAppPage } from "@/services/api/customApps";
import type { ScopedApps } from "./components/AppBrowser";

/**
 * One scope's pages as the browser reads them: the apps so far, the server's total, and
 * a `loadMore` that is absent once every page has arrived.
 *
 * `loadMore` asks for one page and no more, on demand — the column calls it as it nears
 * its end, the fleet table from a button. The old registry walked every page in an
 * effect before anything painted; nothing here does.
 */
export function useScopedApps(
  pages: UseInfiniteQueryResult<InfiniteData<AdminAppPage>, unknown>
): ScopedApps {
  const { data, hasNextPage, isFetchingNextPage, fetchNextPage, error } = pages;
  const apps = useMemo(() => data?.pages.flatMap((p) => p.items) ?? [], [data]);
  // Guarded by `!error`: a page that failed is retried by a person (the Retry the page
  // shows), not by a scroll handler firing on every pixel.
  const loadMore = useCallback(() => {
    if (!isFetchingNextPage && !error) void fetchNextPage();
  }, [isFetchingNextPage, error, fetchNextPage]);
  return {
    apps,
    total: data?.pages[0]?.total,
    loadMore: hasNextPage ? loadMore : undefined,
    loadingMore: isFetchingNextPage
  };
}
