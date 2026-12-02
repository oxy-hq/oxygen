import { CircleNotchIcon } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import { useRenameAdminOrg } from "@/hooks/api/adminTenants/useAdminOrgs";
import { OrgLogoEditor } from "@/pages/admin/components/OrgLogoEditor";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import { OrgSubdomainSettings } from "../OrgSubdomainSettings";
import { DeleteOrgButton } from "./DeleteOrgButton";

/** An org's Settings page: branding, identity, subdomain, and the danger zone. */
export const OrgSettingsPage = ({ detail }: { detail: AdminOrgDetail }) => (
  <div className='space-y-4' data-testid='admin-org-page-settings'>
    <section className='space-y-4 border border-border/60 bg-card p-6'>
      <div className='space-y-1'>
        <h3 className='font-semibold text-md'>Branding</h3>
        <p className='text-muted-foreground text-xs'>
          The org logo white-labels the workspace HQ chrome for every member.
        </p>
      </div>
      <OrgLogoEditor orgId={detail.id} name={detail.name} />
    </section>

    <OrgIdentityForm detail={detail} />

    <OrgSubdomainSettings orgId={detail.id} />

    <section className='space-y-4 border border-destructive/40 bg-destructive/5 p-6'>
      <div className='space-y-1'>
        <h3 className='font-semibold text-destructive text-md'>Danger zone</h3>
        <p className='text-destructive/80 text-xs'>
          Removing this organization deletes every workspace, member, and history. This cannot be
          undone.
        </p>
      </div>
      <DeleteOrgButton
        org={detail}
        label='Delete organization'
        data-testid='admin-org-settings-delete'
      />
    </section>
  </div>
);

/** Name and slug. The slug rewrites every link, so it says so where it is edited. */
const OrgIdentityForm = ({ detail }: { detail: AdminOrgDetail }) => {
  const rename = useRenameAdminOrg();
  const [name, setName] = useState(detail.name);
  const [slug, setSlug] = useState(detail.slug);

  // A save, or another operator's, lands as a new `detail`; the form follows it.
  useEffect(() => {
    setName(detail.name);
    setSlug(detail.slug);
  }, [detail.name, detail.slug]);

  const dirty = name !== detail.name || slug !== detail.slug;
  const save = () =>
    rename.mutate({
      orgId: detail.id,
      body: {
        name: name !== detail.name ? name : undefined,
        slug: slug !== detail.slug ? slug : undefined
      }
    });

  return (
    <section className='space-y-4 border border-border/60 bg-card p-6'>
      <div className='space-y-1'>
        <h3 className='font-semibold text-md'>Identity</h3>
        <p className='text-muted-foreground text-xs'>
          The slug appears in every workspace URL for this organization. Changing it rewrites every
          link.
        </p>
      </div>
      <div className='grid gap-4 sm:grid-cols-2'>
        <div className='space-y-1.5'>
          <Label htmlFor='org-name'>Name</Label>
          <Input
            id='org-name'
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder='Acme Corp'
            data-testid='admin-org-settings-name'
          />
        </div>
        <div className='space-y-1.5'>
          <Label htmlFor='org-slug'>Slug</Label>
          <Input
            id='org-slug'
            value={slug}
            onChange={(e) => setSlug(e.target.value)}
            placeholder='acme'
            className='font-mono'
            data-testid='admin-org-settings-slug'
          />
        </div>
      </div>
      <div className='flex justify-end gap-2 border-border/60 border-t pt-4'>
        <Button
          variant='ghost'
          size='sm'
          onClick={() => {
            setName(detail.name);
            setSlug(detail.slug);
          }}
          disabled={rename.isPending || !dirty}
        >
          Reset
        </Button>
        <Button
          size='sm'
          onClick={save}
          disabled={rename.isPending || !dirty}
          data-testid='admin-org-settings-save'
        >
          {rename.isPending ? <CircleNotchIcon className='size-3 animate-spin' /> : null}
          Save changes
        </Button>
      </div>
    </section>
  );
};
