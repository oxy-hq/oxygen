import { CaretRightIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { useCatalogActions } from "@/hooks/api/catalog/useCatalog";
import { countOf, formatCount } from "@/pages/admin/utils";
import type { CatalogEntry, CatalogInstallRow, CatalogStore } from "@/services/api/catalog";
import { AdminStatusPill, type AdminStatusTone } from "../../components/AdminStatusPill";
import { catalogHref, installsInOrder, NOT_INSTALLED_REASON } from "../catalogBrowserModel";

export const STORE: Record<CatalogStore, { label: string; tone: AdminStatusTone }> = {
  ready: { label: "Ready", tone: "ok" },
  needs_store: { label: "Needs store", tone: "warn" },
  failed: { label: "Migration failed", tone: "danger" },
  unknown: { label: "Unknown", tone: "muted" }
};

/** Worst first: what needs a person sits at the top of the app's list. */
const STORE_RANK: Record<CatalogStore, number> = {
  failed: 0,
  needs_store: 1,
  unknown: 2,
  ready: 3
};

/**
 * Every org the app is in, one line each: the org, its store, and the one button its
 * state calls for. Problems first, so a broken install is never below forty fine ones.
 * A row opens that install's own page (its whole error, its build).
 */
export function InstallTable({ entry, query = "" }: { entry: CatalogEntry; query?: string }) {
  if (entry.installs.length === 0) {
    return (
      <p className='px-4 py-3 text-muted-foreground text-xs'>
        Not in any org yet. Add it to one above.
      </p>
    );
  }
  const rows = [...entry.installs].sort(
    (a, b) =>
      (STORE_RANK[a.store] ?? 2) - (STORE_RANK[b.store] ?? 2) ||
      a.org_slug.localeCompare(b.org_slug)
  );
  return (
    <ul className='divide-y' data-testid={`catalog-installs-${entry.slug}`}>
      {rows.map((install) => (
        <InstallRow key={install.install_id} entry={entry} install={install} query={query} />
      ))}
      {/* The server sends the first 500 by org slug; past that, say how many there are
          rather than let the list read as the whole of it. */}
      {(entry.installs_total ?? 0) > entry.installs.length && (
        <li
          className='px-4 py-1.5 text-muted-foreground text-xs tabular-nums'
          data-testid='catalog-installs-truncated'
        >
          Showing {formatCount(entry.installs.length)} of{" "}
          {countOf(entry.installs_total ?? 0, "install")}, by org.
        </li>
      )}
    </ul>
  );
}

function InstallRow({
  entry,
  install,
  query
}: {
  entry: CatalogEntry;
  install: CatalogInstallRow;
  query: string;
}) {
  const store = STORE[install.store] ?? STORE.unknown;
  return (
    <li
      className='flex items-center gap-3 px-4 py-2 text-xs hover:bg-muted/40'
      data-testid={`catalog-install-${install.org_slug}`}
    >
      <Link
        to={catalogHref(entry.app_id, install.install_id, query)}
        className='flex min-w-0 flex-1 flex-col gap-0.5'
      >
        <span className='flex min-w-0 items-baseline gap-2'>
          <span className='truncate font-medium'>{install.org_slug}</span>
          {/* The slug only when it is not the app's own: that is the case worth seeing. */}
          {install.slug !== entry.slug && (
            <span className='shrink-0 font-mono text-muted-foreground'>as {install.slug}</span>
          )}
        </span>
        {install.last_error && (
          <span
            className='line-clamp-2 break-words font-mono text-muted-foreground'
            title={install.last_error}
          >
            {install.last_error}
          </span>
        )}
      </Link>
      <AdminStatusPill tone={store.tone} label={store.label} />
      <InstallAction entry={entry} install={install} />
      <CaretRightIcon className='size-3 shrink-0 text-muted-foreground' aria-hidden />
    </li>
  );
}

/**
 * The orgs a default app has not reached, folded away: none of the reasons is a fault,
 * so they should not compete with the installs above. Each opens its own page, where a
 * `pending` one can be installed now.
 */
export function NotInstalledList({ entry, query = "" }: { entry: CatalogEntry; query?: string }) {
  const pending = installsInOrder(entry).filter((r) => r.kind === "pending");
  if (pending.length === 0) return null;
  const total = entry.not_installed_total ?? pending.length;
  return (
    <details className='border-t' data-testid='catalog-not-installed'>
      <summary className='cursor-pointer px-4 py-2 text-muted-foreground text-xs hover:text-foreground'>
        Not installed yet in {countOf(total, "org")}
      </summary>
      <ul className='divide-y border-t'>
        {pending.map((row) =>
          row.kind === "pending" ? (
            <li key={row.id}>
              <Link
                to={catalogHref(entry.app_id, row.id, query)}
                className='flex items-center gap-3 px-4 py-1.5 text-xs hover:bg-muted/40'
              >
                <span className='min-w-0 flex-1 truncate text-muted-foreground'>
                  {row.org.org_slug}
                </span>
                <span className='shrink-0 text-subtle-foreground'>
                  {NOT_INSTALLED_REASON[row.org.reason]}
                </span>
              </Link>
            </li>
          ) : null
        )}
      </ul>
    </details>
  );
}

export function InstallAction({
  entry,
  install
}: {
  entry: CatalogEntry;
  install: CatalogInstallRow;
}) {
  const actions = useCatalogActions();
  const done = (row: CatalogInstallRow) =>
    toast.success(`${row.org_slug}: ${(STORE[row.store] ?? STORE.unknown).label}.`);
  const failed = (err: unknown) =>
    toast.error(err instanceof Error ? err.message : "Could not reach the store.");
  if (install.store === "needs_store") {
    return (
      <Button
        size='sm'
        variant='outline'
        disabled={actions.provision.isPending}
        data-testid={`catalog-install-${install.org_slug}-provision`}
        onClick={() =>
          actions.provision.mutate(
            {
              appId: entry.app_id,
              installId: install.install_id,
              orgId: install.org_id,
              writer: entry.writer
            },
            { onSuccess: done, onError: failed }
          )
        }
      >
        Provision
      </Button>
    );
  }
  if (install.store === "failed") {
    return (
      <Button
        size='sm'
        variant='outline'
        disabled={actions.refresh.isPending}
        data-testid={`catalog-install-${install.org_slug}-retry`}
        onClick={() =>
          actions.refresh.mutate(
            { appId: entry.app_id, installId: install.install_id },
            { onSuccess: done, onError: failed }
          )
        }
      >
        Retry
      </Button>
    );
  }
  return null;
}
