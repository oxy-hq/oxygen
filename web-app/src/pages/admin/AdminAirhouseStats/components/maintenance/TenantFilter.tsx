import type { TenantOption } from "../../maintenanceModel";

/** A tenant picker. The choice is the URL's `?tenant=`. */
export const TenantFilter = ({
  options,
  value,
  onChange
}: {
  options: TenantOption[];
  value: string | null;
  onChange: (tenantId: string | null) => void;
}) => (
  <label className='flex items-center gap-2 text-muted-foreground text-xs'>
    <span>Tenant</span>
    <select
      value={value ?? ""}
      onChange={(event) => onChange(event.target.value || null)}
      data-testid='admin-airhouse-monitor-maintenance-tenant'
      className='h-8 max-w-64 border border-border-subtle bg-background px-2 text-foreground text-xs focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
    >
      <option value=''>All tenants</option>
      {options.map((option) => (
        <option key={option.id} value={option.id}>
          {option.label}
        </option>
      ))}
    </select>
  </label>
);
