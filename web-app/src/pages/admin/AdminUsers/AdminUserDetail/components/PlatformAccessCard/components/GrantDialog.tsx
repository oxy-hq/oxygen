import { CircleNotchIcon, ShieldCheckIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import { Label } from "@/components/ui/shadcn/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { useRoleCopy } from "@/hooks/api/access/useAccessCatalog";
import type { DelegationBound } from "@/hooks/api/access/useDelegationBound";
import { ExpiryField } from "@/pages/admin/AdminAppAdmins/components/ExpiryField";
import type { AppAdmin, PlatformRoleId } from "@/types/access";
import { GrantDialogOrgScope } from "./GrantDialogOrgScope";
import { type GrantDialogState, useGrantDialog } from "./useGrantDialog";

const RoleField = ({ state, bound }: { state: GrantDialogState; bound: DelegationBound }) => {
  const { label, summary } = useRoleCopy();
  return (
    <div>
      <Label htmlFor='platform-grant-role' className='text-xs'>
        Role
      </Label>
      <Select value={state.role} onValueChange={(v) => state.setRole(v as PlatformRoleId)}>
        <SelectTrigger
          id='platform-grant-role'
          className='mt-1'
          data-testid='admin-user-platform-role-select'
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {bound.issuableRoles.map((r) => (
            <SelectItem key={r} value={r}>
              {label(r)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <p
        className='mt-1 text-muted-foreground text-xs'
        data-testid='admin-user-platform-role-summary'
      >
        {summary(state.role)}
      </p>
    </div>
  );
};

/** Replacing is the destructive case and the one an operator can walk into
 *  without noticing — say what is there now, before the click. */
const ReplacingNote = ({ existing }: { existing: AppAdmin | undefined }) => {
  const { label } = useRoleCopy();
  if (!existing) return null;
  const orgCount = existing.scope_org_ids.length;
  return (
    <div
      className=' border border-border bg-muted/40 p-2 text-xs'
      data-testid='admin-user-platform-replacing'
    >
      Currently <span className='font-medium'>{label(existing.role)}</span> over{" "}
      {existing.scope_all
        ? "all organizations"
        : `${orgCount} organization${orgCount === 1 ? "" : "s"}`}
      . Saving replaces it.
    </div>
  );
};

const SubmitLabel = ({ pending, replacing }: { pending: boolean; replacing: boolean }) =>
  pending ? (
    <>
      <CircleNotchIcon className='size-3.5 animate-spin' />
      Saving…
    </>
  ) : (
    <>
      <ShieldCheckIcon className='size-3.5' />
      {replacing ? "Replace grant" : "Grant access"}
    </>
  );

/**
 * Issue or change one person's platform grant.
 *
 * The email is fixed — it is the record being viewed — which is the whole reason this
 * exists beside the grant console's form rather than reusing it. That form's first field
 * is an address to type, and typing an address that already holds a grant silently
 * replaces it; here there is nothing to mistype and the existing grant is stated above
 * the controls.
 *
 * Both pickers are bounded by what the operator may issue, mirroring
 * `oxy_authz::may_delegate`. That is presentation, not enforcement: the server refuses a
 * role at or above the caller's own and a scope wider than theirs regardless.
 */
export function GrantDialog({
  userEmail,
  existing,
  bound,
  onClose
}: {
  userEmail: string;
  /** The grant being replaced, when there is one. */
  existing?: AppAdmin;
  bound: DelegationBound;
  onClose: () => void;
}) {
  const state = useGrantDialog({ userEmail, existing, bound, onClose });
  const { create } = state;

  return (
    <Dialog open onOpenChange={(open) => !open && !create.isPending && onClose()}>
      <DialogContent className='max-w-lg' data-testid='admin-user-platform-grant-dialog'>
        <DialogHeader>
          <DialogTitle className='text-md'>
            {existing ? "Change staff access" : "Grant staff access"}
          </DialogTitle>
          <DialogDescription className='text-xs'>
            Gives <span className='font-medium text-foreground'>{userEmail}</span> reach across
            organizations they are not a member of. Recorded to the audit log.
          </DialogDescription>
        </DialogHeader>

        <div className='flex flex-col gap-3'>
          <RoleField state={state} bound={bound} />
          <ReplacingNote existing={existing} />
          <GrantDialogOrgScope state={state} bound={bound} />
          <ExpiryField
            idPrefix='platform-grant'
            choice={state.expiry}
            onChange={state.setExpiry}
            disabled={create.isPending}
          />
        </div>

        <DialogFooter>
          <Button variant='ghost' onClick={onClose} disabled={create.isPending}>
            Cancel
          </Button>
          <Button
            onClick={state.submit}
            disabled={create.isPending || bound.issuableRoles.length === 0 || state.expiryInvalid}
            data-testid='admin-user-platform-grant-submit'
          >
            <SubmitLabel pending={create.isPending} replacing={!!existing} />
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
