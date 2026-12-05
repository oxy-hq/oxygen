import type { ReactNode } from "react";
import { cn } from "@/libs/shadcn/utils";
import { AdminCount } from "@/pages/admin/components/AdminCount";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { AppHealthRow, AppStorageUsageRow, CustomApp } from "@/types/apps";
import type { LifecycleVerdict } from "../../appStatus";
import type { FleetColumn } from "../../fleetColumns";
import { relativeTime } from "../AppDetail/components/Activity/relativeTime";
import { AppIdentity } from "../AppIdentity";
import { LifecycleVerdictPill } from "../AppLifecycle";
import { formatBytes } from "../StorageTab/utils";
import { NotFromCiBadge } from "./NotFromCiBadge";

/** What a cell reads: the app, its derived verdict, and the fleet's two per-app reads. */
export interface FleetCellData {
  app: CustomApp;
  verdict: LifecycleVerdict;
  health: AppHealthRow | undefined;
  storage: AppStorageUsageRow | undefined;
}

const Dash = () => <span className='text-subtle-foreground'>—</span>;

const StatusCell = ({ app, verdict }: FleetCellData) => (
  <LifecycleVerdictPill
    verdict={verdict}
    compact
    data-testid={`admin-apps-fleet-verdict-${app.org_slug}-${app.slug}`}
  />
);

const PublishedCell = ({ app }: FleetCellData) =>
  app.published_at ? (
    <span className='flex items-center gap-2'>
      <span className='text-muted-foreground'>{relativeTime(app.published_at)}</span>
      <NotFromCiBadge app={app} />
    </span>
  ) : (
    <span className='text-subtle-foreground'>Draft</span>
  );

const LastActiveCell = ({ app }: FleetCellData) =>
  app.last_active_at ? (
    <span className='text-muted-foreground'>{relativeTime(app.last_active_at)}</span>
  ) : (
    <Dash />
  );

/**
 * Only rendered when capture is on, so these numbers mean something. No health row
 * means this app fell past the fleet endpoint's page cap, not that it served nothing.
 * `0` there would contradict the Status cell on the same row, which correctly reads
 * "Unknown".
 */
const RequestsCell = ({ health }: FleetCellData) =>
  health ? (
    <span className='tabular-nums'>
      <AdminCount value={health.requests} />
      {health.failed > 0 ? (
        <span className={cn("ml-1", ADMIN_TONE.danger.text)}>{health.failed} failed</span>
      ) : null}
    </span>
  ) : (
    <Dash />
  );

const StorageCell = ({ storage }: FleetCellData) =>
  storage ? (
    <span className='tabular-nums'>
      <AdminCount value={storage.bytes} format={formatBytes} />
      {storage.measureStatus !== "ok" ? (
        <span className={cn("ml-1", ADMIN_TONE.warn.text)} title={storage.measureDetail ?? ""}>
          floor
        </span>
      ) : null}
    </span>
  ) : (
    <Dash />
  );

const CELLS: Record<FleetColumn["id"], (data: FleetCellData) => ReactNode> = {
  status: StatusCell,
  app: ({ app }) => <AppIdentity app={app} />,
  published: PublishedCell,
  lastActive: LastActiveCell,
  requests: RequestsCell,
  storage: StorageCell
};

/** One cell of a fleet row, chosen by its column. */
export const FleetCell = ({ column, data }: { column: FleetColumn; data: FleetCellData }) =>
  CELLS[column.id](data);
