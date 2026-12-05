import { CircleNotchIcon, TrashIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import { Label } from "@/components/ui/shadcn/label";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import { AdminDetailTabPanel } from "../../../components/AdminDetailTabs";
import type { WorkspaceActions } from "./useWorkspaceActions";

/** Settings: the rename form and the danger zone. */
export const WorkspaceSettingsTab = ({
  detail,
  actions
}: {
  detail: AdminWorkspaceDetail;
  actions: WorkspaceActions;
}) => {
  const { name, setName, rename, handleSave, setConfirmDelete } = actions;
  return (
    <AdminDetailTabPanel>
      <section className='space-y-4 border border-border/60 bg-card p-6'>
        <div className='space-y-1'>
          <h3 className='font-semibold text-md'>Identity</h3>
          <p className='text-muted-foreground text-xs'>
            Rename the workspace. The underlying git repository is untouched.
          </p>
        </div>
        <div className='space-y-1.5'>
          <Label htmlFor='ws-name-settings'>Name</Label>
          <Input id='ws-name-settings' value={name} onChange={(e) => setName(e.target.value)} />
        </div>
        <div className='flex justify-end gap-2 border-border/60 border-t pt-4'>
          <Button
            variant='ghost'
            size='sm'
            onClick={() => setName(detail.name)}
            disabled={rename.isPending}
          >
            Reset
          </Button>
          <Button
            size='sm'
            onClick={handleSave}
            disabled={rename.isPending || name === detail.name}
          >
            {rename.isPending ? <CircleNotchIcon className='size-3 animate-spin' /> : null}
            Save changes
          </Button>
        </div>
      </section>

      <section className='space-y-4 border border-destructive/40 bg-destructive/5 p-6'>
        <div className='space-y-1'>
          <h3 className='font-semibold text-destructive text-md'>Danger zone</h3>
          <p className='text-destructive/80 text-xs'>
            Removing this workspace deletes its files, members, and history. The underlying git
            repository is left alone.
          </p>
        </div>
        <Button
          variant='outline'
          size='sm'
          className='border-destructive/40 text-destructive hover:bg-destructive/10 hover:text-destructive'
          onClick={() => setConfirmDelete(true)}
        >
          <TrashIcon className='size-3.5' />
          Delete workspace
        </Button>
      </section>
    </AdminDetailTabPanel>
  );
};
