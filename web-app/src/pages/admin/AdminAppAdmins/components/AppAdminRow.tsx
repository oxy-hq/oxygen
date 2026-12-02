import { PencilSimpleIcon, TrashIcon } from "@phosphor-icons/react";
import { Badge } from "@/components/ui/shadcn/badge";
import { Button } from "@/components/ui/shadcn/button";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { ROLE_LABELS } from "@/hooks/api/access/useAppAdmins";
import { timeAgo } from "@/libs/utils/date";
import type { AppAdmin } from "@/types/access";
import { countOf } from "../../utils";

/** "3d ago", with the exact time on hover: a full timestamp in two columns pushed the
 *  row's actions off the right edge. */
const GrantedAt = ({ value }: { value: string }) => (
  <span title={new Date(value).toLocaleString()}>{timeAgo(value)}</span>
);

/**
 * One platform grant. A row the caller may edit ends in Edit and Remove; one they may not
 * says so in words where the controls would be, with the reason on hover.
 */
export const AppAdminRow = ({
  admin,
  isYou,
  onEdit,
  onRemove
}: {
  admin: AppAdmin;
  isYou: boolean;
  onEdit: () => void;
  onRemove: () => void;
}) => (
  <TableRow className='hover:bg-muted/40' data-testid={`admin-app-admins-row-${admin.id}`}>
    <TableCell className='font-mono text-xs'>
      {admin.email}
      {/* Naming it beats leaving the operator to work out why their own
          row is the one they cannot touch. */}
      {isYou && <span className='ml-1.5 text-xs text-muted-foreground'>You</span>}
    </TableCell>
    <TableCell>
      <Badge
        variant={admin.role === "global_admin" ? "default" : "outline"}
        title={admin.capabilities.join(", ")}
      >
        {ROLE_LABELS[admin.role] ?? admin.role}
      </Badge>
    </TableCell>
    <TableCell className='text-xs'>
      {admin.scope_all ? (
        <span className='text-muted-foreground'>All organizations</span>
      ) : (
        <span className='tabular-nums'>{countOf(admin.scope_org_ids.length, "organization")}</span>
      )}
    </TableCell>
    <TableCell>
      {admin.granted_by ? (
        <Badge variant='outline'>Manual</Badge>
      ) : (
        <Badge variant='outline' className='text-muted-foreground'>
          Env seed
        </Badge>
      )}
    </TableCell>
    <TableCell className='text-muted-foreground text-xs tabular-nums'>
      <GrantedAt value={admin.created_at} />
    </TableCell>
    <TableCell className='text-muted-foreground text-xs tabular-nums'>
      {/* A grant is upserted in place, so "Added" alone leaves the role
          beside it unexplained. Em-dash when it has never changed. */}
      {admin.updated_at === admin.created_at ? "—" : <GrantedAt value={admin.updated_at} />}
    </TableCell>
    <TableCell>
      <GrantActions admin={admin} onEdit={onEdit} onRemove={onRemove} />
    </TableCell>
  </TableRow>
);

/**
 * The last cell: Edit and Remove, or why this grant is not yours to change.
 *
 * A row you may not change says so in words, once, instead of drawing two disabled icons:
 * on a deployment where most grants are env-seeded Global Admins that was 36 greyed-out
 * buttons, a column of controls that do nothing. The reason is on the note's hover.
 */
const GrantActions = ({
  admin,
  onEdit,
  onRemove
}: {
  admin: AppAdmin;
  onEdit: () => void;
  onRemove: () => void;
}) =>
  admin.can_manage ? (
    <div className='flex items-center gap-1'>
      <Button
        variant='ghost'
        size='icon'
        onClick={onEdit}
        aria-label={`Edit ${admin.email}`}
        data-testid='admin-app-admins-edit'
      >
        <PencilSimpleIcon className='size-4 text-muted-foreground' />
      </Button>
      <Button
        variant='ghost'
        size='icon'
        onClick={onRemove}
        aria-label={`Remove ${admin.email}`}
        data-testid='admin-app-admins-remove'
      >
        <TrashIcon className='size-4 text-muted-foreground' />
      </Button>
    </div>
  ) : (
    <span
      className='whitespace-nowrap text-muted-foreground text-xs'
      title={`${admin.email} holds a grant at or above your own. Only a Global Owner can change it.`}
      data-testid='admin-app-admins-read-only'
    >
      {admin.granted_by ? "Read-only" : "Env seed (read-only)"}
    </span>
  );
