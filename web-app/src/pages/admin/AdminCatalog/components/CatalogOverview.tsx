import { Link } from "react-router-dom";
import { AdminStatusPill } from "@/pages/admin/components/AdminStatusPill";
import type { CatalogEntry, CatalogInstallRow } from "@/services/api/catalog";
import { catalogHref, matchesQuery } from "../catalogBrowserModel";
import { CatalogAppCard } from "./CatalogAppCard";
import { InstallAction, STORE } from "./InstallTable";

/**
 * `All apps`: what needs fixing across the catalog, then one card per app.
 *
 * The page used to open on four numbers and a column rail; with a handful of apps that
 * was a dashboard about nothing, and the one install that needed a Provision was two
 * clicks deep. Now a broken install is the first thing on the page, with its button
 * beside it, and when nothing is broken the list is simply absent.
 */
export const CatalogOverview = ({
  entries,
  query
}: {
  entries: readonly CatalogEntry[];
  query: string;
}) => {
  const shown = entries.filter((e) => matchesQuery(e, query));
  return (
    <div className='flex flex-col gap-5' data-testid='admin-catalog-overview'>
      <AttentionList entries={shown} query={query} />
      {shown.length === 0 ? (
        <p
          className='px-1 py-2 text-muted-foreground text-xs'
          data-testid='admin-catalog-overview-empty'
        >
          No app matches that filter.
        </p>
      ) : (
        shown.map((entry) => <CatalogAppCard key={entry.app_id} entry={entry} query={query} />)
      )}
    </div>
  );
};

/** Every install that wants a person, across every app, each with its one fix. */
function AttentionList({ entries, query }: { entries: readonly CatalogEntry[]; query: string }) {
  const broken: { entry: CatalogEntry; install: CatalogInstallRow }[] = entries.flatMap((entry) =>
    entry.installs
      .filter((i) => i.store === "failed" || i.store === "needs_store")
      .map((install) => ({ entry, install }))
  );
  if (broken.length === 0) return null;
  return (
    <section className='flex flex-col border bg-card' data-testid='admin-catalog-attention'>
      <h3 className='border-b px-4 py-2 font-semibold text-md'>
        Needs a fix <span className='font-normal text-muted-foreground'>{broken.length}</span>
      </h3>
      <ul className='divide-y'>
        {broken.map(({ entry, install }) => {
          const store = STORE[install.store] ?? STORE.unknown;
          return (
            <li
              key={install.install_id}
              className='flex items-center gap-3 px-4 py-2 text-xs'
              data-testid={`admin-catalog-attention-${entry.slug}-${install.org_slug}`}
            >
              <Link
                to={catalogHref(entry.app_id, install.install_id, query)}
                className='min-w-0 flex-1 truncate hover:underline'
              >
                <span className='font-medium'>{entry.name}</span>
                <span className='text-muted-foreground'> in {install.org_slug}</span>
              </Link>
              <AdminStatusPill tone={store.tone} label={store.label} />
              <InstallAction entry={entry} install={install} />
            </li>
          );
        })}
      </ul>
    </section>
  );
}
