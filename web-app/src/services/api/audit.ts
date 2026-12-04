import type { AuditPage, AuditSearchParams } from "@/types/audit";
import { fetchAdminPage } from "./adminList";

/** Platform audit-log search (Oxy staff; `GET /api/admin/audit`). */
export const AuditService = {
  async search(params: AuditSearchParams): Promise<AuditPage> {
    const page = await fetchAdminPage<AuditPage["events"][number]>({
      path: "/admin/audit",
      params
    });
    return { events: page.items, hasMore: page.next !== null };
  }
};
