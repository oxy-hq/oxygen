import { apiClient } from "./axios";

/**
 * The staff Catalog page's API (`admin::apps::catalog_console`,
 * internal-docs/catalog-apps.md §2.6): built-in apps, their installs and stores.
 */

/** Where an install's store stands. `unknown`: an install older than the record. */
export type CatalogStore = "ready" | "needs_store" | "failed" | "unknown";

export interface CatalogInstallRow {
  install_id: string;
  org_id: string;
  org_slug: string;
  slug: string;
  store: CatalogStore;
  /** The build a failed install keeps serving. */
  pinned_build_id: string | null;
  last_error: string | null;
}

/** An org a default app has not reached, and why. */
export interface CatalogOrgRef {
  org_id: string;
  org_slug: string;
  reason: "no_workspace" | "slug_taken" | "pending";
}

export interface CatalogEntry {
  app_id: string;
  slug: string;
  name: string;
  publisher_org_slug: string;
  is_default: boolean;
  /** What an operator provisions in an install's org: `app:cat__<id>`. */
  writer: string;
  /** At most 500, by org slug (`MAX_ORG_ROWS`): a default app is installed everywhere. */
  installs: CatalogInstallRow[];
  /** Installs in scope before that cap. Absent from an older server. */
  installs_total?: number;
  /** At most 500, by org slug. */
  not_installed: CatalogOrgRef[];
  /** Orgs without an install before that cap. Absent from an older server. */
  not_installed_total?: number;
}

const base = (appId: string) => `/customer-apps/${appId}/catalog`;

export const CatalogService = {
  async list(): Promise<CatalogEntry[]> {
    const response = await apiClient.get<CatalogEntry[]>("/customer-apps/catalog");
    return response.data;
  },

  /** Turning it on installs the app into every org, in the background. */
  async setDefault(appId: string, on: boolean): Promise<CatalogEntry> {
    const response = await apiClient.put<CatalogEntry>(`${base(appId)}/default`, { default: on });
    return response.data;
  },

  async install(appId: string, orgId: string): Promise<CatalogInstallRow> {
    const response = await apiClient.post<CatalogInstallRow>(`${base(appId)}/installs`, {
      org_id: orgId
    });
    return response.data;
  },

  /** Bring the install's store to production now, after it was provisioned. */
  async refresh(appId: string, installId: string): Promise<CatalogInstallRow> {
    const response = await apiClient.post<CatalogInstallRow>(
      `${base(appId)}/installs/${installId}/refresh`
    );
    return response.data;
  },

  /** Remove every install and unlist. Each org's store keeps its data. */
  async retire(appId: string): Promise<void> {
    await apiClient.post(`${base(appId)}/retire`);
  }
};
