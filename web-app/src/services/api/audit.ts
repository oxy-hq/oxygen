import type { AuditPage, AuditSearchParams } from "@/types/audit";
import { apiClient } from "./axios";

/** Does a `Link` header offer a next page? */
export const hasNextLink = (link: unknown): boolean =>
  typeof link === "string" && /rel="?next"?/.test(link);

/** Platform audit-log search (Oxy staff; `GET /api/admin/audit`). */
export const AuditService = {
  async search(params: AuditSearchParams): Promise<AuditPage> {
    const { data, headers } = await apiClient.get("/admin/audit", { params });
    return { events: data, hasMore: hasNextLink(headers?.link) };
  }
};
