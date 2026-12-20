import { ArrowUpIcon, LockIcon } from "@phosphor-icons/react";
import { memo, type ReactNode, type SyntheticEvent, useState } from "react";
import { createPortal } from "react-dom";
import { Link } from "react-router-dom";
import { identityText } from "@/components/appAccess/audience";
import { card, eyebrow } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import type { OrgRoleMap, OrgRoleMapApp, OrgRoleMapPerson } from "@/services/api/adminTenants";
import { AdminCount } from "../../../../components/AdminCount";
import { orgRoleKind, RoleBadge } from "../../../../components/RoleBadge";
import { RoleGlyph } from "./RoleGlyph";
import {
  cellOf,
  cellSummary,
  reasonLines,
  roleWord,
  teamNames,
  workspaceRole
} from "./roleMapModel";

/** The cell under the pointer, and where its card hangs. */
interface Hovered {
  person: string;
  app: string;
  x: number;
  /** Where the card hangs from: under the cell, or over it near the window's foot. */
  y: number;
  above: boolean;
}

/** Room the card needs under a cell before it is drawn over the cell instead. */
const CARD_ROOM = 140;

const HEAD = cn(
  eyebrow,
  "sticky top-0 z-20 border-border-subtle border-b bg-card px-2 pb-2 text-left"
);
const CELL = "h-10 border-border-subtle border-b px-2 text-left font-normal";
/** The person column stays put while the apps scroll under it. */
const PINNED = "sticky left-0 z-10 border-border-subtle border-r bg-card";

/** The same cell, in the same place: nothing to draw again. */
const sameSpot = (a: Hovered | null, b: Hovered | null): boolean =>
  a === b ||
  (a !== null &&
    b !== null &&
    a.person === b.person &&
    a.app === b.app &&
    a.x === b.x &&
    a.y === b.y &&
    a.above === b.above);

/**
 * Who holds what: a row per person, then their org role, their workspace role, their
 * teams, and one narrow column per app.
 *
 * A real table, so a column is one column and the header pins by itself. A cell is a
 * mark, and the reason is one hover away in a single card, rather than a tooltip per
 * cell: an org of 100 people and 100 apps is 10,000 cells.
 */
export const RoleMatrix = ({
  map,
  people,
  orgSlug,
  memberHref
}: {
  map: OrgRoleMap;
  people: OrgRoleMapPerson[];
  orgSlug: string;
  memberHref: (userId: string) => string;
}) => (
  <HoverLayer map={map}>
    <table
      aria-label='Roles by person and app'
      className='w-max min-w-full border-separate border-spacing-0 text-xs'
    >
      <thead>
        <HeaderRow apps={map.apps} orgSlug={orgSlug} />
      </thead>
      <tbody>
        {people.map((person) => (
          <PersonRow key={person.user_id} person={person} map={map} memberHref={memberHref} />
        ))}
      </tbody>
    </table>
  </HoverLayer>
);

/**
 * The scrolling box, and the card for the cell under the pointer or the focus.
 *
 * The hover state lives here and the table arrives as `children`, so moving the card
 * draws the card and nothing else: the table is the parent's element, unchanged, and
 * React skips it. `mouseover` fires for every element the pointer enters, several per
 * cell, so an event that names the cell already shown changes nothing.
 */
const HoverLayer = ({ map, children }: { map: OrgRoleMap; children: ReactNode }) => {
  const [hovered, setHovered] = useState<Hovered | null>(null);
  const show = (next: Hovered | null) => setHovered((prev) => (sameSpot(prev, next) ? prev : next));

  const reveal = (event: SyntheticEvent<HTMLDivElement>) => {
    const target = event.target instanceof Element ? event.target.closest("[data-app]") : null;
    if (!(target instanceof HTMLElement)) {
      show(null);
      return;
    }
    const rect = target.getBoundingClientRect();
    const above = rect.bottom + CARD_ROOM > window.innerHeight;
    show({
      person: target.dataset.person ?? "",
      app: target.dataset.app ?? "",
      x: rect.left + rect.width / 2,
      y: above ? window.innerHeight - rect.top : rect.bottom,
      above
    });
  };
  const hide = () => show(null);

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the pointer and the focus only reveal a card whose text every cell already carries as its label.
    <div
      className={cn(card, "max-h-[70vh] overflow-auto")}
      onMouseOver={reveal}
      onMouseLeave={hide}
      onFocus={reveal}
      onBlur={hide}
      data-testid='admin-org-roles-matrix'
    >
      {children}
      <HoverCard hovered={hovered} map={map} />
    </div>
  );
};

