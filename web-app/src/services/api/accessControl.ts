import type {
  AccessCatalog,
  AppAudience,
  ExplainRequest,
  ExplainResult,
  OrgRoleMap,
  UserAccess
} from "@/types/accessControl";
import { apiClient } from "./axios";

/** The staff console's access control plane (`/api/admin/access`, `/api/admin/users/{id}/access`). */
export const AccessControlService = {
  /** Roles, capabilities and actions, from the server's own model. */
  async catalog(): Promise<AccessCatalog> {
    const { data } = await apiClient.get<AccessCatalog>("/admin/access/catalog");
    return data;
  },

  /** Would this person be allowed to do this, and why. */
  async explain(body: ExplainRequest): Promise<ExplainResult> {
    const { data } = await apiClient.post<ExplainResult>("/admin/access/explain", body);
    return data;
  },

  /** Everything one person can reach. */
  async userAccess(userId: string): Promise<UserAccess> {
    const { data } = await apiClient.get<UserAccess>(`/admin/users/${userId}/access`);
    return data;
  },

  /** Who can open an app: the tenant door. */
  async orgAudience(orgId: string, appId: string): Promise<AppAudience> {
    const { data } = await apiClient.get<AppAudience>(`/orgs/${orgId}/apps/${appId}/audience`);
    return data;
  },

  /** Every role the org hands out: the tenant door (the staff one is `AdminOrgsService.roles`). */
  async orgRoleMap(orgId: string): Promise<OrgRoleMap> {
    const { data } = await apiClient.get<OrgRoleMap>(`/orgs/${orgId}/role-map`);
    return data;
  },

  /** Who can open an app: the staff door. */
  async adminAudience(appId: string): Promise<AppAudience> {
    const { data } = await apiClient.get<AppAudience>(`/customer-apps/${appId}/audience`);
    return data;
  }
};
