import {
  CheckCircleIcon,
  ClockIcon,
  FolderMinusIcon,
  FolderOpenIcon,
  FolderPlusIcon,
  XIcon
} from "@phosphor-icons/react";
import { eyebrow } from "@/components/ui/reference/tokens";
import type { ArtifactItem } from "@/hooks/analyticsSteps";
import { parseToolJson } from "../analyticsArtifactHelpers";

function OperationIcon({ operation }: { operation: string }) {
  if (operation === "create") return <FolderPlusIcon className='h-4 w-4 text-muted-foreground' />;
  if (operation === "delete") return <FolderMinusIcon className='h-4 w-4 text-muted-foreground' />;
  return <FolderOpenIcon className='h-4 w-4 text-muted-foreground' />;
}

export const ManageDirectoryView = ({ item }: { item: ArtifactItem }) => {
  const input = parseToolJson<{
    operation?: string;
    path?: string;
    new_path?: string;
    description?: string;
  }>(item.toolInput);
  const output = parseToolJson<{ answer?: string; status?: string }>(item.toolOutput);

  const operation = input?.operation ?? "unknown";
  const path = input?.path ?? "?";
  const newPath = input?.new_path;
  const description = input?.description;

  const answer = output?.answer;
  const isPending = !answer && output?.status === "awaiting_response";
  const accepted = typeof answer === "string" && answer.toLowerCase().includes("accept");
  const rejected = typeof answer === "string" && answer.toLowerCase().includes("reject");

  return (
    <div className='flex h-full flex-col gap-4 overflow-auto p-4'>
      <div className='rounded border bg-muted/30 px-2.5 py-2'>
        <p className={eyebrow}>Status</p>
        <div className='mt-0.5 flex items-center gap-1.5'>
          {isPending ? (
            <>
              <ClockIcon className='h-3.5 w-3.5 text-status-warning' />
              <p className='font-medium text-xs'>Awaiting confirmation</p>
            </>
          ) : accepted ? (
            <>
              <CheckCircleIcon className='h-3.5 w-3.5 text-status-success' />
              <p className='font-medium text-xs'>Accepted</p>
            </>
          ) : rejected ? (
            <>
              <XIcon className='h-3.5 w-3.5 text-status-error' />
              <p className='font-medium text-xs'>Rejected</p>
            </>
          ) : (
            <>
              <CheckCircleIcon className='h-3.5 w-3.5 text-status-success' />
              <p className='font-medium text-xs'>Completed</p>
            </>
          )}
        </div>
      </div>

      <div className='grid grid-cols-1 gap-2'>
        <div className='rounded border bg-muted/30 px-2.5 py-2'>
          <p className={eyebrow}>Operation</p>
          <div className='mt-0.5 flex items-center gap-1.5'>
            <OperationIcon operation={operation} />
            <p className='font-medium font-mono text-xs capitalize'>{operation}</p>
          </div>
        </div>

        <div className='rounded border bg-muted/30 px-2.5 py-2'>
          <p className={eyebrow}>Path</p>
          <p className='mt-0.5 break-all font-medium font-mono text-xs'>{path}</p>
        </div>

        {newPath && (
          <div className='rounded border bg-muted/30 px-2.5 py-2'>
            <p className={eyebrow}>New Path</p>
            <p className='mt-0.5 break-all font-medium font-mono text-xs'>{newPath}</p>
          </div>
        )}
      </div>

      {description && (
        <div>
          <p className='mb-1.5 font-medium text-muted-foreground text-xs'>Description</p>
          <div className='rounded border bg-muted/20 px-3 py-2'>
            <p className='whitespace-pre-wrap text-xs'>{description}</p>
          </div>
        </div>
      )}
    </div>
  );
};
