import { ArrowsClockwiseIcon, WarehouseIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import { useAirhouseStats } from "@/hooks/api/airhouse/useAdminAirhouseStats";
import ROUTES from "@/libs/utils/routes";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminEmptyState } from "../../components/AdminEmptyState";
import { AdminKpiStrip } from "../../components/AdminKpiStrip";
import { AdminPage } from "../../components/AdminPage";
import { countOf } from "../../utils";
import { readAt } from "../format";
import { DataPlanes } from "./components/DataPlanes";
import { MaintenanceRuns } from "./components/MaintenanceRuns";
import { StatsNotRead } from "./components/StatsNotRead";
import { StatsSection } from "./components/StatsSection";
import { StatsSources } from "./components/StatsSources";
import { TenantsTable } from "./components/TenantsTable";
import { UnmergeableFiles } from "./components/UnmergeableFiles";
import { statsKpis } from "./statsModel";

/**
 * What Airhouse reports about itself: how much each tenant stores, whether its
 * files are being compacted, who writes to it, and whether the data-plane pods
 * are refusing or queueing work.
 *
 * The page for an Airhouse that predates the monitoring API (`/admin/airhouse/monitor`
 * answers `api: "legacy"`). `notice` is drawn first in the body.
 *
 * Read live on every request and kept nowhere, so the page has no history.
 * Trends and every alert are in Grafana.
 */
export function LegacyAirhouseStats({ notice }: { notice?: ReactNode }) {
  const stats = useAirhouseStats();
  return (
    <AdminPage
      data-testid='admin-airhouse-stats'
      description={
        stats.data?.configured
          ? `Airhouse ${stats.data.version ?? "(version not read)"}, read at ${readAt(stats.data.generated_at)}.`
          : undefined
      }
      info={
        <>
          Read live from Airhouse on each load and refreshed every minute. Nothing is stored, so
          there is no history here: trends and alerts are in Grafana. A dash means the number was
          not read, not that it is zero. Pod counters count from each pod&rsquo;s start.
        </>
      }
      actions={
        <>
          <Button asChild variant='outline' size='sm'>
            <Link to={ROUTES.ADMIN.AIRHOUSE} data-testid='admin-airhouse-stats-to-warehouses'>
              <WarehouseIcon className='size-4' />
              Warehouses
            </Link>
          </Button>
          <Button
            variant='outline'
            size='sm'
            onClick={() => stats.refetch()}
            disabled={stats.isFetching}
            data-testid='admin-airhouse-stats-refresh'
          >
            <ArrowsClockwiseIcon className={`size-4 ${stats.isFetching ? "animate-spin" : ""}`} />
            Refresh
          </Button>
        </>
      }
    >
      {notice}
      <AdminAsync
        query={stats}
        noun='Airhouse stats'
        rows={6}
        isEmpty={(data) => !data.configured}
        empty={
          <AdminEmptyState
            icon={WarehouseIcon}
            title='Airhouse is not configured on this deployment.'
            data-testid='admin-airhouse-stats-not-configured'
          />
        }
      >
        {(data) => (
          <>
            <AdminKpiStrip items={statsKpis(data)} data-testid='admin-airhouse-stats-kpis' />
            <StatsSources sources={data.sources} />

            <StatsSection
              id='tenants'
              title='Tenants'
              trailing={countOf(data.tenants.length, "tenant")}
              info='One Airhouse tenant per workspace. Flagged tenants first. Open a row for who writes to it and what its compaction last did.'
            >
              <TenantsTable
                tenants={data.tenants}
                showQueries={data.sources.data_planes.state === "ok"}
              />
            </StatsSection>

            <StatsSection
              id='data-planes'
              title='Data planes'
              info='The pods that run queries. Counters count from each pod’s start, so a tag says it happened on this pod, not that it is happening now.'
            >
              <DataPlanes pools={data.data_planes} source={data.sources.data_planes} />
            </StatsSection>

            <StatsSection
              id='runs'
              title='Maintenance runs'
              trailing={data.runs.length > 0 ? `newest ${data.runs.length}` : undefined}
              info='Each run of Airhouse’s compaction. A run can exit 0 having merged nothing: the files merged and the reason it stopped are the result, not the exit code.'
            >
              <MaintenanceRuns runs={data.runs} source={data.sources.runs} />
            </StatsSection>

            {data.sources.events.state !== "ok" ? (
              <StatsSection id='events' title='Files compaction gave up on'>
                <StatsNotRead
                  id='events'
                  what='Files compaction gave up on'
                  source={data.sources.events}
                />
              </StatsSection>
            ) : data.events.length > 0 ? (
              <StatsSection
                id='events'
                title='Files compaction gave up on'
                trailing={countOf(data.events.length, "file set")}
              >
                <UnmergeableFiles events={data.events} />
              </StatsSection>
            ) : null}
          </>
        )}
      </AdminAsync>
    </AdminPage>
  );
}
