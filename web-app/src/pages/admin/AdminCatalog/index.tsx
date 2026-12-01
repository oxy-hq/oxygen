import { SquaresFourIcon } from "@phosphor-icons/react";
import { useCatalog } from "@/hooks/api/catalog/useCatalog";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminPage } from "../components/AdminPage";
import { CatalogAppCard } from "./components/CatalogAppCard";

/**
 * Built-in apps (internal-docs/catalog-apps.md §2.6): the catalog apps Oxy installs
 * into every org. One card per app: its Default switch, an install into one org,
 * Retire, and each install's store, which an operator provisions from here.
 */
export default function AdminCatalog() {
  const catalog = useCatalog();
  return (
    <AdminPage
      width='wide'
      description='Apps Oxy builds once and installs into every org.'
      data-testid='admin-catalog'
    >
      <AdminAsync
        query={catalog}
        noun='catalog apps'
        rows={3}
        isEmpty={(entries) => entries.length === 0}
        empty={
          <AdminEmptyState
            icon={SquaresFourIcon}
            title='No app is listed yet.'
            description='List an app from its console to offer it here.'
          />
        }
      >
        {(entries) => (
          <div className='flex flex-col gap-6'>
            {entries.map((entry) => (
              <CatalogAppCard key={entry.app_id} entry={entry} />
            ))}
          </div>
        )}
      </AdminAsync>
    </AdminPage>
  );
}
