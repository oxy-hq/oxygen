import { CaretDownIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { card } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import type { MonitorTenant } from "@/services/api/airhouseMonitor";
import { AdminInfo } from "../../../components/AdminInfo";
import { gridTemplate, type SortKey, type TenantColumn } from "../../tenantsModel";
import { TenantCell } from "./TenantCell";

const HEADER =
  "whitespace-nowrap font-semibold text-xs text-subtle-foreground uppercase tracking-eyebrow";

const Header = ({
  column,
  sort,
  onSort
}: {
  column: TenantColumn;
  sort: SortKey | null;
  onSort: (key: SortKey) => void;
}) => {
  const sorted = column.sort !== undefined && column.sort === sort;
  return (
    <div
      className={cn("flex items-center gap-1", column.align === "right" && "justify-end", HEADER)}
      data-testid={`admin-airhouse-monitor-tenants-header-${column.id}`}
    >
      {column.sort ? (
        <button
          type='button'
          onClick={() => onSort(column.sort as SortKey)}
          aria-pressed={sorted}
          className={cn(
            "flex items-center gap-1 uppercase tracking-eyebrow hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
            sorted && "text-foreground"
          )}
        >
          {column.label}
          {sorted ? <CaretDownIcon className='size-3' aria-hidden /> : null}
        </button>
      ) : (
        <span>{column.label}</span>
      )}
      {column.info ? <AdminInfo>{column.info}</AdminInfo> : null}
    </div>
  );
};

/**
 * One grid container holds the header and every row, which are `subgrid` children of
 * it. Rows are links (so cmd-click and copy link work), which rules out a `<table>`;
 * a template string repeated per row would size each row's columns on its own, and the
 * numbers would not line up. jsdom does not lay out grids: check the columns in a browser.
 */
export const TenantsTable = ({
  tenants,
  columns,
  sort,
  onSort
}: {
  tenants: MonitorTenant[];
  columns: TenantColumn[];
  sort: SortKey | null;
  onSort: (key: SortKey) => void;
}) => (
  <div className={cn(card, "overflow-x-auto")} data-testid='admin-airhouse-monitor-tenants-table'>
    <div className='grid' style={{ gridTemplateColumns: gridTemplate(columns) }}>
      <div className='col-span-full grid grid-cols-subgrid items-center gap-x-3 border-border-subtle border-b px-4 py-2'>
        {columns.map((column) => (
          <Header key={column.id} column={column} sort={sort} onSort={onSort} />
        ))}
      </div>
      {tenants.map((tenant) => (
        <Link
          key={tenant.tenant_id}
          to={ROUTES.ADMIN.AIRHOUSE_STATS_TENANT(tenant.tenant_id)}
          data-testid={`admin-airhouse-monitor-tenant-${tenant.tenant_id}`}
          className='col-span-full grid grid-cols-subgrid items-center gap-x-3 border-border-subtle border-b px-4 py-2 text-xs whitespace-nowrap transition-colors last:border-b-0 hover:bg-row-hover focus-visible:bg-row-hover focus-visible:outline-none'
        >
          {columns.map((column) => (
            <div
              key={column.id}
              className={cn("min-w-0", column.align === "right" && "text-right")}
            >
              <TenantCell id={column.id} tenant={tenant} />
            </div>
          ))}
        </Link>
      ))}
    </div>
  </div>
);
