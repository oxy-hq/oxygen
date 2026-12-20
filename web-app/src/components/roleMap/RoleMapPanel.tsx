import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import { countOf, formatCount } from "@/libs/utils/count";
import type { OrgRoleMap } from "@/types/accessControl";
import { RoleLegend } from "./RoleGlyph";
import { type RoleMapDoor, RoleMatrix } from "./RoleMatrix";
import { filterPeople, shownOf } from "./roleMapModel";

/** How many rows are drawn before "Show more": a cell per app per row adds up. */
const ROWS_STEP = 100;

/**
 * The map of an org with at least one person: a search box, what the marks mean, the
 * grid, and how much of the org it shows. Each door draws its own summary and its own
 * empty state around it.
 */
export const RoleMapPanel = ({ map, door }: { map: OrgRoleMap; door: RoleMapDoor }) => {
  const [query, setQuery] = useState("");
  const [limit, setLimit] = useState(ROWS_STEP);
  const matching = filterPeople(map.people, query);
  const shown = matching.slice(0, limit);

  return (
    <div className='space-y-3'>
      <div className='flex flex-wrap items-center justify-between gap-3'>
        <Input
          type='search'
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder='Find a person'
          aria-label='Find a person'
          className='w-56'
          data-testid={`${door.testId}-search`}
        />
        <RoleLegend data-testid={`${door.testId}-legend`} />
      </div>
      <RoleMatrix map={map} people={shown} door={door} />
      <div className='flex flex-wrap items-center gap-3 text-muted-foreground text-xs'>
        <span data-testid={`${door.testId}-count`}>
          {query.trim()
            ? `${countOf(matching.length, "match", "matches")} in ${formatCount(map.people.length)}`
            : `${shownOf(map.people.length, map.people_total)} people`}
          {" · "}
          {shownOf(map.apps.length, map.apps_total)} apps
        </span>
        {shown.length < matching.length ? (
          <Button
            variant='outline'
            size='sm'
            onClick={() => setLimit((n) => n + ROWS_STEP)}
            data-testid={`${door.testId}-more`}
          >
            Show {Math.min(ROWS_STEP, matching.length - shown.length)} more
          </Button>
        ) : null}
      </div>
    </div>
  );
};
