import { TableIcon } from "@phosphor-icons/react";
import { Table, TableBody, TableCell, TableHeader, TableRow } from "@/components/ui/shadcn/table";
import type { TenantTable } from "@/services/api/airhouseMonitor";
import { AdminCount } from "../../../components/AdminCount";
import { AdminEmptyState } from "../../../components/AdminEmptyState";
import { ADMIN_HEADER_ROW_CLASS, AdminTh } from "../../../components/AdminTable";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { formatBytes } from "../../format";
import { ExpandableText } from "../ExpandableText";
import { MonitorTableBox } from "../MonitorSection";

const TableRowView = ({ table }: { table: TenantTable }) => (
  <TableRow
    key={table.table_id}
    className='border-border-subtle hover:bg-transparent'
    data-testid={`admin-airhouse-monitor-table-${table.schema}.${table.table}`}
  >
    <TableCell className='align-top'>
      <span className='font-medium font-mono'>
        {table.schema}.{table.table}
      </span>
      {table.upserting ? (
        <span className='ml-2 inline-block'>
          <AdminToneTag
            problem={{ label: "upsert", tone: "warn" }}
            title='Writes by upsert, which rewrites files'
          />
        </span>
      ) : null}
    </TableCell>
    <TableCell className='text-right tabular-nums align-top'>{formatBytes(table.bytes)}</TableCell>
    <TableCell className='text-right align-top'>
      <AdminCount value={table.rows} />
    </TableCell>
    <TableCell className='text-right align-top'>
      <AdminCount value={table.live_files} />
    </TableCell>
    <TableCell className='text-right tabular-nums align-top'>
      {table.live_files > 0 ? formatBytes(table.avg_file_bytes) : "—"}
    </TableCell>
    <TableCell className='text-right align-top'>
      <AdminCount value={table.writes_24h} />
    </TableCell>
    <TableCell className='min-w-48 max-w-md whitespace-normal align-top'>
      {table.reasons.length > 0 ? (
        <ExpandableText text={table.reasons.join("; ")} />
      ) : (
        <span className='text-subtle-foreground'>{table.tier ? "" : "—"}</span>
      )}
    </TableCell>
  </TableRow>
);

/** One tenant's tables, with what Airhouse says is wrong with each. */
export const TenantTables = ({ tables }: { tables: TenantTable[] }) =>
  tables.length === 0 ? (
    <AdminEmptyState
      size='inline'
      icon={TableIcon}
      title='No tables.'
      data-testid='admin-airhouse-monitor-tables-empty'
    />
  ) : (
    <MonitorTableBox>
      <Table className='text-xs' data-testid='admin-airhouse-monitor-tables'>
        <TableHeader>
          <TableRow className={ADMIN_HEADER_ROW_CLASS}>
            <AdminTh>Table</AdminTh>
            <AdminTh align='right'>Stored</AdminTh>
            <AdminTh align='right'>Rows</AdminTh>
            <AdminTh align='right'>Files</AdminTh>
            <AdminTh align='right'>Avg file</AdminTh>
            <AdminTh align='right'>Writes 24 h</AdminTh>
            <AdminTh>Health</AdminTh>
          </TableRow>
        </TableHeader>
        <TableBody>
          {tables.map((table) => (
            <TableRowView key={table.table_id} table={table} />
          ))}
        </TableBody>
      </Table>
    </MonitorTableBox>
  );