const HeaderRow = memo(({ apps, orgSlug }: { apps: OrgRoleMapApp[]; orgSlug: string }) => (
  <tr>
    <th scope='col' className={cn(HEAD, PINNED, "z-30 w-56 min-w-48 align-bottom")}>
      Person
    </th>
    <th scope='col' className={cn(HEAD, "w-28 align-bottom")}>
      Org
    </th>
    <th scope='col' className={cn(HEAD, "w-24 align-bottom")}>
      Workspace
    </th>
    <th scope='col' className={cn(HEAD, "w-16 align-bottom")}>
      Teams
    </th>
    {apps.map((app) => (
      <th key={app.id} scope='col' className={cn(HEAD, "w-9 min-w-9 px-0 align-bottom")}>
        <span className='flex flex-col items-center justify-end gap-1 pt-2'>
          <Link
            to={`${ROUTES.ADMIN.CUSTOMER_APPS}/${orgSlug}/${app.slug}`}
            title={`${app.name} · ${app.visibility === "members" ? "restricted" : "everyone in the org"}`}
            className='max-h-36 rotate-180 truncate font-medium text-foreground normal-case tracking-normal hover:underline'
            style={{ writingMode: "vertical-rl" }}
            data-testid={`admin-org-roles-app-${app.slug}`}
          >
            {app.name}
          </Link>
          {app.visibility === "members" ? (
            <LockIcon className='size-3 shrink-0' aria-label='Restricted' />
          ) : (
            <span className='size-3 shrink-0' aria-hidden />
          )}
        </span>
      </th>
    ))}
    {/* Takes the width the columns leave, so the marks stay in narrow columns. */}
    <td className={cn(HEAD, "w-full")} />
  </tr>
));
HeaderRow.displayName = "HeaderRow";

/** Memoised: a row is drawn again only when its person, the map or the link changes. */
const PersonRow = memo(function PersonRow({
  person,
  map,
  memberHref
}: {
  person: OrgRoleMapPerson;
  map: OrgRoleMap;
  memberHref: (userId: string) => string;
}) {
  const workspace = workspaceRole(person);
  const teams = teamNames(person, map.teams);
  return (
    <tr data-testid={`admin-org-roles-row-${person.user_id}`}>
      <th scope='row' className={cn(CELL, PINNED, "max-w-64")}>
        <Link to={memberHref(person.user_id)} className='block min-w-0 hover:underline'>
          <span className='block truncate font-medium text-foreground'>{person.name}</span>
          <span className='block truncate text-subtle-foreground'>{identityText(person)}</span>
        </Link>
      </th>
      <td className={CELL}>
        {person.org_role ? (
          <RoleBadge kind={orgRoleKind(person.org_role)} />
        ) : (
          <span className='text-subtle-foreground'>Crew</span>
        )}
      </td>
      <td className={CELL}>
        {workspace ? (
          <span className='inline-flex items-center gap-1'>
            {workspace.label}
            {workspace.raised ? (
              <span title='Raised on the workspace'>
                <ArrowUpIcon className='size-3' aria-label='Raised on the workspace' />
              </span>
            ) : null}
          </span>
        ) : (
          <span className='text-subtle-foreground'>—</span>
        )}
      </td>
      <td className={CELL} title={teams.join(", ") || undefined}>
        <AdminCount value={teams.length} />
      </td>
      {map.apps.map((app) => {
        const cell = cellOf(person, app);
        return (
          <td
            key={app.id}
            aria-label={cellSummary(person, app, cell)}
            data-person={person.user_id}
            data-app={app.id}
            data-testid={`admin-org-roles-cell-${person.user_id}-${app.slug}`}
            className={cn(CELL, "px-0 hover:bg-row-hover")}
          >
            <span className='flex items-center justify-center'>
              <RoleGlyph held={cell.role} granted={cell.granted} />
            </span>
          </td>
        );
      })}
      <td className={CELL} />
    </tr>
  );
});

/** The one card: who, which app, the role, and every reason. */
const HoverCard = ({ hovered, map }: { hovered: Hovered | null; map: OrgRoleMap }) => {
  if (!hovered) return null;
  const person = map.people.find((p) => p.user_id === hovered.person);
  const app = map.apps.find((a) => a.id === hovered.app);
  if (!person || !app) return null;
  const cell = cellOf(person, app);
  const lines = reasonLines(cell, person.org_role);
  return createPortal(
    <div
      role='tooltip'
      data-testid='admin-org-roles-card'
      className={cn(
        card,
        "-translate-x-1/2 pointer-events-none fixed z-50 max-w-xs px-3 py-2 text-xs shadow-md",
        hovered.above ? "mb-1.5" : "mt-1.5"
      )}
      style={
        hovered.above ? { left: hovered.x, bottom: hovered.y } : { left: hovered.x, top: hovered.y }
      }
    >
      <div className='text-subtle-foreground'>
        {person.name} · {app.name}
      </div>
      <div className='mt-1 flex items-center gap-1.5 font-medium text-foreground'>
        <RoleGlyph held={cell.role} granted={cell.granted} />
        {roleWord(cell.role)}
      </div>
      {lines.length > 0 ? (
        <ul className='mt-1 space-y-0.5 text-muted-foreground'>
          {lines.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      ) : null}
    </div>,
    document.body
  );
};
