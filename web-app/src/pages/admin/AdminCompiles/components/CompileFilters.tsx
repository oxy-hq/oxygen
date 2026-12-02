import { ListBulletsIcon, MagnifyingGlassIcon, StackIcon } from "@phosphor-icons/react";

import { Input } from "@/components/ui/shadcn/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/shadcn/toggle-group";
import type { CompileView } from "../useCompilesSelection";

const STATUSES = ["", "compiling", "ready", "failed"] as const;

/**
 * The search and status filter, in the page's one-line bar. They narrow the Workspaces
 * column and the overview together, which is why they sit above both rather than inside
 * the overview. The search is free text over name, path and id for workspaces; the flat
 * revision list can only filter by an exact workspace UUID.
 */
export const CompileSearch = ({
  query,
  onQueryChange,
  status,
  onStatusChange
}: {
  query: string;
  onQueryChange: (v: string) => void;
  status: string;
  onStatusChange: (v: string) => void;
}) => (
  <>
    <div className='relative w-56 shrink-0'>
      <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3 -translate-y-1/2 text-muted-foreground' />
      <Input
        placeholder='Name, path or ID…'
        value={query}
        onChange={(e) => onQueryChange(e.target.value)}
        className='h-7 pl-7 text-xs'
        aria-label='Search compiles'
        data-testid='admin-compiles-filter'
      />
    </div>
    <select
      value={status}
      onChange={(e) => onStatusChange(e.target.value)}
      className='h-7 shrink-0 border border-input bg-background px-2 text-xs'
      aria-label='Status filter'
      data-testid='admin-compiles-status-filter'
    >
      {STATUSES.map((s) => (
        <option key={s || "any"} value={s}>
          {s || "any status"}
        </option>
      ))}
    </select>
  </>
);

/**
 * "By workspace | All revisions" over the overview table. Not a tab over two object
 * types: the same compiles at two grains, the second being the fleet-wide timeline that
 * the per-workspace column cannot show.
 */
export const CompileViewToggle = ({
  view,
  onViewChange,
  totalLabel
}: {
  view: CompileView;
  onViewChange: (v: CompileView) => void;
  totalLabel: string;
}) => (
  <div className='flex flex-wrap items-center justify-between gap-2'>
    <ToggleGroup
      type='single'
      size='sm'
      value={view}
      onValueChange={(v) => v && onViewChange(v as CompileView)}
      className='gap-0 border border-border/60 bg-card p-0.5'
    >
      <ToggleGroupItem
        value='workspace'
        aria-label='By workspace'
        className='h-7 gap-1.5 px-2.5 text-xs data-[state=on]:bg-muted'
      >
        <StackIcon className='size-3.5' />
        By workspace
      </ToggleGroupItem>
      <ToggleGroupItem
        value='revisions'
        aria-label='All revisions'
        className='h-7 gap-1.5 px-2.5 text-xs data-[state=on]:bg-muted'
      >
        <ListBulletsIcon className='size-3.5' />
        All revisions
      </ToggleGroupItem>
    </ToggleGroup>
    <span className='font-medium text-2xs text-muted-foreground tabular-nums'>{totalLabel}</span>
  </div>
);
