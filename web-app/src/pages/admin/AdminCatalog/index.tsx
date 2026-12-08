import { MagnifyingGlassIcon, SquaresFourIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import { Link } from "react-router-dom";
import { Input } from "@/components/ui/shadcn/input";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useCatalog } from "@/hooks/api/catalog/useCatalog";
import type { CatalogEntry } from "@/services/api/catalog";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminPageBar } from "../components/AdminPageBar";
import { countOf } from "../utils";
import { catalogPath, catalogSummary, resolveInstall } from "./catalogBrowserModel";
import { CatalogDetailPane } from "./components/CatalogDetailPane";
import { useCatalogSelection } from "./useCatalogSelection";

/**
 * Built-in apps (internal-docs/catalog-apps.md §2.6): the catalog apps Oxy installs into
 * every org. One scrolling page, not a column browser: what needs a fix first, then a
 * card per app with its installs, its Default setting and Add to an org. An app or one
 * install opens on its own (`?app=`, `?install=`) under a breadcrumb back.
 *
 * It was a three-tier browser. With a handful of apps the rail was two columns of one
 * row each, and every action sat one or two selections deep; managing the catalog is
 * "fix what is broken, add an app to an org", which this page puts on its first screen.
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
      {/* The surface's one line, absent until there is a catalog to count. */}
      <AdminPageBar
        summary={
          <span data-testid='admin-catalog-summary'>
            {catalog.data && (
              <>
                {countOf(summary.apps, "app")} · {countOf(summary.installs, "install")} ·{" "}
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
        }
        data-testid='admin-catalog-bar'
      >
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
      </AdminPageBar>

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
        {(entries) => <CatalogBody entries={entries} selection={selection} />}
      </AdminAsync>
    </div>
  );
}

/** The breadcrumb (when something is selected) and the pane. */
function CatalogBody({
  entries,
  selection
}: {
  entries: readonly CatalogEntry[];
  selection: ReturnType<typeof useCatalogSelection>;
}) {
  const { app: appId, install: installId, query } = selection;
  const entry = entries.find((e) => e.app_id === appId) ?? null;
  const item = entry && installId ? resolveInstall(entry, installId) : null;
  const path = catalogPath(entry, item, query);
  return (
    <div className='min-h-0 flex-1 overflow-y-auto' data-testid='admin-catalog-pane'>
      <div className='mx-auto flex w-full max-w-4xl flex-col gap-4 p-6'>
        {appId && (
          <nav
            className='flex items-center gap-1.5 text-muted-foreground text-xs'
            aria-label='Catalog path'
            data-testid='admin-catalog-path'
          >
            {path.map((seg, i) => (
              <span key={seg.label} className='flex items-center gap-1.5'>
                {i > 0 && <span aria-hidden>/</span>}
                {seg.to ? (
                  <Link to={seg.to} className='hover:text-foreground hover:underline'>
                    {seg.label}
                  </Link>
                ) : (
                  <span className='text-foreground'>{seg.label}</span>
                )}
              </span>
            ))}
          </nav>
        )}
        <CatalogDetailPane
          entries={entries}
          query={query}
          appId={appId}
          entry={entry}
          installId={installId}
          item={item}
          onSelectInstall={(id) => selection.selectInstall(id, "key")}
        />
      </div>
    </div>
  );
}
