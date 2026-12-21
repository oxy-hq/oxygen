import type { Organization, OrgRole } from "@/types/organization";
import { PartTabs } from "../components/PartTabs";
import OrgMembers from "../sections/organization/Members";
import OrgTeams from "../sections/organization/Teams";
import WorkspaceMembers from "../sections/workspace/Members";
import { AppAccessViews } from "./components/AppAccessViews";

interface PeoplePageProps {
  org: Organization;
  viewerRole: OrgRole;
}

/**
 * Organization → People: Members, Teams, App access and Data access, which were five pages
 * (Members, Teams, App access, Roles and Role overrides) answering one question — who can do
 * what. Each tab keeps its old page's gate (`nav.ts`), so a member sees Members and Data
 * access, and an admin all four.
 */
export default function PeoplePage({ org, viewerRole }: PeoplePageProps) {
  return (
    <PartTabs
      section='organization.members'
      partOf={(tab) => (tab === "roles" ? "app_access" : tab)}
      render={{
        members: () => <OrgMembers org={org} viewerRole={viewerRole} />,
        teams: () => <OrgTeams org={org} viewerRole={viewerRole} />,
        app_access: () => <AppAccessViews org={org} viewerRole={viewerRole} />,
        data_access: () => <WorkspaceMembers />
      }}
    />
  );
}
