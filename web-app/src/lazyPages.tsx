import React, { Suspense } from "react";
import { Spinner } from "@/components/ui/shadcn/spinner";

export const RouteFallback = () => (
  <div className='flex h-full w-full items-center justify-center'>
    <Spinner className='size-6' />
  </div>
);

/**
 * A page loaded on first visit, behind its own fallback. The boundary is here,
 * not around the routes, so the shell stays on screen while a page's code loads.
 */
function lazyPage(load: () => Promise<{ default: React.ComponentType }>) {
  const Page = React.lazy(load);
  // biome-ignore lint/correctness/noComponentHookFactories: called once per page, at module scope below
  return function LazyPage() {
    return (
      <Suspense fallback={<RouteFallback />}>
        <Page />
      </Suspense>
    );
  };
}

// Pages most sessions never open. They pull in the chart, graph and highlighter
// code (echarts, xyflow, elkjs, Prism), so they stay out of the entry chunk.
export const AirwayPage = lazyPage(() => import("@/pages/airway"));
export const AutomationPage = lazyPage(() => import("@/pages/automation"));
export const AutomationsListPage = lazyPage(() => import("@/pages/automation/AutomationsListPage"));
// Settings sections carry the API-key usage chart and the OLTP schema diagram.
export const SettingsPage = lazyPage(() => import("@/pages/settings/SettingsPage"));
export const SettingsWorkspaceGate = lazyPage(
  () => import("@/pages/settings/SettingsWorkspaceGate")
);
export const ChatPage = lazyPage(() => import("@/pages/chat"));
export const ThreadPage = lazyPage(() => import("@/pages/thread"));
export const CustomerWorldModelPage = lazyPage(() => import("@/pages/world-model"));
export const ContextGraphPage = lazyPage(() => import("@/pages/context-graph"));
export const WorldModelView = lazyPage(() => import("@/pages/ide/WorldModel"));
