import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import type { AdminUserDetail } from "@/services/api/adminTenants";
import type { UserActions } from "./useUserActions";

/** The deactivate and remove-from-org confirmations. */
export const UserDialogs = ({
  detail,
  actions
}: {
  detail: AdminUserDetail;
  actions: UserActions;
}) => {
  const {
    confirmDeactivate,
    setConfirmDeactivate,
    pendingRemoveOrg,
    setPendingRemoveOrg,
    setStatus,
    removeFromOrg
  } = actions;
  return (
    <>
      <AlertDialog
        open={confirmDeactivate}
        onOpenChange={(o) => !o && !setStatus.isPending && setConfirmDeactivate(false)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Deactivate user?</AlertDialogTitle>
            <AlertDialogDescription>
              <strong>{detail.email}</strong> will not be able to sign in until reactivated.
              Existing org and workspace memberships are preserved.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={setStatus.isPending}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={setStatus.isPending}
              onClick={(e) => {
                e.preventDefault();
                actions.handleDeactivate();
              }}
              className='bg-destructive text-destructive-foreground hover:bg-destructive/90'
            >
              {setStatus.isPending ? "Deactivating…" : "Deactivate"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={pendingRemoveOrg !== null}
        onOpenChange={(o) => !o && !removeFromOrg.isPending && setPendingRemoveOrg(null)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Remove from {pendingRemoveOrg?.orgName}?</AlertDialogTitle>
            <AlertDialogDescription>
              The user loses access to this organization and all of its workspaces. They can be
              re-added later.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={removeFromOrg.isPending}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={removeFromOrg.isPending}
              onClick={(e) => {
                e.preventDefault();
                actions.handleRemove();
              }}
              className='bg-destructive text-destructive-foreground hover:bg-destructive/90'
            >
              {removeFromOrg.isPending ? "Removing…" : "Remove"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
};
