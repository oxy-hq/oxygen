import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { Label } from "@/components/ui/shadcn/label";
import type { DelegationBound } from "@/hooks/api/access/useDelegationBound";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { GrantDialogState } from "./useGrantDialog";

/**
 * The org checklist. A failed drain is a THIRD outcome, not an empty directory:
 * `isDraining` goes false when the drain stops, so without the `isIncomplete` branch a
 * page-2 failure renders the "no organizations" copy — telling an operator the org they
 * want does not exist. Same rule and same renderer as the rest of the admin panel: the
 * server's own message, and a Retry.
 */
const OrgChecklist = ({ state, bound }: { state: GrantDialogState; bound: DelegationBound }) => {
  if (state.orgsLoading) {
    return <p className='p-2 text-muted-foreground text-xs'>Loading organizations…</p>;
  }
  if (state.isIncomplete) {
    return (
      <AdminAsync
        className='m-2'
        query={{
          isError: true,
          data: undefined,
          error: state.orgsError,
          refetch: state.refetchOrgs
        }}
        noun='organizations'
      >
        {() => null}
      </AdminAsync>
    );
  }
  if (state.orgs.length === 0) {
    return (
      <p className='p-2 text-muted-foreground text-xs'>
        {bound.scopeAll
          ? "No organizations found."
          : "Your own grant reaches no organizations, so there is nothing to bound this one to."}
      </p>
    );
  }
  return state.orgs.map((org) => (
    // `Checkbox` renders a button, not an input, so the label associates
    // by id — wrapping it does not count.
    <Label
      key={org.id}
      htmlFor={`platform-grant-org-${org.id}`}
      className='flex cursor-pointer items-center gap-2 px-1 py-1 font-normal hover:bg-muted/40'
    >
      <Checkbox
        id={`platform-grant-org-${org.id}`}
        checked={state.orgIds.includes(org.id)}
        onCheckedChange={() => state.toggleOrg(org.id)}
      />
      <span className='truncate text-xs'>{org.name}</span>
      <span className='truncate font-mono text-3xs text-muted-foreground'>{org.slug}</span>
    </Label>
  ));
};

/** "Limit to specific organizations": the toggle, and the checklist behind it. */
export const GrantDialogOrgScope = ({
  state,
  bound
}: {
  state: GrantDialogState;
  bound: DelegationBound;
}) => (
  <div className='flex flex-col gap-2 border-border border-t pt-3'>
    <div className='flex items-center gap-2'>
      <Checkbox
        id='platform-grant-bounded'
        checked={state.bounded}
        onCheckedChange={(v) => state.setBounded(v === true)}
        data-testid='admin-user-platform-scope-toggle'
      />
      <Label htmlFor='platform-grant-bounded' className='font-normal text-xs'>
        Limit to specific organizations
      </Label>
    </div>

    {state.bounded && (
      <div
        className='max-h-48 overflow-auto border border-border p-2'
        data-testid='admin-user-platform-scope-orgs'
      >
        <OrgChecklist state={state} bound={bound} />
      </div>
    )}

    {/* A bounded grant with nothing selected is valid and reaches nothing.
        Saying so beats a validation error for a state that is legal. */}
    {state.bounded && state.orgIds.length === 0 && !state.orgsLoading && (
      <p className='text-muted-foreground text-xs'>
        No organizations selected — this grant will reach none.
      </p>
    )}
  </div>
);
