import { cva } from "class-variance-authority";
import { focusRingBare } from "@/components/ui/reference/tokens";

/**
 * The design system's buttons (the SDK's `oxy-ui-btn` recipes, sdk/typescript/src/ui/base.css
 * "Buttons"): every button is a solid surface on a hairline and hover moves the fill; one weight,
 * 500. The primary is the brand fill, one per surface; everything beside it is the button surface.
 * Desk controls are 32px; `lg` is the 44px touch size. The focus ring is the one ring, 1.5px of
 * the focus colour, with the outline made transparent rather than removed so Windows High
 * Contrast still draws one.
 */
export const buttonVariants = cva(
  `inline-flex items-center justify-center gap-1.5 font-medium whitespace-nowrap border border-transparent transition-[color,background-color,border-color,opacity] duration-(--duration-fast) disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg:not([class*='size-'])]:size-4 shrink-0 [&_svg]:shrink-0 ${focusRingBare} aria-invalid:border-destructive`,
  {
    variants: {
      variant: {
        /** The action the surface exists to offer: the brand fill, a 1px band of page between it and its ring. */
        default:
          "bg-brand text-inverse-foreground hover:bg-brand-hover focus-visible:ring-offset-1 focus-visible:ring-offset-background",
        destructive:
          "bg-destructive text-destructive-foreground hover:bg-destructive/90 focus-visible:ring-offset-1 focus-visible:ring-offset-background",
        /** The secondary: the button surface on a hairline. */
        outline: "border-border-subtle bg-btn-surface text-foreground hover:bg-btn-surface-hover",
        secondary: "border-border-subtle bg-btn-surface text-foreground hover:bg-btn-surface-hover",
        ghost: "text-foreground hover:bg-row-hover",
        link: "text-link underline-offset-4 hover:underline",
        white: "border-border-subtle bg-btn-surface text-foreground hover:bg-btn-surface-hover"
      },
      size: {
        // `t-button` is unlayered, so it outranks any `text-*` utility: only the desk sizes
        // take it, and the touch size reads the SDK's 16px (`oxy-ui-btn--lg`) as `text-base`.
        default: "h-8 px-3 t-button",
        sm: "h-8 px-3 t-button",
        lg: "h-11 gap-2 px-4 text-base",
        icon: "size-8 t-button"
      }
    },
    defaultVariants: {
      variant: "default",
      size: "default"
    }
  }
);
