import { ArrowsClockwiseIcon, HeartbeatIcon } from "@phosphor-icons/react";
import { useQueryClient } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import queryKeys from "@/hooks/api/queryKey";
import { useWorkspaceHealth } from "@/hooks/api/workspaceHealth/useWorkspaceHealth";
import { cn } from "@/libs/shadcn/utils";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { AdminPage } from "@/pages/admin/components/AdminPage";
import { countByClass } from "@/pages/admin/components/workspaceHealthTone";
import { CauseCard } from "./components/CauseCard";
import { WorkspaceTable } from "./components/WorkspaceTable";
import { groupByCause, groupStale } from "./groupByCause";

/**
 * Cross-tenant workspace health rollup, from `GET /admin/workspace-health`.
 *
 * **Grouped by cause, not by workspace.** A platform breaks in platform-shaped ways: one
 * refused connection or one unconfigured connector lands on every workspace that touches
 * it. Listed per workspace, the seeded fleet rendered as nine rows carrying nine copies
 * of the same 206-character failure, each truncated at the viewport edge — nine apparent
 * incidents, one real one, and no way to tell which from the screen.
 *
 * The per-workspace table is still here behind `?view=workspaces`, because "is this one
 * workspace ok?" is a different question and the answer belongs on the same page.
 */
export default function AdminWorkspaceHealthPage() {
  const qc = useQueryClient();
  const health = useWorkspaceHealth();
  const [params, setParams] = useSearchParams();
  // View lives in the URL so an operator can paste "the cause view of the fleet" into
  // Slack and have it open that way.
  const view = params.get("view") === "workspaces" ? "workspaces" : "causes";

  const setView = (next: "causes" | "workspaces") => {
    const p = new URLSearchParams(params);
    if (next === "causes") p.delete("view");
    else p.set("view", next);
    setParams(p, { replace: true });
  };

  return (
    <AdminPage
      data-testid='admin-workspace-health-page'
      actions={
        <>
          <div className='flex items-center border border-border/60 p-0.5'>
            {(["causes", "workspaces"] as const).map((v) => (
              <button
                key={v}
                type='button'
                onClick={() => setView(v)}
                data-testid={`admin-workspace-health-view-${v}`}
                aria-pressed={view === v}
                className={cn(
                  " px-2 py-1 text-xs capitalize transition-colors",
                  view === v
                    ? "bg-muted font-medium text-foreground"
                    : "text-muted-foreground hover:text-foreground"
                )}
              >
                By {v === "causes" ? "cause" : "workspace"}
              </button>
            ))}
          </div>
          <Button
            variant='outline'
            size='sm'
            onClick={() => qc.invalidateQueries({ queryKey: queryKeys.workspaceHealth.all })}
            disabled={health.isFetching}
            className='gap-1.5'
          >
            <ArrowsClockwiseIcon className={health.isFetching ? "animate-spin" : ""} aria-hidden />
            Refresh
          </Button>
        </>
      }
    >
      <AdminAsync
        query={health}
        noun='workspace health'
        rows={4}
        isEmpty={(d) => d.workspaces.length === 0}
        empty={
          <AdminEmptyState
            icon={HeartbeatIcon}
            title='No workspaces are being evaluated.'
            description='Health checks are opt-in: a workspace is evaluated only once its config.yml carries a health_check: block.'
          />
        }
      >
        {(data) => {
          // A verdict older than three of its own check intervals is not a cause: it
          // leaves the failure grouping and is listed as stale, by why it stopped.
          const { current, stale } = groupStale(data.workspaces);
          const failures = groupByCause(current);
          const causes = [...failures, ...stale];
          // Every count reads the one classifier (`countByClass`): opted out is listed,
          // muted, and counted on its own; only the stale verdicts the platform owes need
          // a person.
          const n = countByClass(data.workspaces);
          const optedOut = n.opted_out;
          const staleCount = n.not_running + n.unscheduled;
          const failing = n.failing;
          const attention = failing + staleCount;
          const healthy = n.healthy;

          return (
            <>
              {/* The headline the old page never stated: how many incidents, not how
                  many rows. Nine rows reading as nine problems was the whole defect. */}
              <AdminKpiStrip
                data-testid='admin-workspace-health-summary'
                items={[
                  {
                    id: "attention",
                    label: "Need attention",
                    value: attention,
                    caption: `of ${data.workspaces.length} evaluated`,
                    tone: failing > 0 ? "danger" : "warn",
                    quiet: attention === 0
                  },
                  {
                    id: "stale",
                    label: "Stale",
                    value: staleCount,
                    caption: "scheduled, not checked in 3 intervals",
                    tone: "warn",
                    quiet: staleCount === 0
                  },
                  {
                    id: "opted-out",
                    label: "Opted out",
                    value: optedOut,
                    caption: "checks off in config.yml",
                    quiet: true
                  },
                  {
                    id: "causes",
                    label: "Distinct causes",
                    // Failures only: "not checked since" is not a cause, it has its own number.
                    value: failures.length,
                    caption: "one failure, every workspace it hit",
                    quiet: failures.length === 0
                  },
                  {
                    id: "healthy",
                    label: "Healthy",
                    value: healthy,
                    caption: "passing every check, checked recently",
                    quiet: healthy === 0
                  }
                ]}
              />

              {view === "workspaces" ? (
                <WorkspaceTable workspaces={data.workspaces} />
              ) : causes.length === 0 ? (
                <AdminEmptyState
                  icon={HeartbeatIcon}
                  title='Every evaluated workspace is healthy.'
                  description='Nothing is failing across the fleet right now.'
                />
              ) : (
                <div className='divide-y divide-border/60 overflow-hidden border border-border/60 bg-card'>
                  {causes.map((cause) => (
                    <CauseCard key={cause.id} cause={cause} />
                  ))}
                </div>
              )}
            </>
          );
        }}
      </AdminAsync>
    </AdminPage>
  );
}
