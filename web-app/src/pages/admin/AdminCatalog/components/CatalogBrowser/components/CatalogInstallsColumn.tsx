import { SquaresFourIcon } from "@phosphor-icons/react";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import type { CatalogEntry } from "@/services/api/catalog";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import {
  APP_ROW,
  appProblem,
  catalogHref,
  installProblem,
  installsInOrder,
  NOT_INSTALLED_REASON
} from "../../../catalogBrowserModel";

/**
 * The second tier: the selected app as a whole, then every org it is in, then every org a
 * default app has not reached.
 *
 * **The app is a row, not a header**, as the OLTP browser's database is: its switches
 * (Default, install into an org, Retire) and its install table are a page of their own,
 * one ↑ away from any org.
 *
 * An install's trailing word is its store's problem, toned, or nothing; an org the app
 * has not reached is dimmed and says why in a quiet word, because none of those reasons
 * is something wrong with that org.
 */
export const CatalogInstallsColumn = ({
  entry,
  query,
  selectedId,
  onSelect,
  onLeaveColumn
}: {
  entry: CatalogEntry;
  query: string;
  selectedId: string;
  onSelect: (id: string, how: SelectHow) => void;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => {
  const problem = appProblem(entry);
  return (
    <ColumnPane
      id='installs'
      label='Orgs'
      depth={1}
      width='w-60 2xl:w-72'
      testIdPrefix='admin-catalog-browser'
      selectedId={selectedId}
      empty='No installs.'
      onSelect={onSelect}
      onLeaveColumn={onLeaveColumn}
      rows={[
        {
          id: APP_ROW,
          label: "App",
          href: catalogHref(entry.app_id, null, query),
          children: (
            <>
              <SquaresFourIcon className='size-3.5 shrink-0' aria-hidden />
              <span className='min-w-0 flex-1 truncate'>App</span>
              {problem ? (
                <AdminToneTag problem={problem} />
              ) : (
                <span className='shrink-0 text-subtle-foreground'>
                  {entry.is_default ? "default" : "listed"}
                </span>
              )}
            </>
          )
        },
        ...installsInOrder(entry).map((row) => {
          if (row.kind === "install") {
            const tag = installProblem(row.install);
            return {
              id: row.id,
              label: row.install.org_slug,
              href: catalogHref(entry.app_id, row.id, query),
              group: row.group,
              children: (
                <>
                  <span className='size-3.5 shrink-0' aria-hidden />
                  <span className='min-w-0 flex-1 truncate' title={row.install.org_slug}>
                    {row.install.org_slug}
                  </span>
                  {tag && (
                    <AdminToneTag problem={tag} title={`${row.install.org_slug}: ${tag.label}`} />
                  )}
                </>
              )
            };
          }
          return {
            id: row.id,
            label: row.org.org_slug,
            href: catalogHref(entry.app_id, row.id, query),
            group: row.group,
            children: (
              <>
                <span className='size-3.5 shrink-0' aria-hidden />
                <span
                  className='min-w-0 flex-1 truncate text-subtle-foreground'
                  title={row.org.org_slug}
                >
                  {row.org.org_slug}
                </span>
                <span className='shrink-0 text-subtle-foreground'>
                  {NOT_INSTALLED_REASON[row.org.reason]}
                </span>
              </>
            )
          };
        })
      ]}
    />
  );
};
