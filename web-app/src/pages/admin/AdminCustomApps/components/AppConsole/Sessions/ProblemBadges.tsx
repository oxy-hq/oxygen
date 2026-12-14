import {
  AppWindowIcon,
  CursorClickIcon,
  CursorIcon,
  type Icon as PhosphorIcon,
  PlugsIcon,
  WarningIcon
} from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE, type AdminTone } from "@/pages/admin/components/adminTone";
import type { MomentKind } from "./timeline";

/** How each kind of moment is drawn wherever it appears: list badge, marker, moment row. */
export const MOMENT_LOOK: Record<MomentKind, { icon: PhosphorIcon; tone: AdminTone }> = {
  screen: { icon: AppWindowIcon, tone: "muted" },
  rage: { icon: CursorClickIcon, tone: "warn" },
  error: { icon: WarningIcon, tone: "danger" },
  network: { icon: PlugsIcon, tone: "danger" }
};

/** A click nothing on the page answered: not a moment in the player, a count in the list. */
const DEAD_LOOK: { icon: PhosphorIcon; tone: AdminTone } = { icon: CursorIcon, tone: "warn" };

const plural = (n: number, one: string, many: string) =>
  `${n.toLocaleString()} ${n === 1 ? one : many}`;

/**
 * A session's trouble at a glance: rage clicks, uncaught errors, failed requests and
 * dead clicks, each shown only when there was some, so a clean session's row carries
 * nothing.
 */
export const ProblemBadges = ({
  rageClicks,
  errors,
  networkErrors,
  deadClicks,
  testId
}: {
  rageClicks: number;
  errors: number;
  networkErrors: number;
  deadClicks: number;
  testId: string;
}) => {
  const badges = [
    {
      id: "rage",
      look: MOMENT_LOOK.rage,
      n: rageClicks,
      title: plural(rageClicks, "rage click", "rage clicks")
    },
    { id: "errors", look: MOMENT_LOOK.error, n: errors, title: plural(errors, "error", "errors") },
    {
      id: "network",
      look: MOMENT_LOOK.network,
      n: networkErrors,
      title: plural(networkErrors, "failed request", "failed requests")
    },
    {
      id: "dead",
      look: DEAD_LOOK,
      n: deadClicks,
      title: plural(deadClicks, "dead click", "dead clicks")
    }
  ];
  return (
    <span className='flex items-center justify-end gap-1' data-testid={testId}>
      {badges
        .filter((b) => b.n > 0)
        .map((b) => {
          const { icon: Icon, tone } = b.look;
          return (
            <span
              key={b.id}
              title={b.title}
              data-testid={`${testId}-${b.id}`}
              className={cn(
                "inline-flex items-center gap-0.5 px-1 py-px font-medium text-[10px] tabular-nums",
                ADMIN_TONE[tone].bg,
                ADMIN_TONE[tone].text
              )}
            >
              <Icon className='size-3' aria-hidden />
              <span aria-hidden>{b.n.toLocaleString()}</span>
              {/* The glyph and the bare number say nothing to a screen reader. */}
              <span className='sr-only'>{b.title}</span>
            </span>
          );
        })}
    </span>
  );
};
