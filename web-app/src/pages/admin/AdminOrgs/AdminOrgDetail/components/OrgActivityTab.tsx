import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { segmentOff, segmentOn, segmentRow } from "@/components/ui/reference/tokens";
import { Input } from "@/components/ui/shadcn/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useExplorerRuns, useExplorerThreads } from "@/hooks/api/adminExplorer";
import { cn } from "@/libs/shadcn/utils";
// Reuse the Explorer's row tables + filter vocabulary — same shape, now scoped
// server-side to one org via the `orgId` filter. The "· Org" column reads as a
// constant here, but the workspace half still varies and is useful at a glance.
import { RunsTable } from "@/pages/admin/AdminExplorer/components/RunsTable";
import { ThreadsTable } from "@/pages/admin/AdminExplorer/components/ThreadsTable";
import {
  ALL,
  filterValue,
  RUN_SOURCE_TYPES,
  RUN_STATUSES,
  THREAD_SOURCE_TYPES,
  THREAD_STATUSES
} from "@/pages/admin/AdminExplorer/constants";
import { useDebounced } from "@/pages/admin/AdminExplorer/useDebounced";
import { AdminAsync } from "../../../components/AdminAsync";
import { AdminLoadMore } from "../../../components/AdminLoadMore";

const PAGE_SIZE = 15;
type Resource = "runs" | "threads";
const RESOURCES: Resource[] = ["runs", "threads"];

/**
 * The org-360 Activity tab: an Explorer scoped to this tenant. Answers "what
 * has this customer been running, and what broke?" without leaving the org
 * page or hand-filtering the cross-tenant Explorer. Correctness depends on the
 * server-side `orgId` filter — a client-side filter would miss a dormant
 * tenant's older rows.
 */
export const OrgActivityTab = ({ orgId }: { orgId: string }) => {
  const [resource, setResource] = useState<Resource>("runs");
  const [raw, setRaw] = useState("");
  const [status, setStatus] = useState(ALL);
  const [sourceType, setSourceType] = useState(ALL);
  const search = useDebounced(raw, 300);

  // A changed filter is a new list from its first page; the server's `Link` carries
  // the filters, `orgId` included, into every later one.
  const params = {
    search,
    orgId,
    status: filterValue(status),
    sourceType: filterValue(sourceType),
    pageSize: PAGE_SIZE
  };
  const threads = useExplorerThreads(params, { enabled: resource === "threads" });
  const runs = useExplorerRuns(params, { enabled: resource === "runs" });
  const active = resource === "threads" ? threads : runs;
  const total = active.total ?? active.items.length;

  const statusOptions = resource === "threads" ? THREAD_STATUSES : RUN_STATUSES;
  const sourceOptions = resource === "threads" ? THREAD_SOURCE_TYPES : RUN_SOURCE_TYPES;

  const switchResource = (r: Resource) => {
    setResource(r);
    // Status/source vocabularies differ between threads and runs — reset both.
    setStatus(ALL);
    setSourceType(ALL);
  };

  return (
    <div className='space-y-4'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <div className={segmentRow}>
          {RESOURCES.map((r) => (
            <button
              key={r}
              type='button'
              onClick={() => switchResource(r)}
              className={cn(
                " px-3 py-1.5 font-semibold text-xs uppercase tracking-eyebrow transition-colors",
                resource === r ? segmentOn : segmentOff
              )}
            >
              {r}
            </button>
          ))}
        </div>
        <div className='flex flex-wrap items-center gap-2'>
          {!active.isPending && active.data ? (
            <span className='text-muted-foreground text-xs tabular-nums'>
              {total} {total === 1 ? "result" : "results"}
            </span>
          ) : null}
          <Select value={status} onValueChange={setStatus}>
            <SelectTrigger size='sm' className='w-36 text-xs' aria-label='Status filter'>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {statusOptions.map((opt) => (
                <SelectItem key={opt.value} value={opt.value}>
                  {opt.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Select value={sourceType} onValueChange={setSourceType}>
            <SelectTrigger size='sm' className='w-32 text-xs' aria-label='Source filter'>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {sourceOptions.map((opt) => (
                <SelectItem key={opt.value} value={opt.value}>
                  {opt.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <div className='relative'>
            <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground' />
            <Input
              value={raw}
              onChange={(e) => setRaw(e.target.value)}
              placeholder={resource === "threads" ? "Search threads…" : "Search runs…"}
              className='h-8 w-64 pl-7 font-mono text-xs'
              aria-label='Search activity'
            />
          </div>
        </div>
      </div>

      {/* Two queries behind one region, only one of them enabled at a time — so the
          gate is handed the ACTIVE one's three states explicitly, which is the shape
          `AdminAsync` documents for a composed source. The tables still read their own
          query, so the render callback ignores the data it is passed. */}
      <AdminAsync
        query={{
          isPending: active.isPending,
          isError: active.isError,
          data: active.data,
          refetch: active.refetch,
          // `error` too: leaving it off is what made this the one call site that showed
          // the generic failure without the server's own message — the detail the kit
          // exists to surface.
          error: active.error
        }}
        noun={resource}
        skeleton={<Skeleton className='h-64 w-full' />}
      >
        {() => (
          <>
            {resource === "threads" ? (
              <>
                <ThreadsTable rows={threads.items} />
                <AdminLoadMore list={threads} noun='thread' />
              </>
            ) : (
              <>
                <RunsTable rows={runs.items} />
                <AdminLoadMore list={runs} noun='run' />
              </>
            )}
          </>
        )}
      </AdminAsync>
    </div>
  );
};
