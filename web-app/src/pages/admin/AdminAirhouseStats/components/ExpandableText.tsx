import { useState } from "react";
import { cn } from "@/libs/shadcn/utils";

/**
 * Text clamped to two lines that opens to the whole of it on a click. A statement or an
 * error is cut for the list's sake, never for good: the reader can always reach the last
 * character.
 */
export const ExpandableText = ({
  text,
  mono = false,
  "data-testid": testId
}: {
  text: string;
  mono?: boolean;
  "data-testid"?: string;
}) => {
  const [open, setOpen] = useState(false);
  return (
    <button
      type='button'
      aria-expanded={open}
      onClick={() => setOpen((was) => !was)}
      data-testid={testId}
      className={cn(
        "block w-full text-left [overflow-wrap:anywhere] text-xs focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
        mono && "font-mono",
        open ? "whitespace-pre-wrap" : "line-clamp-2"
      )}
    >
      {text}
    </button>
  );
};
