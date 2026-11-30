import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import type * as React from "react";

import { focusRing } from "@/components/ui/reference/tokens";
import { cn } from "@/libs/shadcn/utils";

/**
 * The design system's tag (the SDK's `oxy-ui-tag`): 11px semibold tabular on its tone's tint; the
 * tint is the mark. There is no black chip in the system: `default` and `secondary` are the
 * neutral tone, `destructive` the error tone, `outline` a hairline with dim ink. The tones are the
 * SDK's `ui.chip[tone]`: a status always prints its word, the tint only says it again.
 */
const badgeVariants = cva(
  `inline-flex w-fit shrink-0 items-center justify-center gap-1 overflow-hidden whitespace-nowrap border px-1.5 py-px font-semibold text-2xs tabular-nums transition-colors ${focusRing} aria-invalid:border-status-error [&>svg]:pointer-events-none [&>svg]:size-3`,
  {
    variants: {
      variant: {
        default: "border-transparent bg-status-neutral-bg text-status-neutral",
        secondary: "border-transparent bg-status-neutral-bg text-status-neutral",
        destructive: "border-transparent bg-status-error-bg text-status-error",
        success: "border-transparent bg-status-success-bg text-status-success",
        warning: "border-transparent bg-status-warning-bg text-status-warning",
        error: "border-transparent bg-status-error-bg text-status-error",
        info: "border-transparent bg-status-info-bg text-status-info",
        neutral: "border-transparent bg-status-neutral-bg text-status-neutral",
        outline: "border-border-subtle text-dim-foreground [a&]:hover:bg-row-hover"
      }
    },
    defaultVariants: {
      variant: "default"
    }
  }
);

function Badge({
  className,
  variant,
  asChild = false,
  ...props
}: React.ComponentProps<"span"> & VariantProps<typeof badgeVariants> & { asChild?: boolean }) {
  const Comp = asChild ? Slot : "span";

  return (
    <Comp data-slot='badge' className={cn(badgeVariants({ variant }), className)} {...props} />
  );
}

export { Badge, badgeVariants };
