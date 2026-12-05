import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { TenantUsage } from "@/services/api/airhouseStats";
import { AdminCount } from "../../../components/AdminCount";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { formatBytes } from "../../format";

/** The busiest table of a schema, as a cell reads it. */
function busiestTable(usage: TenantUsage, schema: string): string {
  const table = usage.top_tables.find((row) => row.schema === schema);
  if (!table) return "—";
  return table.upserting ? `${table.table} (updates or deletes)` : table.table;
}

/**
 * Who writes to a tenant: its schemas, busiest first. A schema is one writer
 * in practice (a pipeline, the cameras, one custom app), and writers to one
 * tenant take turns on its write lock.
 */
export const TenantSchemas = ({ tenantId, usage }: { tenantId: string; usage: TenantUsage }) => {
  if (usage.schemas.length === 0) return null;
  return (
    <Table className='text-xs' data-testid={`admin-airhouse-stats-schemas-${tenantId}`}>
      <TableHeader>
        <TableRow className={ADMIN_HEADER_ROW_CLASS}>
          <AdminTh>Schema</AdminTh>
          <AdminTh align='right'>Writes, 24 h</AdminTh>
          <AdminTh align='right'>Tables</AdminTh>
          <AdminTh align='right'>Stored</AdminTh>
          <AdminTh align='right'>Files</AdminTh>
          <AdminTh>Busiest table</AdminTh>
        </TableRow>
      </TableHeader>
      <TableBody>
        {usage.schemas.map((s) => (
          <TableRow key={s.schema} className='border-border-subtle hover:bg-transparent'>
            <TableCell className='font-mono'>{s.schema}</TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.writes_24h} />
            </TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.tables} />
            </TableCell>
            <TableCell className='text-right tabular-nums'>{formatBytes(s.bytes)}</TableCell>
            <TableCell className='text-right'>
              <AdminCount value={s.live_files} />
            </TableCell>
            <TableCell className='font-mono text-muted-foreground'>
              {busiestTable(usage, s.schema)}
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
};
