import { lazy, Suspense, useEffect, useRef } from "react";
import { useSearchParams } from "react-router-dom";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { AdminDetailTabs } from "@/pages/admin/components/AdminDetailTabs";
import type { CustomApp } from "@/types/apps";
import type { Scope } from "../pages/layout";
import { FormsTab } from "./Forms";
import { InsightsTab } from "./Insights";
import { RecordingsTab } from "./RecordingsTab";
import {
  readSessionsView,
  SESSIONS_TABS,
  type SessionsTab,
  writeSessionsView
} from "./sessionsView";

// Both draw pages with rrweb (~500 KB), so they load when opened, not with the console.
const HeatmapsTab = lazy(() => import("./Heatmaps").then((m) => ({ default: m.HeatmapsTab })));
const LiveTab = lazy(() => import("./Live").then((m) => ({ default: m.LiveTab })));

/**
 * How people use the app, from their recorded sessions: what was recorded
 * (Recordings), where they click and how far they scroll (Heatmaps), how they fill in
 * forms (Forms), who is in it now
 * (Live), and what a model makes of it (Insights). Recording happens in the app's
 * browser (rrweb), only for an app that turns it on in `oxy-app.json`.
 *
 * The tab and the open recording are the address (`sessionsView.ts`), so "the session
 * where checkout broke" is a link.
 */
export const SessionsPage = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const [params, setParams] = useSearchParams();
  const view = readSessionsView(params);
  const show = (tab: SessionsTab) => setParams((prev) => writeSessionsView(prev, { tab }));
  const open = (recording: string | null) =>
    setParams((prev) => writeSessionsView(prev, { recording }));

  // A recording belongs to one environment: switching the console's lets it go, rather
  // than asking the new environment for a recording it does not have.
  const shownFor = useRef(environment);
  useEffect(() => {
    if (shownFor.current === environment) return;
    shownFor.current = environment;
    if (view.recording) {
      setParams((prev) => writeSessionsView(prev, { recording: null }), { replace: true });
    }
  }, [environment, view.recording, setParams]);

  const tabProps = { app, environment, scope };
  return (
    <div className='flex flex-col gap-3' data-testid='apps-console-page-sessions'>
      <AdminDetailTabs
        value={view.tab}
        onChange={show}
        tabs={[...SESSIONS_TABS]}
        testId='admin-app-sessions-tabs'
      />
      <Suspense fallback={<Skeleton className='h-96 w-full' />}>
        {view.tab === "recordings" ? (
          <RecordingsTab {...tabProps} recording={view.recording} onSelect={open} />
        ) : view.tab === "heatmaps" ? (
          <HeatmapsTab {...tabProps} />
        ) : view.tab === "forms" ? (
          <FormsTab {...tabProps} />
        ) : view.tab === "live" ? (
          <LiveTab {...tabProps} />
        ) : (
          <InsightsTab {...tabProps} />
        )}
      </Suspense>
    </div>
  );
};
