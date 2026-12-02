import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import type { CausesSummary } from "../../../failureCauses";

/**
 * The failure window's four numbers, above the browser. Every one names its window: the
 * page shows three counts of "failed" (this week's, the last day's in the ribbon, and the
 * retained total), and a number without its window reads as a contradiction of the other
 * two.
 */
export const FailingKpis = ({ summary, days }: { summary: CausesSummary; days: number }) => {
  const span = `last ${days} days`;
  return (
    <AdminKpiStrip
      data-testid='admin-internal-jobs-failing-kpis'
      items={[
        {
          id: "causes",
          label: "Causes",
          value: summary.causes,
          caption: span,
          info: "Failures of one task type whose errors match once ids, names, hashes and counts are masked. One fault that reached many workspaces is one cause."
        },
        {
          id: "failures",
          label: "Failures",
          value: summary.failures.toLocaleString("en-US"),
          caption: span
        },
        {
          id: "workspaces",
          label: "Workspaces hit",
          value: summary.workspaces,
          caption: span
        },
        {
          id: "dead",
          label: "Dead jobs",
          value: summary.dead,
          quiet: summary.dead === 0,
          tone: summary.dead > 0 ? "danger" : undefined,
          caption: `retries exhausted, ${span}`
        }
      ]}
    />
  );
};
