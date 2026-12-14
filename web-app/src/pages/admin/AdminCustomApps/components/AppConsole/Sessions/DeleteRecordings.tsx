import { TrashIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { useDeleteViewerReplays } from "@/hooks/api/customApps/useAppReplays";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";

/** The player's one header action: asks first, below, before anything is deleted. */
export const DeleteRecordingsButton = ({
  onClick,
  disabled
}: {
  onClick: () => void;
  disabled: boolean;
}) => (
  <Button
    variant='ghost'
    size='sm'
    className='h-7 gap-1.5 px-2 text-muted-foreground text-xs hover:text-destructive'
    onClick={onClick}
    disabled={disabled}
    data-testid='admin-app-session-delete'
  >
    <TrashIcon className='size-3' />
    Delete this person&rsquo;s recordings
  </Button>
);

/**
 * The confirm step, in the page rather than a dialog: what will go, and that it cannot
 * come back. Deleting is a privacy request, so it takes every recording of the person
 * in this app, not only the one on screen.
 */
export const DeleteRecordingsConfirm = ({
  orgSlug,
  appSlug,
  userId,
  person,
  onCancel,
  onDeleted
}: {
  orgSlug: string;
  appSlug: string;
  userId: string;
  person: string;
  onCancel: () => void;
  onDeleted: () => void;
}) => {
  const remove = useDeleteViewerReplays(orgSlug, appSlug);
  return (
    <div
      className={cn(
        "flex flex-wrap items-center gap-x-3 gap-y-2 border border-status-error/30 px-3 py-2 text-xs",
        ADMIN_TONE.danger.bg
      )}
      data-testid='admin-app-session-delete-confirm'
    >
      <p className='min-w-0 flex-1'>
        Delete every recording of <span className='font-medium'>{person}</span> in this app, in
        every environment? This cannot be undone.
      </p>
      <span className='flex shrink-0 items-center gap-1.5'>
        <Button
          variant='destructive'
          size='sm'
          className='h-7 px-2 text-xs'
          disabled={remove.isPending}
          onClick={() => remove.mutate(userId, { onSuccess: onDeleted })}
          data-testid='admin-app-session-delete-confirm-yes'
        >
          {remove.isPending ? "Deleting…" : "Delete recordings"}
        </Button>
        <Button
          variant='outline'
          size='sm'
          className='h-7 px-2 text-xs'
          disabled={remove.isPending}
          onClick={onCancel}
          data-testid='admin-app-session-delete-confirm-cancel'
        >
          Cancel
        </Button>
      </span>
    </div>
  );
};
