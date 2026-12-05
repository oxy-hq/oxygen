import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { TenantSchema } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { formatBytes } from "../../format";
import { MonitorTableBox } from "../MonitorSection";

/** One row per schema. Drawn only for a tenant that has more than one. */
export const TenantSchemas = ({ schemas }: { schemas: TenantSchema[] }) => (
  <MonitorTableBox>
    <Table className='text-xs' data-testid='admin-airhouse-monitor-schemas'>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <AdminTh>Schema</AdminTh>
          <AdminTh align='right'>Tables</AdminTh>
          <AdminTh align='right'>Stored</AdminTh>
          <AdminTh align='right'>Rows</AdminTh>
          <AdminTh align='right'>Files</AdminTh>
          <AdminTh align='right'>Writes 24 h</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {schemas.map((s) => (
          <TableRow
            key={s.schema}
            className='border-border-subtle hover:bg-transparent'
            data-testid={`admin-airhouse-monitor-schema-${s.schema}`}
          >
            <TableCell className='font-medium font-mono'>{s.schema}</TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.tables} />
            </TableCell>
            <TableCell className='text-right tabular-nums'>{formatBytes(s.bytes)}</TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.rows} />
            </TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.live_files} />
            </TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.writes_24h} />
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  </MonitorTableBox>
);
