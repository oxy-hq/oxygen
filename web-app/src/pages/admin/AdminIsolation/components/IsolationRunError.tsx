import { useState } from "react";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "../../components/adminTone";

/**
 * A run's error: the first two lines in the list, the whole message on a click. A
 * failure is the most important text on the row, so it is never cut off for good.
 */
export function IsolationRunError({ runId, message }: { runId: string; message: string }) {
  const [open, setOpen] = useState(false);
  return (
    <button
      type='button'
      onClick={() => setOpen((o) => !o)}
      aria-expanded={open}
      className={cn(
        "block w-full text-left font-mono text-xs",
        ADMIN_TONE.danger.text,
        open ? "whitespace-pre-wrap break-words" : "line-clamp-2"
      )}
      data-testid={`admin-isolation-run-error-${runId}`}
    >
      {message}
    </button>
  );
}
