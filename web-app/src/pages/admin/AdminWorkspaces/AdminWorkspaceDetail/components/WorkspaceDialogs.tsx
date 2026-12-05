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
import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import type { WorkspaceActions } from "./useWorkspaceActions";

/** The rename dialog and the delete confirmation. */
export const WorkspaceDialogs = ({
  detail,
  actions
}: {
  detail: AdminWorkspaceDetail;
  actions: WorkspaceActions;
}) => {
  const { editing, setEditing, name, setName, confirmDelete, setConfirmDelete, rename, remove } =
    actions;
  return (
    <>
      <AlertDialog
        open={editing}
        onOpenChange={(o) => !o && !rename.isPending && setEditing(false)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Rename workspace</AlertDialogTitle>
            <AlertDialogDescription>Update the workspace's display name.</AlertDialogDescription>
          </AlertDialogHeader>
          <div className='space-y-1.5'>
            <Label htmlFor='ws-name-edit'>Name</Label>
            <Input id='ws-name-edit' value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={rename.isPending}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={rename.isPending}
              onClick={(e) => {
                e.preventDefault();
                actions.handleSave();
              }}
            >
              {rename.isPending ? "Saving…" : "Save"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog
        open={confirmDelete}
        onOpenChange={(o) => !o && !remove.isPending && setConfirmDelete(false)}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete workspace?</AlertDialogTitle>
            <AlertDialogDescription>
              <strong>{detail.name}</strong> and all of its files, members, and history will be
              removed. The underlying git repository is untouched. This cannot be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={remove.isPending}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={remove.isPending}
              onClick={(e) => {
                e.preventDefault();
                actions.handleDelete();
              }}
              className='bg-destructive text-destructive-foreground hover:bg-destructive/90'
            >
              {remove.isPending ? "Deleting…" : "Delete"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
};
