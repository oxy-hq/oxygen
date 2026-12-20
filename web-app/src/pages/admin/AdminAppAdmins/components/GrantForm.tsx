import { Card, CardContent } from "@/components/ui/shadcn/card";
import { Input } from "@/components/ui/shadcn/input";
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
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import type { AppAdmin, PlatformRoleId } from "@/types/access";
import { ExpiryField } from "./ExpiryField";
import { GrantFormFooter } from "./GrantFormFooter";
import { GrantOrgScope } from "./GrantOrgScope";
import { type GrantFormState, useGrantForm } from "./useGrantForm";

/** "Saving replaces it": what the typed email already holds, said before the write. */
const ReplaceWarning = ({ replacing }: { replacing: AppAdmin | undefined }) => {
  const { label } = useRoleCopy();
  if (!replacing) return null;
  const orgCount = replacing.scope_org_ids.length;
  return (
    <div
      className=' border border-destructive/40 bg-destructive/5 p-2 text-xs'
      data-testid='admin-app-admins-replace-warning'
    >
      <span className='font-medium'>{replacing.email}</span> already holds{" "}
      <span className='font-medium'>{label(replacing.role)}</span> over{" "}
      {replacing.scope_all
        ? "all organizations"
        : `${orgCount} organization${orgCount === 1 ? "" : "s"}`}
      . Saving replaces it.
    </div>
  );
};

const RoleSelect = ({ form, bound }: { form: GrantFormState; bound: DelegationBound }) => {
  const { label } = useRoleCopy();
  return (
    <div className='sm:w-56'>
      <div className='flex items-center gap-1'>
        <Label htmlFor='grant-role' className='text-xs'>
          Role
        </Label>
        {/* Why Global Admin may be missing from the list: an explanation, so it
          sits behind the ⓘ. What the chosen role grants is a consequence of
          pressing Grant, so it stays on the form, under the select. Owners can
          issue every role, so they get no ⓘ at all. */}
        {!bound.issuableRoles.includes("global_admin") ? (
          <AdminInfo data-testid='admin-app-admins-role-note'>
            Only a Global Owner can grant Global Admin.
          </AdminInfo>
        ) : null}
      </div>
      <Select value={form.role} onValueChange={(v) => form.setRole(v as PlatformRoleId)}>
        <SelectTrigger id='grant-role' className='mt-1' data-testid='admin-app-admins-role-select'>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {/* Only what this operator may issue. A Global Admin offered "Global
            Admin" here would be offered a 403 — the delegation bound admits a
            grant strictly weaker than their own, never an equal one. Rendering
            the option disabled was the alternative; a role you can never pick,
            on a form whose whole job is picking one, is worse than its absence
            once the note below says why. */}
          {bound.issuableRoles.map((r) => (
            <SelectItem key={r} value={r}>
              {label(r)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
};

const RoleBlurb = ({ role }: { role: PlatformRoleId }) => {
  const { summary } = useRoleCopy();
  return (
    <p className='text-muted-foreground text-xs' data-testid='admin-app-admins-role-blurb'>
      {summary(role)}
    </p>
  );
};

const EmailField = ({ form }: { form: GrantFormState }) => (
  <div className='flex-1'>
    <Label htmlFor='grant-email' className='text-xs'>
      Email
    </Label>
    <Input
      id='grant-email'
      type='email'
      value={form.email}
      onChange={(e) => form.setEmail(e.target.value)}
      placeholder='operator@example.com'
      disabled={form.create.isPending}
      autoComplete='off'
      className='mt-1'
      data-testid='admin-app-admins-email-input'
    />
  </div>
);

/**
 * Issue or replace a platform grant: who, which role, and how far it reaches.
 *
 * `editing` is a grant the table asked to load — the edit affordance the table itself
 * lacks. Without it the only way to change someone's role is to retype their address
 * into a form captioned "Grant access", which is how a replace reads as an add.
 *
 * **Mount-time initialisation, not an effect.** The parent remounts this component (via
 * a `key`) when Edit is pressed, so the row is read once on the way in. An effect keyed
 * on `[editing]` looked equivalent and wasn't: pressing Edit on the same row twice hands
 * React the identical object reference, so the state update bails, the deps never
 * change, and the effect never refires — the form silently keeps whatever was typed
 * locally, which is the opposite of what re-opening a row should mean.
 *
 * `onCancel` is **required**, not optional. It is not just the way out of edit mode: with
 * the field-by-field clearing gone, the parent's remount IS the reset, so a caller that
 * omitted it would leave the form holding the grant it just wrote — email included, which
 * makes `replacing` true and puts a destructive red "Replace grant" on the button aimed
 * at the row that was already saved. The type says what the prose below says: this
 * component does not reset itself.
 */
export function GrantForm({
  editing,
  onCancel,
  bound
}: {
  editing?: AppAdmin;
  onCancel: () => void;
  /**
   * What this operator may issue. Passed in rather than read here so the page and the
   * form cannot disagree about it — the table disables rows from the same source.
   */
  bound: DelegationBound;
}) {
  const form = useGrantForm({ editing, onCancel, bound });

  return (
    <Card className='mb-6' data-testid='admin-app-admins-grant-form'>
      <CardContent className='p-4'>
        <form onSubmit={form.submit} className='flex flex-col gap-4'>
          <div className='flex flex-col gap-3 sm:flex-row sm:items-start'>
            <EmailField form={form} />
            <RoleSelect form={form} bound={bound} />
          </div>

          <RoleBlurb role={form.role} />

          <ReplaceWarning replacing={form.replacing} />

          <GrantOrgScope form={form} bound={bound} />

          <ExpiryField
            choice={form.expiry}
            onChange={form.setExpiry}
            disabled={form.create.isPending}
          />

          <GrantFormFooter form={form} editing={!!editing} onCancel={onCancel} />
        </form>
      </CardContent>
    </Card>
  );
}
