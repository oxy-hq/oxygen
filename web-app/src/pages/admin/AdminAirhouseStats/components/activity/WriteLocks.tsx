import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import type { WriteLock } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { ADMIN_TONE } from "../../../components/adminTone";
import { lockIsLong, optionalDuration } from "../../activityModel";
import { formatDuration } from "../../format";
import { MonitorSection, MonitorTableBox } from "../MonitorSection";
import { TenantLink } from "../TenantLink";

const WRITE_LOCK_INFO =
  "A tenant's writers take turns: one write lock per tenant. A transaction that holds it and does nothing, shown as idle in transaction, makes every other writer to that tenant wait. A custom-app function times out after 60 seconds.";

/** The tenants whose write lock is held now, longest first. Always the top of the page. */
export const WriteLocks = ({ locks }: { locks: WriteLock[] }) => (
  <MonitorSection id='write-locks' title='Write locks held now' info={WRITE_LOCK_INFO}>
    {locks.length === 0 ? (
      <p className='text-xs' data-testid='admin-airhouse-monitor-write-locks-empty'>
        No write lock is held.
      </p>
    ) : (
      <MonitorTableBox>
        <Table className='text-xs' data-testid='admin-airhouse-monitor-write-locks'>
          <TableHeader>
            <TableRow className={ADMIN_HEADER_ROW_CLASS}>
              <AdminTh>Tenant</AdminTh>
              <AdminTh align='right'>Held for</AdminTh>
              <AdminTh>Holder</AdminTh>
              <AdminTh align='right'>Writers waiting</AdminTh>
              <AdminTh align='right'>Longest wait</AdminTh>
              <AdminTh>Pod</AdminTh>
            </TableRow>
          </TableHeader>
          <TableBody>
            {locks.map((lock) => (
              <TableRow
                key={`${lock.pod}-${lock.tenant_id}`}
                className='border-border-subtle hover:bg-transparent'
                data-testid={`admin-airhouse-monitor-write-lock-${lock.tenant_id}`}
              >
                <TableCell>
                  <TenantLink tenant={lock} />
                </TableCell>
                <TableCell
                  data-testid={`admin-airhouse-monitor-write-lock-${lock.tenant_id}-held`}
                  className={cn(
                    "text-right tabular-nums",
                    lockIsLong(lock) && cn("font-medium", ADMIN_TONE.danger.text)
                  )}
                >
                  {formatDuration(lock.held_ms)}
                </TableCell>
                <TableCell>
                  <span className='flex flex-wrap items-center gap-1.5'>
                    {lock.holder.user ?? "—"}
                    {lock.holder.idle ? (
                      <AdminToneTag problem={{ label: "idle in transaction", tone: "warn" }} />
                    ) : null}
                  </span>
                </TableCell>
                <TableCell className='text-right'>
                  <AdminCount value={lock.waiting} />
                </TableCell>
                <TableCell className='text-right tabular-nums'>
                  {optionalDuration(lock.longest_wait_ms)}
                </TableCell>
                <TableCell className='font-mono text-muted-foreground'>{lock.pod}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </MonitorTableBox>
    )}
  </MonitorSection>
);
