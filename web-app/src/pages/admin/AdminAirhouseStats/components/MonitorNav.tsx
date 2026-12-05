import { Link } from "react-router-dom";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "../../components/adminTone";
import type { NavCount } from "../monitorModel";
import { MONITOR_PAGES, type MonitorPageId } from "../monitorPages";

/**
 * The console's own sidebar, in the shape of the custom-app console's: one entry per
 * page, a column beside the page from `lg` up and a row that scrolls sideways above it
 * below that. A count appears beside a page only when findings point at it, so a
 * quiet fleet's nav is just names.
 */
export const MonitorNav = ({
  page,
  counts
}: {
  page: MonitorPageId;
  counts: Partial<Record<MonitorPageId, NavCount>>;
}) => (
  <nav
    aria-label='Airhouse monitoring'
    data-testid='admin-airhouse-monitor-nav'
    className='max-lg:-mx-1 max-lg:overflow-x-auto lg:sticky lg:top-0 lg:w-44 lg:shrink-0 lg:self-start'
  >
    <ul className='flex gap-0.5 max-lg:w-max max-lg:px-1 lg:flex-col'>
      {MONITOR_PAGES.map((p) => {
        const Icon = p.icon;
        const active = p.id === page;
        const count = counts[p.id];
        return (
          <li key={p.id}>
            <Link
              to={p.to}
              aria-current={active ? "page" : undefined}
              data-testid={`admin-airhouse-monitor-nav-${p.id}`}
              className={cn(
                "flex h-8 items-center gap-2 px-2 text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
                active
                  ? "bg-muted font-medium text-foreground"
                  : "text-muted-foreground hover:bg-muted/50 hover:text-foreground"
              )}
            >
              <Icon className='size-3.5 shrink-0' />
              <span className='whitespace-nowrap'>{p.label}</span>
              {count ? (
                <span
                  data-testid={`admin-airhouse-monitor-nav-${p.id}-count`}
                  className={cn(
                    "ml-auto px-1 py-px font-medium text-xs tabular-nums max-lg:ml-1",
                    ADMIN_TONE[count.tone].bg,
                    ADMIN_TONE[count.tone].text
                  )}
                >
                  {count.count}
                </span>
              ) : null}
            </Link>
          </li>
        );
      })}
    </ul>
  </nav>
);
