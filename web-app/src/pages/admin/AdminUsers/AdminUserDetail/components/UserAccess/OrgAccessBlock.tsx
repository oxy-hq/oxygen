import { Badge } from "@/components/ui/shadcn/badge";
import type { UserOrgAccess } from "@/types/accessControl";
import { AccessRow } from "./AccessRow";
import { viaText, workspaceSourceText } from "./accessLabels";

/** What the person holds inside one org; a part they hold nothing in is not drawn. */
const OrgDetails = ({ org }: { org: UserOrgAccess }) => {
  const workspaces = org.workspaces ?? [];
  const factory = org.factory_workspaces ?? [];
  const teams = org.teams ?? [];
  const positions = org.positions ?? [];
  const apps = org.apps ?? [];
  return (
    <>
      {workspaces.length > 0 && (
        <AccessRow label='Workspaces'>
          <ul className='space-y-0.5'>
            {workspaces.map((w) => (
              <li key={w.id} data-testid={`admin-user-access-workspace-${w.id}`}>
                <span className='font-medium'>{w.name}</span>
                <span className='text-muted-foreground'>
                  {" · "}
                  {w.role} · {workspaceSourceText(w.source)}
                </span>
              </li>
            ))}
          </ul>
        </AccessRow>
      )}
      {factory.length > 0 && <AccessRow label='Factory'>{factory.join(", ")}</AccessRow>}
      {teams.length > 0 && (
        <AccessRow label='Teams'>{teams.map((t) => t.name).join(", ")}</AccessRow>
      )}
      {positions.length > 0 && (
        <AccessRow label='Positions'>
          <ul className='space-y-0.5'>
            {positions.map((p) => (
              <li key={`${p.role_id}-${p.location_id ?? p.scope}`}>
                {p.name}
                <span className='text-muted-foreground'>
                  {" · "}
                  {p.location_name ?? p.scope}
                </span>
              </li>
            ))}
          </ul>
        </AccessRow>
      )}
      {apps.length > 0 && (
        <AccessRow label='Apps'>
          <ul className='space-y-0.5'>
            {apps.map((a) => (
              <li key={a.app_id} data-testid={`admin-user-access-app-${a.app_id}`}>
                <span className='font-medium'>{a.name}</span>
                <span className='text-muted-foreground'>
                  {" · "}
                  {a.role ?? "member"} · {viaText(a.via)}
                </span>
              </li>
            ))}
          </ul>
        </AccessRow>
      )}
    </>
  );
};

/** One organization: the person's role in it, then what that role reaches. */
export const OrgAccessBlock = ({ org }: { org: UserOrgAccess }) => (
  <section
    className='space-y-1.5 border border-border/60 bg-card p-3'
    data-testid={`admin-user-access-org-${org.org_id}`}
  >
    <div className='flex items-center gap-2 text-xs'>
      <span className='font-semibold text-md'>{org.org_name}</span>
      <Badge variant='outline'>{org.role}</Badge>
    </div>
    <OrgDetails org={org} />
  </section>
);
