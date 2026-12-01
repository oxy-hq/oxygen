import type * as React from "react";
import { cx } from "@oxy-hq/sdk/ui";
import { initials } from "./format";

/**
 * A person's initials in a circle, tinted by their name so the same person keeps their
 * colour from row to panel. The theme's categorical hues, at the strength the platform's
 * monograms use; the letters stay in the foreground colour for contrast.
 */
const TINTS = [
  "var(--chart-cat-1)",
  "var(--chart-cat-2)",
  "var(--chart-cat-3)",
  "var(--chart-cat-4)",
  "var(--chart-cat-5)",
  "var(--chart-cat-6)"
];

function tintOf(seed: string): string {
  let hash = 0;
  for (const ch of seed) hash = (hash * 31 + (ch.codePointAt(0) ?? 0)) >>> 0;
  return TINTS[hash % TINTS.length] ?? TINTS[0];
}

export function Avatar({
  name,
  seed,
  size = "md",
  className
}: {
  name: string;
  /** What keeps the colour: the person's id. */
  seed: string;
  size?: "md" | "lg";
  className?: string;
}) {
  return (
    <span
      aria-hidden
      className={cx("people-avatar", size === "lg" && "people-avatar--lg", className)}
      style={{ "--people-avatar-tint": tintOf(seed) } as React.CSSProperties}
    >
      {initials(name)}
    </span>
  );
}
