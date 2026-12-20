import type { AdminUserDetail } from "@/services/api/adminTenants";
import { AccessSection } from "./AccessSection";
import { InvitationsSection } from "./InvitationsSection";
import { OrgMembershipsSection } from "./OrgMembershipsSection";
import { UserAccessSection } from "./UserAccess";
import { UserDialogs } from "./UserDialogs";
import { UserHeader } from "./UserHeader";
import { UserStats } from "./UserStats";
import { useUserActions } from "./useUserActions";
import { WorkspaceMembershipsSection } from "./WorkspaceMembershipsSection";

/** A loaded user: header, numbers, memberships, access, and the confirmations. */
export const UserDetailBody = ({
  detail,
  embedded
}: {
  detail: AdminUserDetail;
  embedded: boolean;
}) => {
  const actions = useUserActions(detail);
  return (
    <div
      className={embedded ? "space-y-6 p-4" : "mx-auto max-w-7xl space-y-6 p-6 lg:px-10 lg:py-10"}
    >
      <UserHeader detail={detail} actions={actions} />
      <UserStats detail={detail} />
      <OrgMembershipsSection detail={detail} actions={actions} />
      <InvitationsSection detail={detail} actions={actions} />
      <WorkspaceMembershipsSection detail={detail} />
      <UserAccessSection userId={detail.id} />
      <AccessSection detail={detail} actions={actions} />
      <UserDialogs detail={detail} actions={actions} />
    </div>
  );
};
