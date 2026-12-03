import { countOf, formatCount } from "@/pages/admin/utils";

/**
 * **A ranking says what it ranked.** Worst-first over the apps loaded so far is not
 * worst-first over the scope, so past one page the table says how much it has and offers
 * the rest. The deployment-wide "does anything need me" is answered above it, by the
 * fleet-health strip, which the server counts whole.
 */
/** How many apps a scope holds on the server, and how to load the next page of them. */
export interface FleetPaging {
  total: number | undefined;
  /** Absent once every page has arrived. */
  onLoadMore: (() => void) | undefined;
  loadingMore: boolean;
}

export const FleetPartial = ({
  loaded,
  total,
  onLoadMore,
  loadingMore
}: FleetPaging & { loaded: number }) => {
  if (total === undefined || total <= loaded) return null;
  return (
    <p
      className='flex items-center gap-2 border-t px-4 py-1.5 text-muted-foreground text-xs'
      data-testid='admin-apps-fleet-partial'
    >
      <span className='tabular-nums'>
        Ranked among {formatCount(loaded)} of {countOf(total, "app")}
      </span>
      {onLoadMore && (
        <button
          type='button'
          className='underline-offset-2 hover:text-foreground hover:underline disabled:opacity-50'
          onClick={onLoadMore}
          disabled={loadingMore}
          data-testid='admin-apps-fleet-load-more'
        >
          {loadingMore ? "Loading…" : "Load more"}
        </button>
      )}
    </p>
  );
};
