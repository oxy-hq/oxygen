import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import { AdminDetailTabPanel, AdminDetailTabs } from "../../../components/AdminDetailTabs";
import FactoryAccessPanel from "./FactoryAccessPanel";
import type { WorkspaceActions } from "./useWorkspaceActions";
import { useWorkspaceActions } from "./useWorkspaceActions";
import { useWorkspaceTab } from "./useWorkspaceTab";
import { WorkspaceDialogs } from "./WorkspaceDialogs";
import { WorkspaceHeader } from "./WorkspaceHeader";
import WorkspaceHealthPanel from "./WorkspaceHealthPanel";
import { WorkspaceMembersTab } from "./WorkspaceMembersTab";
import { WorkspaceOverviewTab } from "./WorkspaceOverviewTab";
import { WorkspaceSettingsTab } from "./WorkspaceSettingsTab";
import { WorkspaceStats } from "./WorkspaceStats";
import type { TabId } from "./workspaceModel";

const TabContent = ({
  tab,
  setTab,
  detail,
  actions
}: {
  tab: TabId;
  setTab: (tab: TabId) => void;
  detail: AdminWorkspaceDetail;
  actions: WorkspaceActions;
}) => {
  switch (tab) {
    case "overview":
      return <WorkspaceOverviewTab detail={detail} setTab={setTab} />;
    case "health":
      return <WorkspaceHealthPanel workspaceId={detail.id} />;
    case "members":
      return <WorkspaceMembersTab detail={detail} />;
    case "factory":
      return (
        <AdminDetailTabPanel>
          <FactoryAccessPanel workspaceId={detail.id} orgSlug={detail.org_slug} />
        </AdminDetailTabPanel>
      );
    case "settings":
      return <WorkspaceSettingsTab detail={detail} actions={actions} />;
  }
};

/** A loaded workspace: header, numbers, the tab strip and the selected tab. */
export const WorkspaceDetailBody = ({
  detail,
  embedded
}: {
  detail: AdminWorkspaceDetail;
  embedded: boolean;
}) => {
  const [tab, setTab] = useWorkspaceTab();
  const actions = useWorkspaceActions(detail);
  return (
    <div
      className={embedded ? "space-y-6 p-4" : "mx-auto max-w-7xl space-y-6 p-6 lg:px-10 lg:py-10"}
    >
      <WorkspaceHeader
        detail={detail}
        onRename={() => actions.setEditing(true)}
        onDelete={() => actions.setConfirmDelete(true)}
      />
      <WorkspaceStats detail={detail} />
      <AdminDetailTabs<TabId>
        value={tab}
        onChange={setTab}
        tabs={[
          { id: "overview", label: "Overview" },
          { id: "health", label: "Health" },
          { id: "members", label: "Members", count: detail.member_count },
          { id: "factory", label: "Nexus" },
          { id: "settings", label: "Settings" }
        ]}
      />
      <TabContent tab={tab} setTab={setTab} detail={detail} actions={actions} />
      <WorkspaceDialogs detail={detail} actions={actions} />
    </div>
  );
};
