import {
  CheckIcon,
  CodeSimpleIcon,
  CopyIcon,
  EyeIcon,
  EyeSlashIcon,
  NotePencilIcon,
  ShareNetworkIcon,
  TrashIcon,
  UserIcon,
  UsersIcon
} from "@phosphor-icons/react";
import { formatDistanceToNow } from "date-fns";
import type React from "react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import useCurrentProjectBranch from "@/hooks/useCurrentProjectBranch";
import { cn } from "@/libs/shadcn/utils";
import { SecretService } from "@/services/secretService";
import type { Secret } from "@/types/secret";
import { DOTS, type UnifiedRow } from "../types";
import { AvailableTo } from "./AvailableTo";

interface SecretDetailDialogProps {
  row: UnifiedRow | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Change which apps read a workspace secret. */
  onShare: (row: UnifiedRow) => void;
  /** Move an app's own secret to the workspace, so other apps can read it. */
  onLift: (row: UnifiedRow) => void;
  onEdit: (secret: Secret) => void;
  onDelete: (row: UnifiedRow) => void;
}

const DetailField: React.FC<React.PropsWithChildren<{ label: string }>> = ({ label, children }) => (
  <div className='flex items-start gap-3 border-border/60 border-b py-3 last:border-0'>
    <span className='font-semibold w-20 shrink-0 pt-0.5 text-muted-foreground text-xs uppercase tracking-eyebrow'>
      {label}
    </span>
    <div className='min-w-0 flex-1 text-md'>{children}</div>
  </div>
);

/**
 * Detail view for a single secret: the masked value with reveal + copy, who
 * reads it (and, for a workspace secret, the way to change that), last-updated
 * metadata, and the edit / delete actions.
 */
export const SecretDetailDialog: React.FC<SecretDetailDialogProps> = ({
  row,
  open,
  onOpenChange,
  onShare,
  onLift,
  onEdit,
  onDelete
}) => {
  const { project } = useCurrentProjectBranch();
  const [revealed, setRevealed] = useState<string | undefined>(undefined);
  const [revealLoading, setRevealLoading] = useState(false);
  const [copied, setCopied] = useState(false);

  // Reset transient state whenever the target row changes or the dialog closes.
  // row.key/open are the intended reset triggers even though the body only calls
  // (stable) setters.
  // biome-ignore lint/correctness/useExhaustiveDependencies: intentional reset triggers
  useEffect(() => {
    setRevealed(undefined);
    setRevealLoading(false);
    setCopied(false);
  }, [row?.key, open]);

  if (!row) {
    return null;
  }

  const isRevealed = revealed !== undefined;
  const date = row.secretInfo?.updated_at;
  const updatedBy = row.secretInfo?.updated_by_email ?? row.secretInfo?.created_by_email;
  const displayValue = isRevealed ? revealed : DOTS;

  const handleReveal = async () => {
    if (isRevealed) {
      setRevealed(undefined);
      return;
    }
    setRevealLoading(true);
    try {
      const value = await SecretService.revealSecret(project.id, row.secretInfo.id);
      setRevealed(value);
    } catch {
      toast.error("Failed to reveal secret value");
    } finally {
      setRevealLoading(false);
    }
  };

  const handleCopy = async () => {
    let value = revealed;
    if (value === undefined) {
      try {
        value = await SecretService.revealSecret(project.id, row.secretInfo.id);
      } catch {
        toast.error("Failed to copy secret value");
        return;
      }
    }
    try {
      await navigator.clipboard.writeText(value);
    } catch {
      toast.error("Failed to copy to clipboard");
      return;
    }
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className='sm:max-w-md'>
        <DialogHeader>
          <DialogTitle className='flex items-center gap-2 pr-6'>
            <CodeSimpleIcon className='size-4 shrink-0 text-muted-foreground/60' />
            <span className='min-w-0 break-all font-mono text-base'>{row.name}</span>
          </DialogTitle>
        </DialogHeader>

        <div className='flex flex-col'>
          <DetailField label='Value'>
            <div className='flex items-center gap-2'>
              <span
                className={cn(
                  "min-w-0 flex-1 break-all font-mono text-md",
                  isRevealed ? "text-foreground" : "text-muted-foreground/70 tracking-widest"
                )}
              >
                {displayValue}
              </span>
              <div className='-mr-1 flex shrink-0 items-center gap-0.5'>
                <Button
                  variant='ghost'
                  size='sm'
                  className='size-7 p-0'
                  onClick={handleReveal}
                  disabled={revealLoading}
                  title={isRevealed ? "Hide value" : "Reveal value"}
                >
                  {isRevealed ? (
                    <EyeSlashIcon className='size-3.5' />
                  ) : (
                    <EyeIcon className='size-3.5' />
                  )}
                </Button>
                <Button
                  variant='ghost'
                  size='sm'
                  className='size-7 p-0'
                  onClick={handleCopy}
                  title='Copy value'
                >
                  {copied ? (
                    <CheckIcon className='size-3.5 text-success' />
                  ) : (
                    <CopyIcon className='size-3.5' />
                  )}
                </Button>
              </div>
            </div>
          </DetailField>

          <DetailField label='Read by'>
            <div className='flex flex-col gap-2'>
              <AvailableTo row={row} />
              <span className='text-muted-foreground text-xs'>
                {row.app ? (
                  <>
                    Only this app reads it, as <code>ctx.env.{row.name}</code>.
                  </>
                ) : row.sharedWith.length > 0 ? (
                  <>
                    Each app reads it as <code>ctx.env.{row.name}</code> — one value, rotated here.
                  </>
                ) : (
                  "No app reads it yet. Choose the apps that should."
                )}
              </span>
              {row.app ? (
                <Button
                  variant='outline'
                  size='sm'
                  className='w-fit'
                  onClick={() => onLift(row)}
                  data-testid='secret-detail-lift'
                >
                  <UsersIcon className='size-3.5' />
                  Share with more apps
                </Button>
              ) : (
                <Button
                  variant='outline'
                  size='sm'
                  className='w-fit'
                  onClick={() => onShare(row)}
                  data-testid='secret-detail-share'
                >
                  <ShareNetworkIcon className='size-3.5' />
                  {row.sharedWith.length > 0 ? "Change apps" : "Choose apps"}
                </Button>
              )}
            </div>
          </DetailField>

          {row.secretInfo?.description && (
            <DetailField label='Description'>
              <span className='text-muted-foreground'>{row.secretInfo.description}</span>
            </DetailField>
          )}

          {date && (
            <DetailField label='Updated'>
              <div className='flex flex-col gap-0.5 text-muted-foreground'>
                <span>{formatDistanceToNow(new Date(date), { addSuffix: true })}</span>
                {updatedBy && (
                  <span className='flex items-center gap-1 text-muted-foreground/70 text-xs'>
                    <UserIcon className='size-3 shrink-0' />
                    <span className='break-all'>{updatedBy}</span>
                  </span>
                )}
              </div>
            </DetailField>
          )}
        </div>

        <DialogFooter className='sm:justify-between'>
          <Button
            variant='ghost'
            size='sm'
            className='text-destructive hover:bg-destructive/10 hover:text-destructive'
            onClick={() => onDelete(row)}
          >
            <TrashIcon className='size-4' />
            Delete
          </Button>
          <Button size='sm' onClick={() => onEdit(row.secretInfo)}>
            <NotePencilIcon className='size-4' />
            Edit
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};
