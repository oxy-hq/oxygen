import { CheckIcon, XIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";

/**
 * The tick or the cross beside a word that says which ("All checks passed",
 * "failed"): the Phosphor glyphs that replace the ✓ / ✕ stand-ins, sized to sit in
 * a line of text. Decorative — the word beside it carries the meaning.
 */
export function OkMark({ ok, className }: { ok: boolean; className?: string }) {
  const Glyph = ok ? CheckIcon : XIcon;
  return <Glyph className={cn("size-3.5 shrink-0", className)} aria-hidden />;
}
