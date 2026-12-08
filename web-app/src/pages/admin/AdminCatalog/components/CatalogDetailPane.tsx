import { SquaresFourIcon } from "@phosphor-icons/react";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { CatalogEntry } from "@/services/api/catalog";
import type { InstallsTierRow } from "../catalogBrowserModel";
import { CatalogAppCard } from "./CatalogAppCard";
import { CatalogInstallDetail } from "./CatalogInstallDetail";
import { CatalogOverview } from "./CatalogOverview";
import { CatalogPendingDetail } from "./CatalogPendingDetail";

/**
 * The catalog page's one pane, chosen by the URL:
 *
 * - nothing selected → the catalog overview (what needs a fix, then every app's card);
 * - an app → that app's card, the same one the overview shows, so its switches have one
 *   implementation and two ways in;
 * - an install → its store, build and failure; an org not reached → why, and Install
 *   when that would work.
 *
 * A stale `?app=` or `?install=` says it is stale and never redirects.
 */
export const CatalogDetailPane = ({
  entries,
  query,
  appId,
  entry,
  installId,
  item,
  onSelectInstall
}: {
  entries: readonly CatalogEntry[];
  query: string;
  appId: string | null;
  entry: CatalogEntry | null;
  installId: string | null;
  item: InstallsTierRow | null;
  onSelectInstall: (installId: string) => void;
}) => {
  if (appId && !entry) {
    return (
      <AdminEmptyState
        icon={SquaresFourIcon}
        title='No catalog app with that id.'
        description='It may have been retired, or the link is from another deployment.'
        data-testid='admin-catalog-missing-app'
      />
    );
  }
  if (!entry) return <CatalogOverview entries={entries} query={query} />;
  if (installId && !item) {
    return (
      <AdminEmptyState
        icon={SquaresFourIcon}
        title={`${entry.name} has no install with that id.`}
        description='It may have been removed from that org.'
        data-testid='admin-catalog-missing-install'
      />
    );
  }
  if (item?.kind === "install")
    return <CatalogInstallDetail entry={entry} install={item.install} />;
  if (item?.kind === "pending")
    return <CatalogPendingDetail entry={entry} org={item.org} onInstalled={onSelectInstall} />;
  return (
    <div className='flex min-w-0 flex-col gap-3' data-testid='admin-catalog-app-detail'>
      <CatalogAppCard entry={entry} query={query} />
    </div>
  );
};
