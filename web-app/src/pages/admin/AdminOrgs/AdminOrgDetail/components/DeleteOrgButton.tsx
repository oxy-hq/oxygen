import { TrashIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useNavigate } from "react-router-dom";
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
import { Button } from "@/components/ui/shadcn/button";
import { useDeleteAdminOrg } from "@/hooks/api/adminTenants/useAdminOrgs";
import ROUTES from "@/libs/utils/routes";

/**
 * Delete, with its confirmation: the Settings page's danger zone. Its own component so
 * the dialog's state stays out of the settings form's.
 */
export const DeleteOrgButton = ({
  org,
  label = "Delete",
  "data-testid": testId
}: {
  org: { id: string; name: string };
  label?: string;
  "data-testid"?: string;
}) => {
  const [open, setOpen] = useState(false);
  const remove = useDeleteAdminOrg();
  const navigate = useNavigate();

  const handleDelete = () =>
    remove.mutate(org.id, {
      onSuccess: () => {
        setOpen(false);
        navigate(ROUTES.ADMIN.TENANTS_OF("orgs"));
      }
    });

  return (
    <>
      <Button
        variant='outline'
        size='sm'
        className='border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive'
        onClick={() => setOpen(true)}
        data-testid={testId}
      >
        <TrashIcon className='size-3.5' />
        {label}
      </Button>
      <AlertDialog open={open} onOpenChange={(o) => !o && !remove.isPending && setOpen(false)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete organization?</AlertDialogTitle>
            <AlertDialogDescription>
              <strong>{org.name}</strong> and all of its workspaces and members will be removed.
              This action cannot be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={remove.isPending}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              disabled={remove.isPending}
              onClick={(e) => {
                e.preventDefault();
                handleDelete();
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
