import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import ROUTES from "@/libs/utils/routes";
import { CatalogService } from "@/services/api/catalog";
import queryKeys from "../queryKey";
import { adminAppOrgsOptions, adminAppPagesOptions } from "./useCustomApps";
import { fleetHealthOptions } from "./useFleetHealth";

/**
 * What a rail entry starts loading when the pointer or focus reaches it: the page's code
 * chunk and the reads it paints from, so a click lands on a page that is already on its
 * way rather than one that starts from nothing.
 *
 * Each read goes through the page's own query options, so a prefetch fills exactly the
 * cache entry the page then reads. Those options keep `staleTime` 0 (the page refetches
 * on mount, as it should), so the prefetch brings its own window: without it every pass
 * of the pointer over the entry would re-send the registry's heaviest read, and on
 * `/admin/apps` itself reload every page already scrolled in. The chunk imports are the same specifiers `App.tsx` lazy-loads, so they resolve to the same
 * chunk.
 */
/** How long a read stays good enough that hovering again sends nothing. */
export const PREFETCH_FRESH_MS = 30_000;

const PREFETCH: Partial<
  Record<string, (qc: ReturnType<typeof useQueryClient>) => Promise<unknown>[]>
> = {
  [ROUTES.ADMIN.CUSTOMER_APPS]: (qc) => [
    import("@/pages/admin/AdminCustomApps"),
    qc.prefetchQuery({ ...adminAppOrgsOptions(), staleTime: PREFETCH_FRESH_MS }),
    qc.prefetchInfiniteQuery({ ...adminAppPagesOptions({}), staleTime: PREFETCH_FRESH_MS }),
    qc.prefetchQuery(fleetHealthOptions(false))
  ],
  [ROUTES.ADMIN.CATALOG]: (qc) => [
    import("@/pages/admin/AdminCatalog"),
    qc.prefetchQuery({
      queryKey: queryKeys.catalog.list(),
      queryFn: CatalogService.list,
      staleTime: PREFETCH_FRESH_MS
    })
  ]
};

/** `onIntent` for a rail entry, or `undefined` for a route with nothing to warm. */
export function usePrefetchAdminRoute(): (to: string) => (() => void) | undefined {
  const qc = useQueryClient();
  return useCallback(
    (to: string) => {
      const start = PREFETCH[to];
      if (!start) return undefined;
      return () => {
        // A prefetch is a hint: a failure is the page's to report when it loads, so it
        // is logged here and not toasted.
        for (const p of start(qc)) {
          p.catch((err: unknown) => console.error("admin prefetch failed", to, err));
        }
      };
    },
    [qc]
  );
}
