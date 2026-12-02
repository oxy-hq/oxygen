import { MagnifyingGlassIcon, SquaresFourIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import { Input } from "@/components/ui/shadcn/input";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useCatalog } from "@/hooks/api/catalog/useCatalog";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { catalogSummary } from "./catalogBrowserModel";
import { CatalogBrowser } from "./components/CatalogBrowser";
import { useCatalogSelection } from "./useCatalogSelection";

/**
 * Built-in apps (internal-docs/catalog-apps.md §2.6): the catalog apps Oxy installs into
 * every org — as a column browser (`components/CatalogBrowser`), the shape `/admin/apps`
 * and `/admin/oltp` have. The per-app cards are its `All apps` pane.
 *
 * **The frame is the custom-app console's, not `AdminPage`'s**: a browser owns the
 * viewport, so the page is a full-height column with a one-line bar, and the heading is
 * the top bar's breadcrumb.
 *
 * Selection and filter live in the URL (`?app=`, `?install=`, `?q=`), so any install is
 * a link and Back walks the clicks.
 */
export default function AdminCatalog() {
  // The whole query: a catalog that failed to load and one with nothing listed are
  // different answers, and only `AdminAsync` keeps them apart.
  const catalog = useCatalog();
  const selection = useCatalogSelection();
  const summary = useMemo(() => catalogSummary(catalog.data ?? []), [catalog.data]);

  return (
    <div className='flex h-[calc(100vh-3.5rem)] flex-col' data-testid='admin-catalog'>
      <header className='flex h-10 shrink-0 items-center gap-3 border-b px-3'>
        {/* The surface's one line, absent until there is a catalog to count. */}
        <span
          className='min-w-0 flex-1 truncate text-muted-foreground text-xs tabular-nums'
          data-testid='admin-catalog-summary'
        >
          {catalog.data && (
            <>
              {summary.apps} app{summary.apps === 1 ? "" : "s"} · {summary.installs} install
              {summary.installs === 1 ? "" : "s"} ·{" "}
              {summary.attention === 0 ? (
                "every store ready"
              ) : (
                <span className='text-destructive'>
                  {summary.attention} need{summary.attention === 1 ? "s" : ""} attention
                </span>
              )}
            </>
          )}
        </span>
        <div className='relative w-64 shrink-0'>
          <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3 -translate-y-1/2 text-muted-foreground' />
          <Input
            className='h-7 pl-7 text-xs'
            placeholder='App, slug or org…'
            value={selection.query}
            onChange={(e) => selection.setQuery(e.target.value)}
            data-testid='admin-catalog-filter'
          />
        </div>
      </header>

      <AdminAsync
        query={catalog}
        noun='catalog apps'
        className='p-6'
        skeleton={<Skeleton className='m-6 h-64' />}
        isEmpty={(entries) => entries.length === 0}
        empty={
          <AdminEmptyState
            icon={SquaresFourIcon}
            title='No app is listed yet.'
            description='List an app from its console to offer it here.'
            className='m-6'
          />
        }
      >
        {(entries) => <CatalogBrowser entries={entries} summary={summary} selection={selection} />}
      </AdminAsync>
    </div>
  );
}
