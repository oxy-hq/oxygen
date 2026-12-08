import { AppMark } from "@/components/apps/AppMark";
import { cn } from "@/libs/shadcn/utils";
import type { CustomApp } from "@/types/apps";

/**
 * How a custom app is named, everywhere it is named.
 *
 * **An app's name does not identify it.** `oxy-starter` exists under `acme` and under
 * `local`, so the registry table used to show two rows both reading "Oxy Starter", told
 * apart only by a small Org cell three columns away. This component cannot render a name
 * without its org, which is the point: the switcher, the console header and the storage
 * audit all go through it, so none of them can reintroduce the ambiguity.
 *
 * The slug line is the copy-pasteable identity — `acme/oxy-starter` is what appears in a
 * URL, in `oxyc` commands and in a Slack message, so it is rendered in mono and is
 * selectable rather than being decoration.
 *
 * The app's icon leads (its manifest `icon`, else its monogram, through `AppMark`):
 * an operator scanning a long table finds an app by its picture before reading a
 * name, the way the home and the rail show it.
 */
export const AppIdentity = ({
  app,
  size = "sm",
  className,
  "data-testid": dataTestId
}: {
  app: Pick<CustomApp, "name" | "slug" | "org_slug" | "icon_url">;
  /** `row` for a dense one-line list row, `sm` for list rows, `lg` for the console header. */
  size?: "row" | "sm" | "lg";
  className?: string;
  "data-testid"?: string;
}) =>
  size === "row" ? (
    <RowIdentity app={app} className={className} data-testid={dataTestId} />
  ) : (
    <span
      className={cn("flex min-w-0 items-center", size === "lg" ? "gap-3" : "gap-2.5", className)}
      data-testid={dataTestId}
    >
      <AppMark iconUrl={app.icon_url} name={app.name} size={size === "lg" ? "xl" : "lg"} />
      <span className='flex min-w-0 flex-col gap-0.5'>
        <span className='flex min-w-0 items-baseline gap-2'>
          <span
            className={cn(
              "truncate font-semibold tracking-tight",
              size === "lg" ? "text-lg" : "text-xs"
            )}
          >
            {app.name}
          </span>
          {/* The org is a peer of the name, not a distant column. At `lg` it keeps the
          smaller size on purpose — it qualifies the name rather than competing. */}
          <span className='shrink-0 truncate text-muted-foreground text-xs'>{app.org_slug}</span>
        </span>
        <span className='truncate font-mono text-xs text-muted-foreground'>
          {app.org_slug}/{app.slug}
        </span>
      </span>
    </span>
  );

/**
 * The one-line form, for the fleet table: the mark, the name, and the org beside it.
 *
 * The full `org/slug` line was the second line of every row, in mono, repeating the org
 * the row already showed: on a 100-app table that is 100 lines of identifiers an
 * operator did not ask for, and it doubled every row's height. The slug is still one
 * hover away (the title) and one click away (the console names it in full).
 */
const RowIdentity = ({
  app,
  className,
  "data-testid": dataTestId
}: {
  app: Pick<CustomApp, "name" | "slug" | "org_slug" | "icon_url">;
  className?: string;
  "data-testid"?: string;
}) => (
  <span
    className={cn("flex min-w-0 items-center gap-2", className)}
    title={`${app.org_slug}/${app.slug}`}
    data-testid={dataTestId}
  >
    <AppMark iconUrl={app.icon_url} name={app.name} size='md' />
    <span className='truncate font-medium text-foreground'>{app.name}</span>
    <span className='shrink-0 truncate text-muted-foreground'>{app.org_slug}</span>
  </span>
);
