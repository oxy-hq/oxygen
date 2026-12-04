import { Button } from "@/components/ui/shadcn/button";
import { countOf, formatCount } from "../utils";

/** The part of `useAdminList` this control reads. */
export interface AdminLoadMoreList {
  items: readonly unknown[];
  total: number | null;
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  fetchNextPage: () => unknown;
}

/**
 * The foot of a paged staff list: how many rows are shown and, when the server's
 * `Link` offers more, a button for the next page. A list that stopped at its first
 * page used to look complete (`/admin/workspaces` showed 50 and said nothing).
 */
export function AdminLoadMore({
  list,
  noun
}: {
  list: AdminLoadMoreList /** Singular: "workspace". */;
  noun: string;
}) {
  const shown = list.items.length;
  if (!list.hasNextPage && (list.total === null || list.total <= shown)) return null;
  return (
    <div
      className='flex items-center justify-between gap-3 border-t px-4 py-2 text-muted-foreground text-xs'
      data-testid='admin-load-more'
    >
      <span data-testid='admin-load-more-count'>
        {list.total === null
          ? `Showing ${countOf(shown, noun)}`
          : `Showing ${formatCount(shown)} of ${countOf(list.total, noun)}`}
      </span>
      {list.hasNextPage && (
        <Button
          size='sm'
          variant='outline'
          disabled={list.isFetchingNextPage}
          onClick={() => list.fetchNextPage()}
          data-testid='admin-load-more-button'
        >
          {list.isFetchingNextPage ? "Loading…" : "Load more"}
        </Button>
      )}
    </div>
  );
}
