import { useMemo } from "react";
import type { CatalogEntry } from "@/services/api/catalog";
import { PathBar } from "../../../AdminCustomApps/components/AppBrowser/PathBar";
import { useRailFocus } from "../../../AdminCustomApps/components/AppBrowser/useRailFocus";
import {
  APP_ROW,
  type CatalogSummary,
  catalogPath,
  resolveInstall
} from "../../catalogBrowserModel";
import type { CatalogSelection } from "../../useCatalogSelection";
import { ALL_APPS, CatalogAppsColumn } from "./components/CatalogAppsColumn";
import { CatalogDetailPane } from "./components/CatalogDetailPane";
import { CatalogInstallsColumn } from "./components/CatalogInstallsColumn";

/**
 * `/admin/catalog` as a column browser, the shape `/admin/apps` and `/admin/oltp` have:
 * built-in apps, then the orgs the selected app is in (and the ones it has not reached),
 * then whatever you selected.
 *
 * The catalog's real shape is app → install → org. The page this replaced was one card
 * per app with every install in a table inside it, so "is People broken at acme?" was a
 * scroll through every card and a scan down a table. Here every tier stays on screen,
 * the keys are the custom-app browser's (`useColumnKeys`), and the cards are kept whole
 * as `All apps`.
 *
 * **Below `lg` the tiers do not render**, as on `/admin/apps`: the pane alone, with the
 * path bar as the way back up.
 */
export const CatalogBrowser = ({
  entries,
  summary,
  selection
}: {
  entries: readonly CatalogEntry[];
  summary: CatalogSummary;
  selection: CatalogSelection;
}) => {
  const { app: appId, install: installId, query } = selection;
  const entry = entries.find((e) => e.app_id === appId) ?? null;
  const item = entry && installId ? resolveInstall(entry, installId) : null;

  const depths = useMemo(() => (entry ? [0, 1] : [0]), [entry]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <div className='flex min-h-0 flex-1 flex-col' data-testid='admin-catalog-browser'>
      <div className='flex min-h-0 flex-1'>
        {/* The rail yields before the pane does — the custom-app browser's measured rule. */}
        <div
          ref={railRef}
          className='flex min-h-0 min-w-0 shrink-0 overflow-x-auto max-lg:hidden'
          data-testid='admin-catalog-browser-rail'
        >
          <CatalogAppsColumn
            entries={entries}
            summary={summary}
            query={query}
            selectedId={appId ?? ALL_APPS}
            onSelect={(id, how) => selection.selectApp(id === ALL_APPS ? null : id, how)}
            onLeaveColumn={(delta) => moveFocus(0, delta)}
          />
          {entry && (
            <CatalogInstallsColumn
              entry={entry}
              query={query}
              selectedId={installId ?? APP_ROW}
              onSelect={selection.selectInstall}
              onLeaveColumn={(delta) => moveFocus(1, delta)}
            />
          )}
        </div>

        <div
          className='min-h-0 min-w-0 flex-1 overflow-y-auto p-6'
          data-testid='admin-catalog-pane'
        >
          <CatalogDetailPane
            entries={entries}
            summary={summary}
            query={query}
            appId={appId}
            entry={entry}
            installId={installId}
            item={item}
            onSelectInstall={(id) => selection.selectInstall(id, "key")}
          />
        </div>
      </div>

      <div className='flex shrink-0 items-center border-t'>
        <PathBar segments={catalogPath(entry, item, query)} testId='admin-catalog-browser-path' />
      </div>
    </div>
  );
};
