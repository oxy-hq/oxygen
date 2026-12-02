import type { UseQueryResult } from "@tanstack/react-query";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { Fleet } from "@/services/api/adminObservability";
import { OBS_BROWSER } from "./ObsOrgsColumn";

/**
 * The Organizations tier while the fleet read has not answered: loading, or failed with
 * the server's own message and a Retry.
 *
 * **Its own failure, not the page's.** The fleet joins every tenant's spend with its app
 * traffic from the observability store, so it fails whenever that store is down — while
 * one org's cost, which reads Postgres, still works. A failed column therefore sits beside
 * a working pane instead of blanking the surface, the way the console's reads already kept
 * their own `AdminAsync`s.
 */
export const ObsOrgsColumnState = ({ fleet }: { fleet: UseQueryResult<Fleet> }) => (
  <div
    data-browser-depth={0}
    data-testid={`${OBS_BROWSER}-column-orgs-state`}
    className='flex min-h-0 w-56 shrink-0 flex-col border-r 2xl:w-64'
  >
    <div className='shrink-0 border-b px-2 py-1.5 font-semibold text-muted-foreground text-xs uppercase tracking-eyebrow'>
      Organizations
    </div>
    <AdminAsync
      query={fleet}
      noun='organizations'
      className='m-1 min-h-0 overflow-y-auto'
      skeleton={
        <div className='space-y-1 p-1'>
          {Array.from({ length: 8 }, (_, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: static skeleton placeholders
            <Skeleton key={i} className='h-6 w-full' />
          ))}
        </div>
      }
    >
      {() => null}
    </AdminAsync>
  </div>
);
