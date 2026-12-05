import { useParams } from "react-router-dom";
import { useAdminWorkspaceDetail } from "@/hooks/api/adminTenants/useAdminWorkspaces";
import { AdminAsync } from "../../components/AdminAsync";
import { WorkspaceDetailBody } from "./components/WorkspaceDetailBody";

/**
 * `/admin/workspaces/:workspaceId` — full-page operator surface for a
 * single workspace. The parent organization is a first-class part of
 * the page identity: it appears in the eyebrow, the subtitle (clickable
 * link), and as its own "Organization" card on the Overview tab. Member
 * rows cross-link to the user detail page, completing the triangle.
 */
export default function AdminWorkspaceDetail({
  workspaceId: workspaceIdProp,
  embedded = false
}: {
  workspaceId?: string;
  embedded?: boolean;
} = {}) {
  const { workspaceId: workspaceIdParam = "" } = useParams<{ workspaceId: string }>();
  const workspaceId = workspaceIdProp ?? workspaceIdParam;
  const workspace = useAdminWorkspaceDetail(workspaceId);
  const detail = workspace.data;

  // Nothing below renders without the workspace, so the gate is the whole page. It used
  // to be `isLoading || !detail` around a spinner, so a *failed* fetch spun forever with
  // no way back but a page reload. `AdminAsync` tells loading from failure and offers a
  // Retry; the guard covers every non-success state, so its callback is unreachable.
  if (!detail) {
    return (
      <div className={embedded ? "p-4" : "mx-auto max-w-7xl p-6 lg:px-10 lg:py-10"}>
        <AdminAsync query={workspace} noun='this workspace' rows={4}>
          {() => null}
        </AdminAsync>
      </div>
    );
  }

  return <WorkspaceDetailBody detail={detail} embedded={embedded} />;
}
