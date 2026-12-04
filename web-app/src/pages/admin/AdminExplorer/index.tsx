import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { useState } from "react";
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
import { cn } from "@/libs/utils/cn";
import { AdminAsync } from "../components/AdminAsync";
import { AdminLoadMore } from "../components/AdminLoadMore";
import { AdminPage } from "../components/AdminPage";
import { countOf } from "../utils";
import { RunsTable } from "./components/RunsTable";
import { ThreadsTable } from "./components/ThreadsTable";
import {
  ALL,
  filterValue,
  PAGE_SIZE,
  RESOURCES,
  type Resource,
  RUN_SOURCE_TYPES,
  RUN_STATUSES,
  THREAD_SOURCE_TYPES,
  THREAD_STATUSES
} from "./constants";
import { useDebounced } from "./useDebounced";

/**
 * Cross-tenant data explorer — search the DB resources operators reach for
 * when debugging (threads + agentic runs today), each enriched with the
 * workspace / org / user it belongs to and a drill-in. The opposite of the
 * tenant lists: those answer "what exists?", this answers "find me THIS
 * broken thing and take me to it."
 */
export default function AdminExplorer() {
  const [resource, setResource] = useState<Resource>("threads");
  const [raw, setRaw] = useState("");
  const [status, setStatus] = useState(ALL);
  const [sourceType, setSourceType] = useState(ALL);
  const search = useDebounced(raw, 300);

  // A changed filter is a new list from its first page; the server's `Link` carries
  // the filters into every later one.
  const params = {
    search,
    status: filterValue(status),
    sourceType: filterValue(sourceType),
    pageSize: PAGE_SIZE
  };
  const threads = useExplorerThreads(params, { enabled: resource === "threads" });
  const runs = useExplorerRuns(params, { enabled: resource === "runs" });
  const active = resource === "threads" ? threads : runs;

  const statusOptions = resource === "threads" ? THREAD_STATUSES : RUN_STATUSES;
  const sourceOptions = resource === "threads" ? THREAD_SOURCE_TYPES : RUN_SOURCE_TYPES;
  const total = active.total ?? active.items.length;

  return (
    <AdminPage width='wide' data-testid='admin-explorer'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <div className='flex items-center gap-1'>
          {RESOURCES.map((r) => (
            <button
              key={r.id}
              type='button'
              onClick={() => {
                setResource(r.id);
                setStatus(ALL);
                setSourceType(ALL);
              }}
              className={cn(
                " px-3 py-1.5 font-semibold text-xs uppercase tracking-eyebrow transition-colors",
                resource === r.id
                  ? "bg-foreground text-background"
                  : "text-muted-foreground hover:bg-muted hover:text-foreground"
              )}
            >
              {r.label}
            </button>
          ))}
        </div>
        <div className='flex flex-wrap items-center gap-2'>
          {!active.isPending ? (
            <span className='text-muted-foreground text-xs tabular-nums'>
              {countOf(total, "result")}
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
              placeholder={
                resource === "threads"
                  ? "Search threads by title, content, id…"
                  : "Search runs by question, error, id…"
              }
              className='h-8 w-72 pl-7 font-mono text-xs'
              aria-label='Search'
            />
          </div>
        </div>
      </div>

      {/* One gate per resource rather than one over `active`: the two queries return
          different row types, so gating them apart keeps each table's rows narrowed
          to its own shape. */}
      {resource === "threads" ? (
        <AdminAsync query={threads} noun='threads' skeleton={<Skeleton className='h-64 w-full' />}>
          {() => (
            <>
              <ThreadsTable rows={threads.items} />
              <AdminLoadMore list={threads} noun='thread' />
            </>
          )}
        </AdminAsync>
      ) : (
        <AdminAsync query={runs} noun='runs' skeleton={<Skeleton className='h-64 w-full' />}>
          {() => (
            <>
              <RunsTable rows={runs.items} />
              <AdminLoadMore list={runs} noun='run' />
            </>
          )}
        </AdminAsync>
      )}
    </AdminPage>
  );
}
