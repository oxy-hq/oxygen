import { BuildingsIcon, FolderOpenIcon, PencilSimpleIcon, TrashIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import ROUTES from "@/libs/utils/routes";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";
import { AdminDetailHeader } from "../../../components/AdminDetailHeader";
import { AdminStatusPill } from "../../../components/AdminStatusPill";
import { CopyableId } from "../../../components/CopyableId";
import { workspaceStatus } from "./workspaceModel";

const WorkspaceSubtitle = ({ detail }: { detail: AdminWorkspaceDetail }) => (
  <span className='flex flex-wrap items-center gap-1.5'>
    {detail.org_id && detail.org_name ? (
      <Link
        to={ROUTES.ADMIN.ORG_DETAIL(detail.org_id)}
        className='inline-flex items-center gap-1.5 text-foreground/80 hover:text-foreground'
      >
        <BuildingsIcon className='size-3.5' />
        <span>{detail.org_name}</span>
        {detail.org_slug ? (
          <span className='font-mono text-muted-foreground text-xs'>/{detail.org_slug}</span>
        ) : null}
      </Link>
    ) : (
      <span className='text-muted-foreground'>No parent organization</span>
    )}
    <span aria-hidden>·</span>
    <span className='text-muted-foreground text-xs'>ws</span>
    <CopyableId value={detail.id} />
    {detail.org_id ? (
      <>
        <span aria-hidden>·</span>
        <span className='text-muted-foreground text-xs'>org</span>
        <CopyableId value={detail.org_id} />
      </>
    ) : null}
  </span>
);

/** The title block: name, parent org and ids, status, and the rename/delete actions. */
export const WorkspaceHeader = ({
  detail,
  onRename,
  onDelete
}: {
  detail: AdminWorkspaceDetail;
  onRename: () => void;
  onDelete: () => void;
}) => {
  const status = workspaceStatus(detail.status);
  return (
    <AdminDetailHeader
      icon={FolderOpenIcon}
      title={detail.name}
      subtitle={<WorkspaceSubtitle detail={detail} />}
      status={<AdminStatusPill tone={status.tone} label={status.label} />}
      actions={
        <>
          <Button variant='outline' size='sm' onClick={onRename}>
            <PencilSimpleIcon className='size-3.5' />
            Rename
          </Button>
          <Button
            variant='outline'
            size='sm'
            className='text-destructive hover:bg-destructive/10 hover:text-destructive'
            onClick={onDelete}
          >
            <TrashIcon className='size-3.5' />
            Delete
          </Button>
        </>
      }
    />
  );
};
