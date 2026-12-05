import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { tenantCount } from "../../tenantsModel";

/** The filter box and the count. The filter is the URL's `?q=`. */
export const TenantsControls = ({
  q,
  onQuery,
  shown,
  total
}: {
  q: string;
  onQuery: (value: string) => void;
  shown: number;
  total: number;
}) => (
  <div className='flex flex-wrap items-center justify-between gap-2'>
    <label className='relative block w-full max-w-xs'>
      <span className='sr-only'>Filter tenants</span>
      <MagnifyingGlassIcon
        className='-translate-y-1/2 pointer-events-none absolute top-1/2 left-2 size-3 text-subtle-foreground'
        aria-hidden
      />
      <input
        type='search'
        value={q}
        onChange={(event) => onQuery(event.target.value)}
        placeholder='Filter by workspace, org or id'
        data-testid='admin-airhouse-monitor-tenants-filter'
        className='h-8 w-full border border-border-subtle bg-background pr-2 pl-7 text-xs placeholder:text-subtle-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
      />
    </label>
    <span
      className='text-muted-foreground text-xs tabular-nums'
      data-testid='admin-airhouse-monitor-tenants-count'
    >
      {tenantCount(shown, total)}
    </span>
  </div>
);
