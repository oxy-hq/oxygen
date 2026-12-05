import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { CompactionEvent, TenantNames } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { relativeTime } from "../../../utils";
import { MonitorTableBox } from "../MonitorSection";
import { TenantCell, TenantHeader } from "../TenantCells";

type Row = CompactionEvent | (CompactionEvent & TenantNames);

/**
 * File sets the compactor has stopped trying to merge, with its reason. These files
 * stay small until someone rewrites the table.
 */
export const EventsTable = ({ events, showTenant }: { events: Row[]; showTenant: boolean }) => (
  <MonitorTableBox>
    <Table className='text-xs' data-testid='admin-airhouse-monitor-events'>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <TenantHeader show={showTenant} />
          <AdminTh align='right'>Table id</AdminTh>
          <AdminTh align='right'>Files</AdminTh>
          <AdminTh>Why</AdminTh>
          <AdminTh align='right'>Times seen</AdminTh>
          <AdminTh>First seen</AdminTh>
          <AdminTh>Last seen</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {events.map((event) => (
          <TableRow
            key={`${"tenant_id" in event ? event.tenant_id : ""}-${event.table_id}-${event.first_seen}-${event.detail}`}
            className='border-border-subtle hover:bg-transparent'
            data-testid='admin-airhouse-monitor-event'
          >
            <TenantCell row={event} show={showTenant} />
            <TableCell className='text-right font-mono'>{event.table_id}</TableCell>
            <TableCell className='text-right'>
              <AdminCount value={event.files} />
            </TableCell>
            <TableCell className='max-w-md whitespace-normal break-words text-muted-foreground'>
              {event.detail}
            </TableCell>
            <TableCell className='text-right'>
              <AdminCount value={event.seen_count} />
            </TableCell>
            <TableCell className='tabular-nums'>{relativeTime(event.first_seen)}</TableCell>
            <TableCell className='tabular-nums'>{relativeTime(event.last_seen)}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  </MonitorTableBox>
);
