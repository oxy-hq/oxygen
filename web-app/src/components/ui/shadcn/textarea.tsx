import type * as React from "react";

import { cn } from "@/libs/shadcn/utils";

interface TextareaProps extends React.ComponentProps<"textarea"> {
  noFocusRing?: boolean;
}

/** The design system's field (the SDK's `oxy-ui-field`), grown to its content. */
function Textarea({ className, noFocusRing = false, ...props }: TextareaProps) {
  return (
    <textarea
      data-slot='textarea'
      className={cn(
        "field-sizing-content flex min-h-16 w-full border border-input bg-field px-3 py-2 text-base text-foreground outline-none transition-[color,border-color] placeholder:text-muted-foreground disabled:cursor-not-allowed disabled:bg-muted disabled:text-disabled-foreground aria-invalid:border-status-error md:text-md",
        !noFocusRing && "focus-visible:border-(--focus-ring-color)",
        className
      )}
      {...props}
    />
  );
}

export { Textarea };
