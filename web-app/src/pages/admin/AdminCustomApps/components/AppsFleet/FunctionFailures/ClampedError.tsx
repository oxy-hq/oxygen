import { useState } from "react";
import { cn } from "@/libs/shadcn/utils";

/**
 * A failure's text, two lines in the list and the whole of it on a click: it is cut for the
 * list's sake, never for good, so the reader can always reach the last character.
 */
export const ClampedError = ({
  text,
  "data-testid": testId
}: {
  text: string;
  "data-testid": string;
}) => {
  const [open, setOpen] = useState(false);
  return (
    <button
      type='button'
      aria-expanded={open}
      onClick={() => setOpen((was) => !was)}
      data-testid={testId}
      className={cn(
        "block w-full break-words text-left font-mono text-muted-foreground text-xs focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
        open ? "whitespace-pre-wrap" : "line-clamp-2"
      )}
    >
      {text}
    </button>
  );
};
