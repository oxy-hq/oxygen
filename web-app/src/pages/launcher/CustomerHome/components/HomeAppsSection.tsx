import { useState } from "react";
import { eyebrow } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";
import type { CustomAppSummary } from "@/types/apps";
import { AppPreview } from "./AppPreview";
import { type AppSort, AppsSort, sortApps } from "./AppsSort";
import { FirstAppsOnTheirWay } from "./FirstAppsOnTheirWay";

/**
 * The home's apps: the eyebrow with the sort at its right end, then every app the
 * person can open across the org as a preview card. On a desk the grid's columns
 * follow the section's own width (a container query), so opening the rail or the
 * notifications panel reflows it; on a phone it is one card to a row, so each
 * name has the width.
 *
 * Built-in apps (Oxy's catalog apps, in every org) follow in a compact "Built in"
 * row below the org's own, so a new org's home is never empty
 * (internal-docs/catalog-apps.md §2.6).
 *
 * Transcribed from oxy-hq/reference-app `src/views/parts/HomeApps.tsx`
 * (`HomeAppsSection`, branch design/home-match-oxygen).
 */
export function HomeAppsSection({
  apps,
  recent,
  phone,
  orgName,
  onManage
}: {
  apps: readonly CustomAppSummary[];
  /** The ones opened last from here, newest first ("Recently used"). */
  recent: readonly CustomAppSummary[];
  phone: boolean;
  orgName: string | undefined;
  onManage?: (app: CustomAppSummary) => void;
}) {
  const [sort, setSort] = useState<AppSort>("recent");
  const own = apps.filter((app) => !app.built_in);
  const builtIn = apps.filter((app) => app.built_in);
  const sorted = sortApps(own, recent, sort);
  return (
    <>
      <section className='@container flex flex-col gap-3' aria-labelledby='home-apps-heading'>
        <div className='flex items-center justify-between gap-3 py-1'>
          <h2 id='home-apps-heading' className={cn(eyebrow, "m-0")}>
            Your apps
          </h2>
          {own.length > 1 && <AppsSort sort={sort} onSort={setSort} />}
        </div>
        {own.length === 0 ? (
          <FirstAppsOnTheirWay orgName={orgName} />
        ) : (
          <div
            className={cn(
              "grid",
              phone
                ? "grid-cols-1 gap-3"
                : // Three columns from a 48rem container, not 42rem: at 42rem a card's name has ~137px.
                  "grid-cols-1 gap-4 @3xl:grid-cols-3 @5xl:grid-cols-4 @sm:grid-cols-2"
            )}
            data-testid='launcher-app-grid'
          >
            {sorted.map((app) => (
              <AppPreview key={app.id} app={app} onManage={onManage} />
            ))}
          </div>
        )}
      </section>
      {builtIn.length > 0 && <BuiltInApps apps={builtIn} phone={phone} onManage={onManage} />}
    </>
  );
}

/** The built-in apps, A to Z, in smaller cards: always there, never the point. */
function BuiltInApps({
  apps,
  phone,
  onManage
}: {
  apps: readonly CustomAppSummary[];
  phone: boolean;
  onManage?: (app: CustomAppSummary) => void;
}) {
  const sorted = [...apps].sort((a, b) =>
    a.name.localeCompare(b.name, undefined, { sensitivity: "base" })
  );
  return (
    <section className='@container flex flex-col gap-3' aria-labelledby='home-built-in-heading'>
      <h2 id='home-built-in-heading' className={cn(eyebrow, "m-0 py-1")}>
        Built in
      </h2>
      <div
        className={cn(
          "grid",
          phone ? "grid-cols-2 gap-3" : "grid-cols-2 gap-3 @3xl:grid-cols-4 @5xl:grid-cols-6"
        )}
        data-testid='built-in-app-grid'
      >
        {sorted.map((app) => (
          <AppPreview key={app.id} app={app} onManage={onManage} />
        ))}
      </div>
    </section>
  );
}
