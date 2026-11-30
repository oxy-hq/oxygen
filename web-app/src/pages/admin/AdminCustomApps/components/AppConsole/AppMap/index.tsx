import { FlowArrowIcon } from "@phosphor-icons/react";
import { useMemo, useRef } from "react";
import { Link } from "react-router-dom";
import { useAppFunctions } from "@/hooks/api/customApps/useAppFunctions";
import { useAppSecrets } from "@/hooks/api/customApps/useAppSecrets";
import { useRecentTraces } from "@/hooks/api/customApps/useRecentTraces";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import ROUTES from "@/libs/utils/routes";
import { navItemReachable } from "@/pages/admin/AdminLayout/adminNav";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { ConsolePanel } from "../../ConsolePanel";
import { layoutAppMap, MIN_DIAGRAM_WIDTH } from "./appMapLayout";
import { type AppMap, buildAppMap } from "./appMapModel";
import { AppMapDiagram } from "./components/AppMapDiagram";
import { AppMapFreshness } from "./components/AppMapFreshness";
import { AppMapList } from "./components/AppMapList";
import { useElementWidth } from "./useElementWidth";
import { useSeenOnce } from "./useSeenOnce";

/**
 * The org-wide Data flow page, focused on this app: where its data comes from and
 * goes beyond the app itself. Shown only to whoever may open that page, so an App
 * Operator is not handed a link the server would refuse.
 */
const DataFlowLink = ({ appId, orgId }: { appId: string; orgId: string }) => {
  const { data: user } = useCurrentUser();
  const standing = {
    isOwner: user?.is_owner ?? false,
    capabilities: user?.platform_capabilities ?? []
  };
  if (!navItemReachable(ROUTES.ADMIN.DATA_FLOW, standing)) return null;
  return (
    <Link
      to={ROUTES.ADMIN.DATA_FLOW_FOCUS(orgId, `app:${appId}`)}
      className='flex items-center gap-1 text-muted-foreground text-xs hover:text-foreground'
      data-testid='admin-app-map-data-flow-link'
    >
      <FlowArrowIcon className='size-3' /> Data flow
    </Link>
  );
};

/**
 * The app as a diagram, for the environment the console's switch names: what starts
 * each function (routes, schedules, webhooks, Airway steps), the functions, and what
 * they reach — the warehouse destinations the manifest declares, and every table,
 * host, store, message and secret the latest recorded runs called.
 *
 * The left and middle are the Functions panel's own read (same query, same cache
 * entry); the right is one bounded read of each function's last few traces, held
 * until the panel is near the viewport. Clicking a function opens it in Functions.
 */
export const AppMapPanel = ({
  appId,
  orgId,
  environment,
  scope,
  selected,
  onOpenFunction
}: {
  appId: string;
  /** The app's org: the Data flow link opens that org's graph focused on this app. */
  orgId: string;
  /** The console's environment (`production` when the switch is at rest). */
  environment: string;
  scope: { label: string; warn?: boolean };
  /** `?fn=` — held lit on the map. */
  selected: string | null;
  onOpenFunction: (name: string) => void;
}) => {
  const frame = useRef<HTMLDivElement>(null);
  const seen = useSeenOnce(frame);
  const functions = useAppFunctions(appId, environment);
  const traces = useRecentTraces(appId, environment, seen);
  const secrets = useAppSecrets(appId, environment);
  const map = useMemo(
    () =>
      buildAppMap({
        functions: functions.data ?? [],
        traces: traces.data,
        secrets: secrets.data?.entries
      }),
    [functions.data, traces.data, secrets.data]
  );

  return (
    <ConsolePanel
      id='app-map'
      title='App map'
      info='What starts each function (a route, a schedule, an event, a check) and what its recent runs touched: tables, secrets, other functions, outside hosts. Touches come from each function’s latest recorded runs.'
      scope={scope}
      actions={<DataFlowLink appId={appId} orgId={orgId} />}
    >
      <div ref={frame} className='min-w-0' data-testid='admin-app-map'>
        <AdminAsync
          query={functions}
          noun='this app&rsquo;s functions'
          rows={3}
          isEmpty={(fns) => fns.length === 0}
          empty={
            <p className='text-muted-foreground text-xs' data-testid='admin-app-map-empty'>
              No Oxy Functions in this build.
            </p>
          }
        >
          {() => (
            <div className='flex flex-col gap-3'>
              <AppMapFreshness
                freshness={map.freshness}
                isError={traces.isError}
                error={traces.error}
                onRetry={() => traces.refetch()}
                untracedSecrets={map.untracedSecrets}
              />
              <MapBody map={map} selected={selected} onOpen={onOpenFunction} />
            </div>
          )}
        </AdminAsync>
      </div>
    </ConsolePanel>
  );
};

/** The diagram when the column is wide enough for three, with the list behind a
 *  disclosure; the list alone when it is not. The width is the scroller's own, so a
 *  scrollbar it grows is room the diagram is laid out without. */
const MapBody = ({
  map,
  selected,
  onOpen
}: {
  map: AppMap;
  selected: string | null;
  onOpen: (name: string) => void;
}) => {
  const scroller = useRef<HTMLDivElement>(null);
  const width = useElementWidth(scroller);
  const layout = useMemo(
    () => (width >= MIN_DIAGRAM_WIDTH ? layoutAppMap(map, width) : null),
    [map, width]
  );
  return (
    <>
      {/* Bounded: an app of fifty functions is a map 1,750px tall, and the Functions
          panel under it should not move that far down the page. */}
      <div
        ref={scroller}
        className='max-h-160 overflow-y-auto'
        data-testid='admin-app-map-scroller'
      >
        {layout ? (
          <AppMapDiagram map={map} layout={layout} selected={selected} onOpenFunction={onOpen} />
        ) : (
          <AppMapList map={map} onOpenFunction={onOpen} />
        )}
      </div>
      {layout ? (
        <details className='text-xs' data-testid='admin-app-map-as-list'>
          <summary className='cursor-pointer text-muted-foreground hover:text-foreground'>
            Read as a list
          </summary>
          <div className='pt-2'>
            <AppMapList map={map} onOpenFunction={onOpen} />
          </div>
        </details>
      ) : null}
    </>
  );
};
