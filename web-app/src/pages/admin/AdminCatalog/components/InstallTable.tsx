import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { useCatalogActions } from "@/hooks/api/catalog/useCatalog";
import { countOf, formatCount } from "@/pages/admin/utils";
import type { CatalogEntry, CatalogInstallRow, CatalogStore } from "@/services/api/catalog";
import { AdminStatusPill, type AdminStatusTone } from "../../components/AdminStatusPill";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../components/AdminTable";

export const STORE: Record<CatalogStore, { label: string; tone: AdminStatusTone }> = {
  ready: { label: "Ready", tone: "ok" },
  needs_store: { label: "Needs store", tone: "warn" },
  failed: { label: "Migration failed", tone: "danger" },
  unknown: { label: "Unknown", tone: "muted" }
};

/** Every install of the app, its store's state, and what an operator does next. */
export function InstallTable({ entry }: { entry: CatalogEntry }) {
  if (entry.installs.length === 0) {
    return <div className='text-muted-foreground text-xs'>Not installed anywhere yet.</div>;
  }
  return (
    <Table>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <AdminTh>Org</AdminTh>
          <AdminTh>Slug</AdminTh>
          <AdminTh>Store</AdminTh>
          <AdminTh>Detail</AdminTh>
          <AdminTh align='right'>Action</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {entry.installs.map((install) => (
          <InstallRow key={install.install_id} entry={entry} install={install} />
        ))}
      </TableBody>
      {/* The server sends the first 500 by org slug; past that, say how many there are
          rather than let the table read as the whole list. */}
      {(entry.installs_total ?? 0) > entry.installs.length && (
        <caption
          className='caption-bottom py-1.5 text-left text-muted-foreground text-xs tabular-nums'
          data-testid='catalog-installs-truncated'
        >
          Showing {formatCount(entry.installs.length)} of{" "}
          {countOf(entry.installs_total ?? 0, "install")}, by org.
        </caption>
      )}
    </Table>
  );
}

function InstallRow({ entry, install }: { entry: CatalogEntry; install: CatalogInstallRow }) {
  const store = STORE[install.store] ?? STORE.unknown;
  return (
    <TableRow data-testid={`catalog-install-${install.org_slug}`}>
      <TableCell>{install.org_slug}</TableCell>
      <TableCell className='font-mono text-xs'>{install.slug}</TableCell>
      <TableCell>
        <AdminStatusPill tone={store.tone} label={store.label} />
      </TableCell>
      {/* Wraps, and clamps at two lines: the first two are where a failure says what it
          is, and the install's own page (the browser's Orgs tier) prints all of it. */}
      <TableCell className='max-w-md whitespace-normal text-muted-foreground text-xs'>
        {install.last_error && (
          <div className='line-clamp-2 break-words font-mono' title={install.last_error}>
            {install.last_error}
          </div>
        )}
        {install.pinned_build_id && <div>Serving build {install.pinned_build_id}</div>}
      </TableCell>
      <TableCell className='text-right'>
        <InstallAction entry={entry} install={install} />
      </TableCell>
    </TableRow>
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
