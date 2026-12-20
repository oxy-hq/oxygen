import { useInfiniteQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { type AdminListPage, fetchAdminPage } from "@/services/api/adminList";

export interface AdminListOptions {
  /** A key from `queryKey.ts`; the params are appended, so a new filter is a new list. */
  queryKey: readonly unknown[];
  /** The list endpoint, relative to the API base (`/admin/workspaces-meta`). */
  path: string;
  /** The filters, sent on the first page; the server carries them into `rel="next"`. */
  params?: object;
  enabled?: boolean;
  /** Poll every this many ms (`false`/absent: never). A poll refetches every loaded page. */
  refetchInterval?: number | false;
}

/**
 * A staff-console list over the one pagination contract (`services/api/adminList.ts`):
 * the first page from `path` and `params`, every later one from the server's
 * `Link: rel="next"`, so no caller builds page numbers or guesses "a full page means
 * more".
 *
 * Returns the query, for `AdminAsync`, plus `items` (every page loaded so far) and
 * `total` (`x-total-count`, `null` when the server does not count). Render
 * `AdminLoadMore` under the rows to fetch the next page.
 */
export function useAdminList<T>({
  queryKey,
  path,
  params,
  enabled = true,
  refetchInterval = false
}: AdminListOptions) {
  const query = useInfiniteQuery({
    enabled,
    refetchInterval,
    queryKey: [...queryKey, params ?? {}],
    queryFn: ({ pageParam }): Promise<AdminListPage<T>> =>
      fetchAdminPage<T>(pageParam ?? { path, params }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next ?? undefined,
    // A changed filter keeps the old rows up until the new ones land.
    placeholderData: (previous) => previous
  });
  const items = useMemo(() => query.data?.pages.flatMap((page) => page.items) ?? [], [query.data]);
  const total = query.data?.pages[0]?.total ?? null;
  return { ...query, items, total };
}

export type AdminList<T> = ReturnType<typeof useAdminList<T>>;
