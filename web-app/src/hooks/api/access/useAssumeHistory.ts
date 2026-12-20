import { useInfiniteQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { AdminAssumeService } from "@/services/api/adminAssume";
import { accessKeys } from "./accessKeys";

/** The endpoint's page: it takes `limit`/`offset`, newest first. */
export const ASSUME_PAGE = 100;

/** The impersonation log, a page at a time. */
export const useAssumeHistory = () => {
  const query = useInfiniteQuery({
    queryKey: accessKeys.assumeHistory,
    queryFn: ({ pageParam }) =>
      AdminAssumeService.history({ limit: ASSUME_PAGE, offset: pageParam }),
    initialPageParam: 0,
    // A short page is the last one; a full one may be followed by more.
    getNextPageParam: (last, all) =>
      last.length < ASSUME_PAGE ? undefined : all.length * ASSUME_PAGE
  });
  const items = useMemo(() => query.data?.pages.flat() ?? [], [query.data]);
  return { ...query, items, total: null as number | null };
};
