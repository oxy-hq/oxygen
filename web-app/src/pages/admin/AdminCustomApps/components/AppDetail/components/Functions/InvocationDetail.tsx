import { ClipboardTextIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { FunctionInvocation } from "@/types/apps";
import { InvocationCalls } from "../CallWaterfall/InvocationCalls";

/** What an open row shows: the whole error, the call waterfall, and "Copy for an agent". */
export const InvocationDetail = ({
  id,
  appId,
  iv,
  canCopy,
  onCopy
}: {
  id: string;
  appId: string;
  iv: FunctionInvocation;
  /** The row has the app and function the brief needs. */
  canCopy: boolean;
  onCopy: () => void;
}) => (
  <div id={id} className='flex flex-col gap-2 pb-2 pl-5'>
    {/* The error is the most important text in the row and the one the row
        has least room for. Truncated with only a `title`, its cause sat past
        the cut on every row of the 2026-10-21 outage (`… could not open a
        tr…`), and a tooltip is unreadable for a stack and uncopyable. */}
    {iv.error && (
      <pre
        className={cn(
          "max-h-60 overflow-auto whitespace-pre-wrap break-words bg-muted/40 px-3 py-2 font-mono text-xs leading-relaxed",
          ADMIN_TONE.danger.text
        )}
        data-testid='admin-app-function-invocation-error-full'
      >
        {iv.error}
      </pre>
    )}
    <InvocationCalls appId={appId} invocationId={iv.id} />
    {iv.failed && canCopy && (
      <div>
        <Button
          variant='outline'
          size='sm'
          className='h-6 gap-1.5 px-2 text-xs'
          onClick={onCopy}
          data-testid='admin-app-invocation-copy'
        >
          <ClipboardTextIcon className='size-3' />
          Copy for an agent
        </Button>
      </div>
    )}
  </div>
);
