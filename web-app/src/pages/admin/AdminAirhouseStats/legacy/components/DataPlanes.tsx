import { HardDrivesIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { PodStats, PoolStats, StatsSource } from "@/services/api/airhouseStats";
import { AdminCount } from "../../../components/AdminCount";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { AdminInfo } from "../../../components/AdminInfo";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { formatCount } from "../../../utils";
import { formatDuration } from "../../format";
import { podProblems } from "../statsModel";
import { StatsTableBox } from "./StatsSection";

/**
 * The data-plane pods, one row each, grouped by pool. Connections held beside
 * queries running is the pair to read: a pod at its connection cap with a
 * handful of queries running is full of idle connections, not busy.
 */
export const DataPlanes = ({ pools, source }: { pools: PoolStats[]; source: StatsSource }) => {
  if (source.state === "not_configured") {
    return (
      <AdminEmptyState
        size='inline'
        icon={HardDrivesIcon}
        title='Not read on this deployment.'
        description='Set AIRHOUSE_DP_STATS_HOSTS to the data-plane pools to show their pods.'
        data-testid='admin-airhouse-stats-data-planes-empty'
      />
    );
  }
  return (
    <StatsTableBox>
      <Table className='text-xs'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>Pod</AdminTh>
            <AdminTh>Needs attention</AdminTh>
            <AdminTh align='right'>Connections</AdminTh>
            <AdminTh align='right'>Queries running</AdminTh>
            <AdminTh align='right'>
              <span className='inline-flex items-center gap-1'>
                Warm tenants
                <AdminInfo>
                  Tenant databases the pod holds open, of the most it may. At the limit it closes
                  one to open another, and the next query for the closed tenant starts cold.
                </AdminInfo>
              </span>
            </AdminTh>
            <AdminTh align='right'>
              <span className='inline-flex items-center gap-1'>
                Lock held over 60 s
                <AdminInfo>
                  Transactions that kept a tenant&rsquo;s write lock for more than a minute, of all
                  that took it. Every other writer to that tenant waited behind each one.
                </AdminInfo>
              </span>
            </AdminTh>
            <AdminTh align='right'>Queries failed</AdminTh>
            <AdminTh>Version</AdminTh>
            <AdminTh>Up</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {pools.flatMap((pool) =>
            pool.error
              ? [<PoolErrorRow key={pool.name} pool={pool} />]
              : pool.pods.map((pod) => (
                  <PodRow key={`${pool.name}-${pod.address}`} pool={pool.name} pod={pod} />
                ))
          )}
        </TableBody>
      </Table>
    </StatsTableBox>
  );
};

const PoolErrorRow = ({ pool }: { pool: PoolStats }) => (
  <TableRow
    className='border-border-subtle hover:bg-transparent'
    data-testid={`admin-airhouse-stats-pool-${pool.name}-error`}
  >
    <TableCell className='font-medium'>{pool.name}</TableCell>
    <TableCell colSpan={8}>
      <AdminToneTag problem={{ label: "pods not found", tone: "danger" }} />{" "}
      <span className='break-words text-muted-foreground'>
        {pool.host}: {pool.error}
      </span>
    </TableCell>
  </TableRow>
);

const PodRow = ({ pool, pod }: { pool: string; pod: PodStats }) => {
  const c = pod.counters;
  const name = (
    <TableCell>
      <div className='font-medium'>{pool}</div>
      <div className='font-mono text-subtle-foreground'>{pod.address}</div>
    </TableCell>
  );
  const testId = `admin-airhouse-stats-pod-${pool}-${pod.address}`;
  if (!c) {
    return (
      <TableRow className='border-border-subtle hover:bg-transparent' data-testid={testId}>
        {name}
        <TableCell colSpan={8}>
          <AdminToneTag problem={{ label: "no answer", tone: "danger" }} />{" "}
          <span className='break-words text-muted-foreground'>{pod.error}</span>
        </TableCell>
      </TableRow>
    );
  }
  return (
    <TableRow className='border-border-subtle hover:bg-transparent' data-testid={testId}>
      {name}
      <TableCell>
        <div className='flex flex-wrap gap-1'>
          {podProblems(c).map((problem) => (
            <AdminToneTag key={problem.label} problem={problem} />
          ))}
        </div>
      </TableCell>
      <TableCell className='text-right'>
        <AdminCount value={c.connections_active} />
      </TableCell>
      <TableCell className='text-right tabular-nums'>
        <AdminCount value={c.queries_active} />
        <span className='text-subtle-foreground'> / {formatCount(c.max_concurrent_queries)}</span>
      </TableCell>
      <TableCell className='text-right tabular-nums'>
        {c.instances_resident === null ? (
          "—"
        ) : (
          <>
            <AdminCount value={c.instances_resident} />
            {c.max_instances === null ? null : (
              <span className='text-subtle-foreground'> / {formatCount(c.max_instances)}</span>
            )}
          </>
        )}
      </TableCell>
      <TableCell className='text-right tabular-nums'>
        {c.long_write_lock_holds === null ? (
          "—"
        ) : (
          <>
            <AdminCount value={c.long_write_lock_holds} />
            <span className='text-subtle-foreground'>
              {" "}
              / {formatCount(c.write_lock_holds ?? 0)}
            </span>
          </>
        )}
      </TableCell>
      <TableCell className='text-right tabular-nums'>
        <AdminCount value={c.queries_failed + c.queries_timed_out} />
        <span className='text-subtle-foreground'> / {formatCount(c.queries_total)}</span>
      </TableCell>
      <TableCell className='font-mono text-muted-foreground'>{c.version}</TableCell>
      <TableCell className='text-muted-foreground tabular-nums'>
        {formatDuration(c.uptime_secs * 1000)}
      </TableCell>
    </TableRow>
  );
};
