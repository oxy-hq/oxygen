import { CaretLeftIcon, CaretRightIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { pageRange } from "../auditQuery";

/**
 * Newer / Older through the log. An audit log only grows and a COUNT over it would be the
 * slowest query on the page, so there is no "of N": the server's `rel="next"` says whether an
 * older page exists, and the range says where this one sits.
 */
export function AuditPager({
  page,
  shown,
  hasMore,
  onPage
}: {
  page: number;
  shown: number;
  hasMore: boolean;
  onPage: (page: number) => void;
}) {
  if (page === 1 && !hasMore) return null;
  return (
    <nav
      className='flex items-center justify-between gap-3 text-muted-foreground text-xs'
      aria-label='Audit log pages'
      data-testid='admin-audit-pager'
    >
      <span className='tabular-nums' data-testid='admin-audit-pager-range'>
        Events {pageRange(page, shown)}, newest first
      </span>
      <span className='flex items-center gap-1'>
        <Button
          variant='ghost'
          size='sm'
          className='h-7 gap-1 px-2 text-xs'
          disabled={page <= 1}
          onClick={() => onPage(page - 1)}
          data-testid='admin-audit-pager-newer'
        >
          <CaretLeftIcon className='size-3' />
          Newer
        </Button>
        <Button
          variant='ghost'
          size='sm'
          className='h-7 gap-1 px-2 text-xs'
          disabled={!hasMore}
          onClick={() => onPage(page + 1)}
          data-testid='admin-audit-pager-older'
        >
          Older
          <CaretRightIcon className='size-3' />
        </Button>
      </span>
    </nav>
  );
}
