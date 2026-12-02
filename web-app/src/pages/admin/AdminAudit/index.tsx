import { ScrollIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useAuditSearch } from "@/hooks/api/audit";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminPage } from "../components/AdminPage";
import { auditCredential } from "./auditCredential";
import { auditRequest } from "./auditQuery";
import { AuditPager } from "./components/AuditPager";
import AuditTable from "./components/AuditTable";
import { AuditTokenChip } from "./components/AuditTokenChip";
import { AuditWindowControls } from "./components/AuditWindowControls";
import { useAuditTextFilters, useAuditUrl } from "./useAuditUrl";

/**
 * Platform audit log (`/admin/audit`, Oxy staff). Free-text search + action /
 * outcome facets over the append-only `audit_events` stream, newest first.
 *
 * `?token_id=` narrows it to one API token: what was done with it, and its own
 * lifecycle events. It lives in the URL so a row elsewhere can link straight to
 * a token's trail, and a row here sets it from its detail.
 *
 * System actors are hidden unless `?system=1`, `?since=`/`?until=` bound the days, and
 * `?page=` pages back through the rest (`auditQuery.ts` holds the rules).
 */
export default function AdminAudit() {
  const { url, tokenId, setTokenId, setParam, clearFilters } = useAuditUrl();
  // A typed filter changes what page 2 means: go back to the newest page.
  const text = useAuditTextFilters(() => url.page > 1 && setParam("page", null));
  const { inputs } = text;

  // The whole query: an audit search that failed and one that legitimately
  // matched nothing must not read the same on a console used for incident
  // triage. `keepPreviousData` on the hook means a filter change keeps the old
  // page on screen rather than flashing the skeleton, exactly as before.
  const events = useAuditSearch(auditRequest(url, { ...text.applied, tokenId }));

  const tokenName = tokenId
    ? events.data?.events
        .map(auditCredential)
        .find((credential) => credential?.id === tokenId && credential.name)?.name
    : undefined;

  const hasFilters = text.any || !!tokenId || !!url.since || !!url.until;

  return (
    <AdminPage
      // Was `max-w-[100rem]`, an arbitrary width off the kit's scale; `full` is
      // the closest role — this is a six-column stream an operator scans wide.
      width='full'
      description='Every privileged action across the platform, newest first.'
      info='Partner grants, member changes, custom-app deploys and every other action that needs staff or partner standing.'
      data-testid='admin-audit'
    >
      <div className='flex flex-wrap items-center gap-2'>
        <Input
          placeholder='Search action, actor, or target…'
          value={inputs.qInput}
          onChange={(e) => inputs.setQInput(e.target.value)}
          className='max-w-xs'
        />
        <Input
          placeholder='Action (e.g. partner.member.added)'
          value={inputs.actionInput}
          onChange={(e) => inputs.setActionInput(e.target.value)}
          className='max-w-xs'
        />
        <Select value={inputs.outcome} onValueChange={inputs.setOutcome}>
          <SelectTrigger className='w-36'>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value='all'>All outcomes</SelectItem>
            <SelectItem value='success'>Success</SelectItem>
            <SelectItem value='failure'>Failure</SelectItem>
          </SelectContent>
        </Select>
        <AuditWindowControls url={url} setParam={setParam} />
        {tokenId && (
          <AuditTokenChip
            tokenId={tokenId}
            tokenName={tokenName ?? undefined}
            onClear={() => setTokenId(null)}
          />
        )}
        {hasFilters && (
          <Button
            variant='ghost'
            size='sm'
            onClick={() => {
              text.clear();
              clearFilters();
            }}
          >
            Clear
          </Button>
        )}
      </div>

      <AdminAsync
        query={events}
        noun='the audit log'
        // One block, matching the table it replaces.
        skeleton={<Skeleton className='h-64 w-full' />}
        isEmpty={(page) => page.events.length === 0 && url.page === 1}
        empty={
          <AdminEmptyState
            icon={ScrollIcon}
            title={
              url.showSystem
                ? "No events match these filters."
                : "No events by a person match these filters. System actors are hidden."
            }
          />
        }
      >
        {(page) => (
          <div className='space-y-2'>
            <AuditTable events={page.events} tokenId={tokenId} onFilterToken={setTokenId} />
            <AuditPager
              page={url.page}
              shown={page.events.length}
              hasMore={page.hasMore}
              onPage={(n) => setParam("page", n > 1 ? String(n) : null)}
            />
          </div>
        )}
      </AdminAsync>
    </AdminPage>
  );
}
