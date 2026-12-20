import { ArrowsClockwiseIcon, CircleNotchIcon, UserPlusIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import { Button } from "@/components/ui/shadcn/button";
import type { GrantFormState } from "./useGrantForm";

const ScopeBadge = ({ bounded, count }: { bounded: boolean; count: number }) =>
  bounded ? (
    <Badge variant='outline'>
      {count} organization{count === 1 ? "" : "s"}
    </Badge>
  ) : (
    <Badge variant='outline'>All organizations</Badge>
  );

/** The submit label, naming the actual outcome. "Grant access" on a call that overwrites an
 *  existing role is the label lying about the verb. */
const SubmitLabel = ({ pending, replacing }: { pending: boolean; replacing: boolean }) => {
  if (pending) {
    return (
      <>
        <CircleNotchIcon className='size-4 animate-spin' />
        Saving…
      </>
    );
  }
  return replacing ? (
    <>
      <ArrowsClockwiseIcon className='size-4' />
      Replace grant
    </>
  ) : (
    <>
      <UserPlusIcon className='size-4' />
      Grant access
    </>
  );
};

/** The scope summary on the left; Cancel (while editing) and submit on the right. */
export const GrantFormFooter = ({
  form,
  editing,
  onCancel
}: {
  form: GrantFormState;
  editing: boolean;
  onCancel: () => void;
}) => {
  const { create, replacing, trimmed } = form;
  return (
    <div className='flex items-center justify-between'>
      <span className='text-muted-foreground text-xs'>
        <ScopeBadge bounded={form.bounded} count={form.orgIds.length} />
      </span>
      <div className='flex items-center gap-2'>
        {editing && (
          <Button
            type='button'
            variant='ghost'
            onClick={onCancel}
            disabled={create.isPending}
            data-testid='admin-app-admins-cancel-edit'
          >
            Cancel
          </Button>
        )}
        <Button
          type='submit'
          variant={replacing ? "destructive" : "default"}
          disabled={create.isPending || trimmed.length === 0 || form.expiryInvalid}
          data-testid='admin-app-admins-submit'
        >
          <SubmitLabel pending={create.isPending} replacing={!!replacing} />
        </Button>
      </div>
    </div>
  );
};
