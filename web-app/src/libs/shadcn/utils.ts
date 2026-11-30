import { type ClassValue, clsx } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

// The design system's type scale (`styles/reference/theme.css`). tailwind-merge reads the
// SDK's `text-3xs`, `text-2xs` and `text-md` as sizes already (t-shirt names), but not the
// `text-ref-*` recipes: unregistered, it takes one for a text colour and drops it whenever
// a colour follows (`text-ref-sm text-muted-foreground`). `utils.test.ts` holds both.
const twMerge = extendTailwindMerge({
  extend: {
    theme: { text: ["ref-2xl", "ref-xl", "ref-base", "ref-md", "ref-sm", "ref-xs", "ref-2xs"] }
  }
});

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
