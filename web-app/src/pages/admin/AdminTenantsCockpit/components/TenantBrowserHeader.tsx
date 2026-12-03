import {
  ListBulletsIcon,
  MagnifyingGlassIcon,
  TreeStructureIcon,
  XIcon
} from "@phosphor-icons/react";
import { Input } from "@/components/ui/shadcn/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/shadcn/tooltip";
import { useAdminPartners } from "@/hooks/api/adminPartners";
import { useAdminOrgPages, useAdminOrgSummary } from "@/hooks/api/adminTenants/useAdminOrgs";
import { cn } from "@/libs/shadcn/utils";
import { AdminPageBar } from "@/pages/admin/components/AdminPageBar";
import { countOf } from "@/pages/admin/utils";
import {
  type FilterChip,
  orgFilterChips,
  orgFleetSummary,
  TENANT_TYPES,
  USER_FILTERS
} from "../tenantBrowserModel";
import { useDebounced } from "../useDebounced";
import type { TenantSelectionActions } from "../useTenantSelection";
import CreateOrgDialog from "./CreateOrgDialog";

/**
 * The browser's one bar: what the list holds, the chips that narrow it, the filter box,
 * and the two things the columns cannot do — create an org and open the relationship map.
 * Part of the top bar when it has room (`AdminPageBar`).
 *
 * It carries no tenant's name and no tenant action. The old header turned into the open
 * org's header (a switcher, its counts, its last activity) — a second copy of the
 * Organizations column and of the org page's own header, forty pixels apart.
 */
export const TenantBrowserHeader = ({ selection }: { selection: TenantSelectionActions }) => {
  const isMap = selection.view === "map";
  return (
    <AdminPageBar
      summary={
        <div className='flex min-w-0 items-center' data-testid='admin-tenants-summary'>
          {isMap ? "Who manages whom: partners, their clients, and every direct org" : null}
          {!isMap && selection.type === "orgs" && <OrgsSummary selection={selection} />}
          {!isMap && selection.type === "users" && (
            <Chips
              type='users'
              chips={USER_FILTERS.map((f) => ({ ...f, count: null }))}
              active={selection.filter}
              onChange={selection.setFilter}
            />
          )}
        </div>
      }
      data-testid='admin-tenants-header'
    >
      {!isMap && <FilterBox selection={selection} />}
      {!isMap && selection.type === "orgs" && (
        <CreateOrgDialog onCreated={(id) => selection.selectEntity(id, "pointer")} />
      )}
      <MapToggle isMap={isMap} onToggle={() => selection.setView(isMap ? "list" : "map")} />
    </AdminPageBar>
  );
};

/** `36 organizations · 2 partner-managed`, the chips, and a partner filter when set. */
const OrgsSummary = ({ selection }: { selection: TenantSelectionActions }) => {
  // Counted by the server, over the whole directory: the browser holds only the pages
  // its column has scrolled through, so it can no longer count them itself.
  const counts = useAdminOrgSummary();
  const partners = useAdminPartners();
  // A partner the filter box matched, which the Organizations column does not list.
  const search = useDebounced(selection.query.trim());
  const partnerHits = useAdminOrgPages({ kind: "partners", search }, { enabled: Boolean(search) });
  if (!counts.data) return null;
  const summary = orgFleetSummary(counts.data);
  const partnerName = partners.data?.find((p) => p.org_id === selection.partner)?.name;
  const alsoPartners = search ? (partnerHits.data?.pages[0] ?? []) : [];
  return (
    <div className='flex min-w-0 items-center gap-3'>
      <span className='shrink-0'>{countOf(summary.total, "organization")}</span>
      <Chips
        type='orgs'
        chips={orgFilterChips(counts.data, selection.filter)}
        active={selection.filter}
        onChange={selection.setFilter}
      />
      {selection.partner && (
        <button
          type='button'
          onClick={() => selection.setPartner(null)}
          className='flex shrink-0 items-center gap-1 border border-border-strong bg-segment-selected px-1.5 py-0.5 text-foreground text-xs'
          data-testid='admin-tenants-partner-filter'
        >
          Managed by {partnerName ?? "partner"}
          <XIcon className='size-3' aria-label='clear partner filter' />
        </button>
      )}
      {/* A partner is not in this list, so a search for one looks like it was deleted.
          Point at where it is instead. */}
      {alsoPartners.length > 0 && (
        <button
          type='button'
          onClick={() => selection.focus("partners", alsoPartners[0].id)}
          className='shrink-0 underline-offset-2 hover:text-foreground hover:underline'
          data-testid='admin-tenants-also-partner'
        >
          {alsoPartners[0].name} is under Partners
        </button>
      )}
    </div>
  );
};

/** The narrowing chips. `count: null` when the list is paged and a count would lie. */
const Chips = ({
  type,
  chips,
  active,
  onChange
}: {
  type: "orgs" | "users";
  chips: (Omit<FilterChip, "count" | "id"> & { id: string; count: number | null })[];
  active: string | null;
  onChange: (next: string | null) => void;
}) => {
  if (chips.length === 0) return null;
  return (
    <fieldset
      className='m-0 flex shrink-0 items-center gap-1 border-0 p-0'
      aria-label='Filter list'
    >
      {chips.map((chip) => {
        const on = chip.id === active;
        return (
          <button
            key={chip.id}
            type='button'
            title={chip.hint}
            aria-pressed={on}
            onClick={() => onChange(on ? null : chip.id)}
            data-testid={`admin-tenants-filter-${type}-${chip.id}`}
            className={cn(
              "border px-1.5 py-0.5 font-medium text-xs transition-colors",
              on
                ? "border-border-strong bg-segment-selected text-foreground"
                : "border-border-subtle bg-field text-dim-foreground hover:bg-row-hover hover:text-foreground"
            )}
          >
            {chip.label}
            {chip.count !== null && (
              <span className='ml-1 tabular-nums text-subtle-foreground'>{chip.count}</span>
            )}
          </button>
        );
      })}
    </fieldset>
  );
};

const FilterBox = ({ selection }: { selection: TenantSelectionActions }) => {
  const noun = TENANT_TYPES.find((t) => t.id === selection.type)?.noun ?? "tenants";
  return (
    <div className='relative w-56 shrink-0'>
      <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3 -translate-y-1/2 text-muted-foreground' />
      <Input
        className='h-7 pl-7 text-xs'
        placeholder={`Filter ${noun}…`}
        value={selection.query}
        onChange={(e) => selection.setQuery(e.target.value)}
        data-testid='admin-tenants-filter'
      />
    </div>
  );
};

const MapToggle = ({ isMap, onToggle }: { isMap: boolean; onToggle: () => void }) => (
  <Tooltip>
    <TooltipTrigger asChild>
      <button
        type='button'
        data-testid={isMap ? "tenant-view-list" : "tenant-view-map"}
        aria-label={isMap ? "Back to the list" : "Relationship map"}
        onClick={onToggle}
        className={cn(
          "flex size-7 shrink-0 items-center justify-center text-muted-foreground transition-colors hover:bg-muted/60 hover:text-foreground",
          isMap && "bg-muted text-foreground"
        )}
      >
        {isMap ? <ListBulletsIcon className='size-4' /> : <TreeStructureIcon className='size-4' />}
      </button>
    </TooltipTrigger>
    <TooltipContent>{isMap ? "Back to the list" : "Relationship map"}</TooltipContent>
  </Tooltip>
);
