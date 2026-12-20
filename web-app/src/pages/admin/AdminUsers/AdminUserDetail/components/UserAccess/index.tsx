import { UserIcon } from "@phosphor-icons/react";
import { useUserAccess } from "@/hooks/api/access/useUserAccess";
import type { UserAccess } from "@/types/accessControl";
import { AdminAsync } from "../../../../components/AdminAsync";
import { AdminEmptyState } from "../../../../components/AdminEmptyState";
import { AdminSectionLabel } from "../../../../components/AdminSectionLabel";
import { ExplainCard } from "./ExplainCard";
import { OrgAccessBlock } from "./OrgAccessBlock";
import { OtherAccessBlock } from "./OtherAccessBlock";
import { StandingBlock } from "./StandingBlock";

/** Whether the response holds anything to draw, so an empty person says so once. */
const isNothing = (a: UserAccess): boolean =>
  !a.is_global_owner &&
  !a.platform &&
  (a.partners ?? []).length === 0 &&
  (a.orgs ?? []).length === 0 &&
  (a.frontline ?? []).length === 0 &&
  (a.tokens?.total ?? 0) === 0 &&
  (a.assume ?? []).length === 0;

/**
 * Everything one person can reach, top to bottom: platform standing, partners, then one
 * block per org, then crew, tokens and live assume sessions. Fed by
 * `GET /admin/users/{id}/access`, which is computed from the same facts the server
 * decides with. The "Can this person…" card under it asks the model about one action.
 */
export const UserAccessSection = ({ userId }: { userId: string }) => {
  const access = useUserAccess(userId);
  return (
    <section className='space-y-3' data-testid='admin-user-access'>
      <AdminSectionLabel>What they can reach</AdminSectionLabel>
      <AdminAsync
        query={access}
        noun='this person’s access'
        rows={4}
        isEmpty={isNothing}
        empty={
          <AdminEmptyState
            icon={UserIcon}
            size='inline'
            title='Nothing. This person reaches no organization.'
            data-testid='admin-user-access-empty'
          />
        }
      >
        {(a) => (
          <div className='space-y-3'>
            <div className='space-y-1.5'>
              <StandingBlock access={a} />
            </div>
            {(a.orgs ?? []).map((org) => (
              <OrgAccessBlock key={org.org_id} org={org} />
            ))}
            <div className='space-y-1.5'>
              <OtherAccessBlock access={a} />
            </div>
          </div>
        )}
      </AdminAsync>
      <ExplainCard userId={userId} access={access.data} />
    </section>
  );
};
