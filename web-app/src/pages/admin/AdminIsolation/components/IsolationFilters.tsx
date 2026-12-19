import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";

/** The URL parameters the isolated runs filter on. */
export const ISOLATION_FILTER_KEYS = ["kind", "status"] as const;
type FilterKey = (typeof ISOLATION_FILTER_KEYS)[number];

/** Kind and status. Both write the URL; "all" removes the parameter. */
export function IsolationFilters({
  filters,
  setFilter
}: {
  filters: Partial<Record<FilterKey, string>>;
  setFilter: (key: FilterKey, value: string | undefined) => void;
}) {
  return (
    <div className='flex items-center gap-2'>
      <Select
        value={filters.kind ?? "all"}
        onValueChange={(v) => setFilter("kind", v === "all" ? undefined : v)}
      >
        <SelectTrigger className='h-8 w-36' data-testid='admin-isolation-filter-kind'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value='all'>All kinds</SelectItem>
          <SelectItem value='isolation_agent'>Claude CLI</SelectItem>
          <SelectItem value='isolation_probe'>Probe</SelectItem>
        </SelectContent>
      </Select>
      <Select
        value={filters.status ?? "all"}
        onValueChange={(v) => setFilter("status", v === "all" ? undefined : v)}
      >
        <SelectTrigger className='h-8 w-32' data-testid='admin-isolation-filter-status'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value='all'>All statuses</SelectItem>
          <SelectItem value='failed'>Failed</SelectItem>
          <SelectItem value='done'>Done</SelectItem>
          <SelectItem value='running'>Running</SelectItem>
        </SelectContent>
      </Select>
    </div>
  );
}
