import {
  ArrowDownIcon,
  ArrowUpIcon,
  CaretDownIcon,
  CaretRightIcon,
  WarningIcon
} from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";

/**
 * The world model's small marks, as Phosphor icons and a dot in place of the ↓ ↑ ⚠ ●
 * characters they replaced. Each sits beside the words that say what it marks, so all
 * of them are decorative.
 */

/** A promotion's direction: down into the finer entity, up into the coarser one. */
export function DirectionArrow({ down, className }: { down: boolean; className?: string }) {
  const Glyph = down ? ArrowDownIcon : ArrowUpIcon;
  return <Glyph className={cn("size-3 shrink-0 text-info", className)} aria-hidden />;
}

/** A measure that cannot be safely re-aggregated. */
export function NonAdditiveMark() {
  return <WarningIcon className='size-2.5' aria-hidden />;
}

/** The observed-data dot: the "observed" kind's categorical colour, not a status. */
export function ObservedDot({ className }: { className?: string }) {
  return (
    <span
      aria-hidden
      className={cn("inline-block size-1.5 shrink-0 rounded-full bg-chart-cat-5", className)}
    />
  );
}

/** A row's disclosure: down while it is open, right while it is shut. */
export function DisclosureCaret({ open }: { open: boolean }) {
  const Glyph = open ? CaretDownIcon : CaretRightIcon;
  return <Glyph className='size-3' aria-hidden />;
}
