import type { ReactNode } from "react";
import { Link } from "react-router-dom";

export interface RailFallbackItem {
  id: string;
  href: string;
  label: ReactNode;
  /** One quiet or toned word at the end of the row, as the column row would end. */
  trailing?: ReactNode;
}

/**
 * What a hidden column held, as plain links in the pane — **below `lg` only**.
 *
 * A column browser hides its rail below `lg` so the pane keeps its room. On a page that
 * is the browser (`/admin/apps`, OLTP) the path bar and the pane's own links cover that.
 * But where the pane has nothing that reaches the next tier (a cause's jobs, a workspace's
 * revisions), hiding the column hides the tier, so the pane draws it here. On wide screens
 * this list is not drawn: the column beside the pane already shows it.
 */
export const RailFallbackList = ({
  title,
  items,
  empty,
  testId
}: {
  title: string;
  items: readonly RailFallbackItem[];
  empty: string;
  testId: string;
}) => (
  <nav className='space-y-1.5 lg:hidden' aria-label={title} data-testid={testId}>
    <h3 className='font-semibold text-md'>{title}</h3>
    {items.length === 0 ? (
      <p className='text-muted-foreground text-xs'>{empty}</p>
    ) : (
      <ul className='border-t text-xs'>
        {items.map((item) => (
          <li key={item.id} className='border-b'>
            <Link
              to={item.href}
              className='flex h-8 items-center gap-2 px-1 hover:bg-accent'
              data-testid={`${testId}-${item.id}`}
            >
              <span className='min-w-0 flex-1 truncate'>{item.label}</span>
              {item.trailing}
            </Link>
          </li>
        ))}
      </ul>
    )}
  </nav>
);
