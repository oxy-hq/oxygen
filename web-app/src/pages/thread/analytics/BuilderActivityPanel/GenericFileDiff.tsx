import { CheckCircleIcon, XIcon } from "@phosphor-icons/react";
import { useMemo } from "react";

import type { BuilderFileChange } from "@/hooks/useBuilderActivity";
import { cn } from "@/libs/shadcn/utils";
import { computeLineDiff } from "./graphUtils";

export const GenericFileDiff = ({ change }: { change: BuilderFileChange }) => {
  const filename = change.filePath.split("/").pop() ?? change.filePath;
  const dir = change.filePath.includes("/")
    ? change.filePath.slice(0, change.filePath.lastIndexOf("/"))
    : "";
  const isNew = !change.oldContent;

  const { added, removed } = useMemo(() => {
    const ops = computeLineDiff(change.oldContent, change.newContent);
    return {
      added: ops.filter((op) => op.type === "add").length,
      removed: ops.filter((op) => op.type === "remove").length
    };
  }, [change.oldContent, change.newContent]);

  return (
    <div className='relative space-y-8'>
      <div className='space-y-1'>
        <div className='flex items-center gap-2'>
          <span className='font-semibold font-mono text-xs text-muted-foreground/60 uppercase tracking-eyebrow'>
            File Change
          </span>
          {change.status === "accepted" && (
            <span className='flex items-center gap-0.5 rounded bg-status-success-bg px-1.5 py-0.5 font-semibold text-xs text-status-success uppercase tracking-eyebrow'>
              <CheckCircleIcon className='h-2.5 w-2.5' /> Accepted
            </span>
          )}
          {change.status === "rejected" && (
            <span className='flex items-center gap-0.5 rounded bg-status-neutral-bg px-1.5 py-0.5 font-semibold text-xs text-status-neutral uppercase tracking-eyebrow'>
              <XIcon className='h-2.5 w-2.5' /> Skipped
            </span>
          )}
          {change.status === "pending" && (added > 0 || removed > 0) && (
            <span className='rounded bg-status-info-bg px-1.5 py-0.5 font-bold text-2xs text-status-info'>
              {isNew ? "new file" : `+${added} −${removed}`}
            </span>
          )}
        </div>
        {change.description && (
          <p className='text-muted-foreground text-xs'>{change.description}</p>
        )}
      </div>

      <div
        className={cn(
          "rounded-lg border-2 px-4 py-3 shadow-sm",
          change.status === "accepted"
            ? "border-status-success-line bg-status-success-bg"
            : change.status === "rejected"
              ? "border-status-neutral-line bg-status-neutral-bg"
              : "border-status-info-line bg-status-info-bg"
        )}
      >
        <p
          className={cn(
            "font-semibold font-mono text-xs uppercase tracking-eyebrow",
            change.status === "accepted"
              ? "text-status-success"
              : change.status === "rejected"
                ? "text-status-neutral"
                : "text-status-info"
          )}
        >
          {isNew ? "New File" : "Modified"}
        </p>
        <p className='font-bold text-foreground text-md'>{filename}</p>
        {dir && <p className='font-mono text-2xs text-muted-foreground'>{dir}/</p>}
        {(added > 0 || removed > 0) && (
          <p className='mt-0.5 text-2xs text-muted-foreground'>
            {added > 0 && <span className='text-status-success'>+{added} lines</span>}
            {added > 0 && removed > 0 && " · "}
            {removed > 0 && <span className='text-status-error'>−{removed} lines</span>}
          </p>
        )}
      </div>
    </div>
  );
};
