import { useMemo } from "react";
import { useLocation, useParams, useSearchParams } from "react-router-dom";
import { PathBar, useRailFocus } from "@/pages/admin/components/ColumnBrowser";
import { PRODUCTION } from "@/types/appEnvironments";
import type { CustomApp } from "@/types/apps";
import type { AppsRollup, BrowserScope, OrgRow } from "../../appBrowserModel";
import type { HealthIndex } from "../../appStatus";
import { consolePageFrom } from "../AppConsole/consolePages";
import { AppsColumn, type AppsColumnData } from "./AppsColumn";
import { CollapseToggle } from "./CollapseToggle";
import { DetailPane, type DetailPaneData } from "./DetailPane";
import { ALL_ORGS, OrgsColumn } from "./OrgsColumn";
import { PagesColumn } from "./PagesColumn";
import { pathSegments } from "./pathSegments";
import { useBrowserSelection } from "./useBrowserSelection";
import { useRailCollapsed } from "./useRailCollapsed";

/** The scope's apps as the server pages them, and how to ask for more. */
export interface ScopedApps {
  /** The pages loaded so far, in the server's order (name, then id). */
  apps: CustomApp[];
  /** How many the scope holds on the server. */
  total: number | undefined;
  loadMore: (() => void) | undefined;
  loadingMore: boolean;
}

/**
 * `/admin/apps` as a Finder column browser: organizations, then their apps, then that
 * app's console pages, then whatever you selected.
 *
 * It replaces two separate ideas about navigation — a flat worst-first table of every app
 * on the deployment, and, once you had picked one, that app's own eight-entry sidebar.
 * The registry's real shape is org → app → page; the table flattened the first tier into
 * a text cell and the sidebar hid the third behind a selection. So moving from "acme's
 * store-ops Activity" to "mars's command-center Activity" cost a trip back to the list, a
 * scan of every org's apps mixed together, and two more clicks. Here all three tiers stay
 * on screen and that move is one ↓.
 *
 * **Nothing here holds the whole registry.** The Organizations tier is the server's
 * per-org counts rolled up with fleet health (`orgRollups`); the Apps tier is the scope's
 * pages, loaded as the column scrolls; the app on screen was read on its own. A deployment
 * with ten thousand apps paints as fast as one with ten.
 *
 * **Below `lg` none of this renders.** Three columns need width, and a drill-down stack
 * would be a third navigation model to keep working for the narrowest case. At phone and
 * tablet width the surface is exactly what it was: the fleet table, and the console with
 * `ConsoleNav` above it.
 *
 * Related: `useBrowserSelection` for what selecting does to the URL; `ColumnPane` (the
 * admin kit's) for the keyboard; `DetailPane` for what the pane shows.
 */
/** What the server gave the tiers: the org rows, their rollup, the scope and its apps. */
export interface BrowserTiers {
  orgs: readonly OrgRow[];
  everything: AppsRollup;
  scope: BrowserScope;
  scoped: ScopedApps;
}

export const AppBrowser = ({
  tiers,
  selected,
  missingApp,
  health,
  data
}: {
  tiers: BrowserTiers;
  /** The app the route names, when it exists. */
  selected: CustomApp | null;
  /** `org/slug` the route named when there is no such app. */
  missingApp: string | null;
  health: HealthIndex | undefined;
  data: DetailPaneData;
}) => {
  const { scope } = tiers;
  const { consolePage } = useParams<{ consolePage?: string }>();
  const [params] = useSearchParams();
  const { search } = useLocation();
  const [collapsed, toggleCollapsed] = useRailCollapsed();

  const page = consolePageFrom(consolePage);
  const environment = params.get("env") ?? PRODUCTION;
  const column = useColumnApps(selected, tiers.scoped);
  const selection = useBrowserSelection(column.apps, selected, page);

  // Collapsing buys working width for a console page, so it only applies when there is
  // one. With no app selected the pane holds the fleet table, and hiding the tiers would
  // leave the surface with no navigation at all.
  const railCollapsed = collapsed && Boolean(selected);
  const depths = useMemo(() => {
    const open = railCollapsed ? [] : [0, 1];
    return selected ? [...open, 2] : open;
  }, [railCollapsed, selected]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <div className='flex min-h-0 flex-1 flex-col' data-testid='admin-apps-browser'>
      <div className='flex min-h-0 flex-1'>
        {/* **The rail yields before the pane does.** The tiers want ~624px and the pane
            is the working surface — at 1280px, a rail that refused to shrink left the
            console 400px and broke it. So the rail may shrink and scroll (the deepest
            tier is kept in view by `useRailFocus`) while the pane holds a floor, which
            is Finder's behaviour too: its ancestor columns scroll off to the left rather
            than squeezing what you are looking at. */}
        <div
          ref={railRef}
          className='flex min-h-0 min-w-0 overflow-x-auto max-lg:hidden'
          data-testid='admin-apps-browser-rail'
          data-collapsed={railCollapsed}
        >
          {!railCollapsed && (
            <>
              <OrgsColumn
                orgs={tiers.orgs}
                all={tiers.everything}
                selectedId={scope.kind === "org" ? scope.orgSlug : ALL_ORGS}
                onSelect={selection.selectOrg}
                onLeaveColumn={(delta) => moveFocus(0, delta)}
              />
              <AppsColumn
                column={column}
                health={health}
                scope={scope}
                page={page}
                search={search}
                selectedKey={selection.highlightedKey}
                onSelect={selection.selectApp}
                onLeaveColumn={(delta) => moveFocus(1, delta)}
              />
            </>
          )}
          {selected && (
            <PagesColumn
              app={selected}
              page={page}
              environment={environment}
              search={search}
              onSelect={selection.selectPage}
              onLeaveColumn={(delta) => moveFocus(2, delta)}
            />
          )}
        </div>

        {/* The floor the rail yields to. Below it the console's own cards start clipping,
            and a cramped working surface is worse than a rail you have to scroll. */}
        <div className='flex min-h-0 min-w-2xl flex-1 flex-col'>
          <DetailPane
            scope={scope}
            app={selected}
            scoped={tiers.scoped}
            missingApp={missingApp}
            data={data}
          />
        </div>
      </div>

      <div className='flex shrink-0 items-center border-t max-lg:hidden'>
        {selected && <CollapseToggle collapsed={railCollapsed} onToggle={toggleCollapsed} />}
        <PathBar segments={pathSegments(scope, selected, page)} />
      </div>
    </div>
  );
};

/**
 * The Apps tier's rows: the scope's pages, headed by the app on screen when its page has
 * not loaded yet — so a deep link to the four-thousandth app still shows it selected —
 * and the total that row adds to.
 */
function useColumnApps(selected: CustomApp | null, scoped: ScopedApps): AppsColumnData {
  return useMemo(() => {
    const missing = selected !== null && !scoped.apps.some((a) => a.id === selected.id);
    return {
      apps: missing ? [selected, ...scoped.apps] : scoped.apps,
      total: scoped.total === undefined ? undefined : scoped.total + (missing ? 1 : 0),
      onReachEnd: scoped.loadMore,
      loadingMore: scoped.loadingMore
    };
  }, [selected, scoped]);
}
