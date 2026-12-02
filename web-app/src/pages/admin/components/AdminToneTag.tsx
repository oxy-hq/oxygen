import { cn } from "@/libs/shadcn/utils";
import type { AdminTone } from "./adminTone";
import { ADMIN_TONE } from "./adminTone";

/** What a column row's one trailing signal says, when it says anything. */
export interface AdminProblem {
  label: string;
  tone: Extract<AdminTone, "warn" | "danger">;
}

/**
 * The one toned word a column-browser row may end with: the worst thing about it.
 *
 * A flat block in the tone's own `bg` and `text`, the size of a `text-3xs` word, so a
 * column of names reads as names and only the rows with something wrong carry colour.
 * Healthy rows end in a quiet count or nothing, never in a green word.
 */
export const AdminToneTag = ({
  problem,
  title,
  "data-testid": testId
}: {
  problem: AdminProblem;
  title?: string;
  "data-testid"?: string;
}) => {
  const tone = ADMIN_TONE[problem.tone];
  return (
    <span
      className={cn("shrink-0 px-1 py-px font-medium text-3xs tabular-nums", tone.bg, tone.text)}
      title={title}
      data-testid={testId}
    >
      {problem.label}
    </span>
  );
};
