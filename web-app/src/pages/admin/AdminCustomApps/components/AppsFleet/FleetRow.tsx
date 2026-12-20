import { Link } from "react-router-dom";
import { cn } from "@/libs/shadcn/utils";
import type { AppHealthRow, AppStorageUsageRow, CustomApp } from "@/types/apps";
import { lifecycleVerdict } from "../../appStatus";
import type { FleetColumn } from "../../fleetColumns";
import { FleetCell } from "./FleetCells";

/**
 * One app in the fleet.
 *
 * The whole row is a link to that app's console, because the fleet's job is to hand an
 * operator to the app that needs them — not to be a place they work. The old table put
 * a kebab menu of eight actions on every row, which is how a list becomes a surface you
 * live in rather than pass through.
 *
 * Cells are rendered from the derived column set, so a column this deployment cannot
 * answer never reaches here. That is why there is no `—` fallback in most cells: an
 * absent value is a missing *column*, handled once, rather than a dash repeated per row.
 * The exception is a value that is genuinely per-app optional (one app has
 * `last_active_at`, another does not) — that dash is information.
 */
export const FleetRow = ({
  app,
  columns,
  health,
  storage
}: {
  app: CustomApp;
  columns: readonly FleetColumn[];
  health: AppHealthRow | undefined;
  storage: AppStorageUsageRow | undefined;
}) => {
  // The compact form of the same verdict the console header and the lifecycle card
  // state, from the same mapping. The fleet has no per-app availability read, so this
  // is the fleet-health answer; `null` health is "not known yet" and reads as the
  // publish fact alone, never a borrowed verdict.
  const verdict = lifecycleVerdict({
    published: !!app.published_at,
    verdict: app.verdict,
    health: health?.health,
    // Staff switched the app's functions off: the row says so, below a down or degraded one.
    paused: app.functions_paused
  });

  const data = { app, verdict, health, storage };

  return (
    <Link
      to={`/admin/apps/${app.org_slug}/${app.slug}`}
      data-testid={`admin-apps-fleet-row-${app.org_slug}-${app.slug}`}
      className='col-span-full grid grid-cols-subgrid items-center border-b px-4 py-1.5 text-xs transition-colors last:border-b-0 hover:bg-muted/40'
    >
      {columns.map((c) => (
        <span key={c.id} className={cn("min-w-0", c.numeric && "text-right")}>
          <FleetCell column={c} data={data} />
        </span>
      ))}
    </Link>
  );
};

/**
 * The tracks, declared **once on the scroller** — the header and every row are
 * `grid-cols-subgrid` children of that one container, so they resolve the *same*
 * tracks rather than each computing its own.
 *
 * This used to be applied to each row's own `display:grid`, with a comment claiming the
 * header and rows "cannot drift apart". They could, and did: `max-content` is sized from
 * the items in *its own* container, so four grid containers produced four layouts. Header
 * `PUBLISHED` began at x=1350 while the three rows began at 1414, 1434 and 1469 — a
 * 119px spread. It read as fine on the seeded fleet only because three similar-length
 * values happen to resolve to similar widths, which is exactly why looking at it did not
 * catch it; measuring the resolved `gridTemplateColumns` per container did.
 *
 * It also silently voided the point of `numeric`: right-aligning to a track whose right
 * edge moves per row is not a column anyone can read down, which is the entire reason
 * Requests and Storage are right-aligned and tabular.
 *
 * `App` absorbs the squeeze and some of the slack, because it is the only cell whose
 * content has no bound. Its floor is `12rem`, not `0`: every other track is
 * `max-content`, so on a narrow pane a zero floor gave App all of the squeeze and
 * truncated names to a single letter. With a floor the table scrolls sideways in its
 * scroller instead.
 *
 * **Its ceiling, and the gutter after it, are what a wide screen needs.** `1fr` with no
 * ceiling gave App *every* spare pixel: measured on a 2560px screen, the App track ran
 * to about 1400px and pushed Published, Last active and Storage against the right edge,
 * so reading one row meant crossing 1300px of white to get from a name to its date. A
 * column you have to travel to is not easier to read for being wider. The ceiling stops
 * the stretch at a width that still fits the longest real identity this fleet has (an
 * `authz-diff-<uuid>/authz-diff-app-<uuid>` pair), and the trailing `1fr` takes what is
 * left so the tracks stay put instead of redistributing it.
 */
export const gridTemplate = (columns: readonly FleetColumn[]): string =>
  [
    ...columns.map((c) => (c.id === "app" ? "minmax(12rem,48rem)" : "max-content")),
    // The gutter. Every row and the header are `col-span-full` subgrids, so they simply
    // leave this last track empty.
    "1fr"
  ].join(" ");
