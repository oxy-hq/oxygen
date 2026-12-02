import { BuildingsIcon, HandshakeIcon, ShieldWarningIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { AssumeRoleDialog } from "@/components/admin/AssumeRoleDialog";
import { Button } from "@/components/ui/shadcn/button";
import { cn } from "@/libs/shadcn/utils";
import GrantPartnershipDialog from "@/pages/admin/AdminTenantsCockpit/components/GrantPartnershipDialog";
import { tenantHref } from "@/pages/admin/AdminTenantsCockpit/tenantBrowserModel";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import { AdminDetailHeader } from "../../../components/AdminDetailHeader";
import { AdminStatusPill } from "../../../components/AdminStatusPill";
import { ADMIN_TONE } from "../../../components/adminTone";
import { formatCount } from "../../../utils";

const ageDays = (iso: string) =>
  Math.max(0, Math.floor((Date.now() - new Date(iso).getTime()) / 86_400_000));

/**
 * Who this org is and what can be done to it, at the top of every org page.
 *
 * On every page rather than only the overview because "Act as" is the one action an
 * operator reaches for from wherever they are — reading a failed compile, a member's
 * role — and making them climb to Overview for it is a trip the browser exists to save.
 *
 * **Edit and Delete are not here.** The old page carried an edit dialog and an identical
 * identity form forty lines apart, and a Delete button twice; both now live once, on the
 * Settings page, one row down in the Pages tier. What stays is what an operator reaches
 * for from any page: entering the tenant, and its partner.
 */
export const OrgHeader = ({ detail }: { detail: AdminOrgDetail }) => {
  const [assumeOpen, setAssumeOpen] = useState(false);
  const [grantOpen, setGrantOpen] = useState(false);
  const partner = detail.partner;

  return (
    <>
      <AdminDetailHeader
        icon={BuildingsIcon}
        title={detail.name}
        subtitle={
          <>
            <span className='font-mono text-xs'>/{detail.slug}</span>
            <span aria-hidden>·</span>
            <CopyableId value={detail.id} />
            <span aria-hidden>·</span>
            <span>Owner {detail.owner_email ?? "—"}</span>
            <span aria-hidden>·</span>
            <span>{formatCount(ageDays(detail.created_at))}d old</span>
          </>
        }
        status={
          <AdminStatusPill
            tone={detail.member_count > 0 ? "ok" : "muted"}
            label={detail.member_count > 0 ? "Active" : "Empty"}
          />
        }
        actions={
          <>
            {/* Entering a tenant is deliberate: without a live session an operator
                has no synthetic Owner membership and 403s like anyone else. */}
            <Button
              variant='outline'
              size='sm'
              className={cn("border-warning/40", ADMIN_TONE.warn.text)}
              onClick={() => setAssumeOpen(true)}
              data-testid='admin-org-act-as'
            >
              <ShieldWarningIcon className='size-3.5' />
              Act as
            </Button>
            {/* On a managed org, jump to the managing partner; on an unmanaged one,
                offer to grant a partnership (the only partner-creation entry point). */}
            {partner ? (
              <Button variant='outline' size='sm' asChild>
                <Link to={tenantHref({ type: "partners", id: partner.id })}>
                  <HandshakeIcon className='size-3.5' />
                  Managed by {partner.name}
                </Link>
              </Button>
            ) : (
              <Button variant='outline' size='sm' onClick={() => setGrantOpen(true)}>
                <HandshakeIcon className='size-3.5' />
                Grant partnership
              </Button>
            )}
          </>
        }
      />
      <AssumeRoleDialog
        open={assumeOpen}
        onOpenChange={setAssumeOpen}
        org={{ id: detail.id, name: detail.name }}
      />
      <GrantPartnershipDialog
        open={grantOpen}
        onOpenChange={setGrantOpen}
        org={{ id: detail.id, name: detail.name }}
        suggestedAdminEmail={detail.owner_email ?? undefined}
      />
    </>
  );
};
