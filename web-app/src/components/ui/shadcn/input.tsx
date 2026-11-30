import type * as React from "react";

import { cn } from "@/libs/shadcn/utils";

/**
 * The design system's compact field (the SDK's `oxy-ui-field oxy-ui-field--sm`): 32px, the field
 * fill on the 3:1 field edge; focus moves the edge to the focus colour. 16px text under `md`, so
 * iOS does not zoom a touch screen's field.
 */
function Input({ className, type, ...props }: React.ComponentProps<"input">) {
  return (
    <input
      type={type}
      data-slot='input'
      className={cn(
        "flex h-8 w-full min-w-0 border border-input bg-field px-3 py-1 text-base text-foreground outline-none transition-[color,border-color] selection:bg-brand-subtle selection:text-foreground file:inline-flex file:h-7 file:border-0 file:bg-transparent file:font-medium file:text-foreground file:text-md placeholder:text-muted-foreground disabled:pointer-events-none disabled:cursor-not-allowed disabled:bg-muted disabled:text-disabled-foreground md:text-md",
        "focus-visible:border-(--focus-ring-color)",
        "aria-invalid:border-status-error",
        className
      )}
      {...props}
    />
  );
}

export { Input };
