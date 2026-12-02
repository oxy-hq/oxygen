import { ArrowSquareOutIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import ROUTES from "@/libs/utils/routes";
import { AdminStatusPill } from "@/pages/admin/components/AdminStatusPill";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { CatalogEntry, CatalogInstallRow } from "@/services/api/catalog";
import { InstallAction, STORE } from "../../InstallTable";

const Fact = ({ id, label, children }: { id: string; label: string; children: ReactNode }) => (
  <div className='flex min-w-0 flex-col gap-0.5' data-testid={`admin-catalog-install-fact-${id}`}>
    <span className='font-semibold text-muted-foreground text-xs uppercase tracking-eyebrow'>
      {label}
    </span>
    <span className='min-w-0 text-xs'>{children}</span>
  </div>
);

/**
 * One org's install of one app: its store, what it serves, and the one action its state
 * calls for (Provision a missing store, Retry a failed migration) — the install table's
 * own button, so the row and this page cannot disagree about what to do.
 *
 * The failure is printed whole, in a block of its own: it is the most important text on
 * this page, and in the install table it shares a cell with three other columns.
 */
export const CatalogInstallDetail = ({
  entry,
  install
}: {
  entry: CatalogEntry;
  install: CatalogInstallRow;
}) => {
  const store = STORE[install.store] ?? STORE.unknown;
  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-catalog-install-detail'>
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <div className='flex min-w-0 items-center gap-2'>
          <h2 className='truncate font-semibold text-md'>{install.org_slug}</h2>
          <AdminStatusPill tone={store.tone} label={store.label} />
        </div>
        <div className='flex shrink-0 items-center gap-3'>
          <InstallAction entry={entry} install={install} />
          <Link
            to={ROUTES.ADMIN.ORG_DETAIL(install.org_id)}
            className='inline-flex items-center gap-1 text-muted-foreground text-xs hover:text-foreground hover:underline'
            data-testid='admin-catalog-install-detail-org-link'
          >
            Organization
            <ArrowSquareOutIcon className='size-3' aria-hidden />
          </Link>
        </div>
      </div>

      <div className='grid grid-cols-2 gap-x-6 gap-y-2 border-t pt-3 md:grid-cols-4'>
        <Fact id='app' label='App'>
          {entry.name}
        </Fact>
        <Fact id='slug' label='Installed as'>
          <span className='font-mono'>{install.slug}</span>
        </Fact>
        <Fact id='install-id' label='Install id'>
          <CopyableId value={install.install_id} head={8} />
        </Fact>
        {/* Set only on a failed install, which keeps serving the build it had. */}
        <Fact id='build' label='Pinned build'>
          {install.pinned_build_id ? (
            <CopyableId value={install.pinned_build_id} head={12} />
          ) : (
            <span className='text-muted-foreground'>not pinned</span>
          )}
        </Fact>
      </div>

      {install.last_error && (
        <div className='flex flex-col gap-1' data-testid='admin-catalog-install-detail-error'>
          <span className='font-semibold text-muted-foreground text-xs uppercase tracking-eyebrow'>
            Last error
          </span>
          <pre className='whitespace-pre-wrap break-words border bg-muted/30 p-2 font-mono text-xs'>
            {install.last_error}
          </pre>
        </div>
      )}
    </div>
  );
};
