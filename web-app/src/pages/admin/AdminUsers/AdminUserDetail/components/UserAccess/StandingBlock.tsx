import { useRoleCopy } from "@/hooks/api/access/useAccessCatalog";
import { cn } from "@/libs/shadcn/utils";
import { expiryLabel } from "@/pages/admin/AdminAppAdmins/grantTiming";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { UserAccess } from "@/types/accessControl";
import { AccessRow } from "./AccessRow";

/** Staff standing: Global Owner, or a platform role with its reach and expiry. */
const PlatformRows = ({ access }: { access: UserAccess }) => {
  const { label } = useRoleCopy();
  const platform = access.platform;
  if (access.is_global_owner) {
    return (
      <AccessRow label='Platform' data-testid='admin-user-access-platform'>
        Global Owner. Holds every capability over every organization.
      </AccessRow>
    );
  }
  if (!platform) return null;
  const expiry = expiryLabel(platform.expires_at, platform.expired, new Date());
  const orgs = platform.scope_orgs ?? [];
  return (
    <AccessRow label='Platform' data-testid='admin-user-access-platform'>
      <div className='flex flex-wrap items-center gap-x-3 gap-y-0.5'>
        <span className='font-medium'>{platform.role_label ?? label(platform.role)}</span>
        <span className='text-muted-foreground'>
          {platform.scope_all
            ? "All organizations"
            : orgs.length > 0
              ? orgs.map((o) => o.name).join(", ")
              : "—"}
        </span>
        <span
          className={cn(
            expiry.state === "expired" ? ADMIN_TONE.warn.text : "text-muted-foreground"
          )}
          data-testid='admin-user-access-platform-expiry'
        >
          {expiry.state === "none" ? "No expiry" : `Expires: ${expiry.text}`}
        </span>
      </div>
    </AccessRow>
  );
};

/** The partners they act for, and what each lets them do. */
const PartnerRows = ({ access }: { access: UserAccess }) => {
  const partners = access.partners ?? [];
  if (partners.length === 0) return null;
  return (
    <AccessRow label='Partners' data-testid='admin-user-access-partners'>
      <ul className='space-y-0.5'>
        {partners.map((p) => (
          <li key={p.partner_id}>
            <span className='font-medium'>{p.partner_name}</span>
            <span className='text-muted-foreground'>
              {" · "}
              {p.client_orgs === undefined ? "—" : `${p.client_orgs} client orgs`}
              {p.capabilities && p.capabilities.length > 0 ? ` · ${p.capabilities.join(", ")}` : ""}
            </span>
          </li>
        ))}
      </ul>
    </AccessRow>
  );
};

/** Platform standing, then partners. Renders nothing for a person with neither. */
export const StandingBlock = ({ access }: { access: UserAccess }) => (
  <>
    <PlatformRows access={access} />
    <PartnerRows access={access} />
  </>
);
