import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Input } from "@/components/ui/shadcn/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import type { WorkspaceStatusId } from "@/services/api/adminTenants";

/** The URL parameters the workspace directory filters on. */
export const WORKSPACE_FILTER_KEYS = ["search", "status"] as const;
type FilterKey = (typeof WORKSPACE_FILTER_KEYS)[number];

type StatusFilter = "all" | WorkspaceStatusId;

/**
 * The directory's search and status filter. Both write the URL
 * (`useAdminListParams`); "all" and an empty search remove their parameter.
 */
export function WorkspaceFilters({
  filters,
  setFilter
}: {
  filters: Partial<Record<FilterKey, string>>;
  setFilter: (key: FilterKey, value: string | undefined) => void;
}) {
  const status = (filters.status as StatusFilter | undefined) ?? "all";
  // Typed locally; the list re-queries on submit, not per keystroke.
  const [searchInput, setSearchInput] = useState(filters.search ?? "");
  return (
    <div className='flex min-w-0 flex-1 basis-72 items-center gap-3'>
      <form
        className='relative min-w-0 flex-1 sm:max-w-sm'
        onSubmit={(e) => {
          e.preventDefault();
          setFilter("search", searchInput.trim() || undefined);
        }}
      >
        <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-4 -translate-y-1/2 text-muted-foreground' />
        <Input
          value={searchInput}
          onChange={(e) => setSearchInput(e.target.value)}
          placeholder='Search by workspace name'
          className='pl-8'
        />
      </form>

      <Select
        value={status}
        onValueChange={(v) => setFilter("status", v === "all" ? undefined : v)}
      >
        <SelectTrigger className='w-36 shrink-0'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value='all'>All statuses</SelectItem>
          <SelectItem value='ready'>Ready</SelectItem>
          <SelectItem value='cloning'>Cloning</SelectItem>
          <SelectItem value='failed'>Failed</SelectItem>
          <SelectItem value='not_oxy_project'>Not Oxy project</SelectItem>
        </SelectContent>
      </Select>
    </div>
  );
}
