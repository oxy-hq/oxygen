import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { Label } from "@/components/ui/shadcn/label";
import type { DelegationBound } from "@/hooks/api/access/useDelegationBound";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { GrantFormState } from "./useGrantForm";

const EMPTY_COPY = {
  all: "No organizations found.",
  bounded: "Your own grant reaches no organizations, so there is nothing to bound this one to."
};

/**
 * The org checklist. A failed drain is a THIRD outcome, not an empty directory:
 * `isDraining` goes false when the drain stops, so without the `isIncomplete` branch a
 * page-2 failure renders the "no organizations" copy — telling an operator the org they
 * want does not exist. Same rule and same renderer as the rest of the admin panel: the
 * server's own message, and a Retry.
 */
const OrgChecklist = ({ form, bound }: { form: GrantFormState; bound: DelegationBound }) => {
  if (form.orgsLoading) {
    return <p className='p-2 text-muted-foreground text-xs'>Loading organizations…</p>;
  }
  if (form.isIncomplete) {
    return (
      <AdminAsync
        className='m-2'
        query={{
          isError: true,
          data: undefined,
          error: form.orgsError,
          refetch: form.refetchOrgs
        }}
        noun='organizations'
      >
        {() => null}
      </AdminAsync>
    );
  }
  if (form.orgs.length === 0) {
    return (
      <p className='p-2 text-muted-foreground text-xs'>
        {bound.scopeAll ? EMPTY_COPY.all : EMPTY_COPY.bounded}
      </p>
    );
  }
  return form.orgs.map((org) => (
    // `Checkbox` renders a button, not an input, so the label has to be
    // associated by id — wrapping it doesn't count.
    <Label
      key={org.id}
      htmlFor={`grant-org-${org.id}`}
      className='flex cursor-pointer items-center gap-2 px-1 py-1 font-normal hover:bg-muted/40'
    >
      <Checkbox
        id={`grant-org-${org.id}`}
        checked={form.orgIds.includes(org.id)}
        onCheckedChange={() => form.toggleOrg(org.id)}
      />
      <span className='text-xs'>{org.name}</span>
      <span className='font-mono text-xs text-muted-foreground'>{org.slug}</span>
    </Label>
  ));
};

/** "Limit to specific organizations": the toggle, and the checklist behind it. */
export const GrantOrgScope = ({
  form,
  bound
}: {
  form: GrantFormState;
  bound: DelegationBound;
}) => (
  <div className='flex flex-col gap-2 border-border border-t pt-3'>
    <div className='flex items-center gap-2'>
      <Checkbox
        id='grant-bounded'
        checked={form.bounded}
        onCheckedChange={(v) => form.setBounded(v === true)}
        data-testid='admin-app-admins-scope-toggle'
      />
      <Label htmlFor='grant-bounded' className='font-normal text-xs'>
        Limit to specific organizations
      </Label>
    </div>

    {form.bounded && (
      <div
        className='max-h-48 overflow-auto border border-border p-2'
        data-testid='admin-app-admins-scope-orgs'
      >
        <OrgChecklist form={form} bound={bound} />
      </div>
    )}

    {/* An empty bounded scope is a valid grant that reaches nothing. Saying so
        beats silently creating a powerless row the operator will later file a
        bug about. */}
    {form.bounded && form.orgIds.length === 0 && !form.orgsLoading && (
      <p className='text-muted-foreground text-xs'>
        No organizations selected — this grant will reach none.
      </p>
    )}
  </div>
);
