import { useState } from "react";
import { cn } from "@/libs/shadcn/utils";

/**
 * One failure reason in a list: the first two lines, and the rest on a click.
 *
 * The By-workspace table printed every reason whole, and a reconciliation reason is a
 * paragraph — about 900 characters a row on prod — so two workspaces filled a screen.
 * Clamped, a row shows where the failure says what it is; open, it prints in full
 * (`whitespace-pre-wrap`), so the end of it is always reachable. `CLAUDE.md`: "Clamp it
 * in a list; never cut it."
 */
export const ClampedReason = ({ reason }: { reason: string }) => {
  const [open, setOpen] = useState(false);
  return (
    <button
      type='button'
      onClick={() => setOpen((v) => !v)}
      aria-expanded={open}
      title={open ? "Show less" : "Show the whole reason"}
      data-testid='admin-workspace-health-row-reason'
      className={cn(
        "block w-full break-words text-left font-mono text-muted-foreground text-xs leading-relaxed hover:text-foreground focus-visible:text-foreground focus-visible:outline-none",
        // A table cell is `whitespace-nowrap`; a clamp needs the text to wrap first.
        open ? "whitespace-pre-wrap" : "line-clamp-2 whitespace-normal"
      )}
    >
      {reason}
    </button>
  );
};
