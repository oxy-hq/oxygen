import type { ReactNode } from "react";
import type { AppLifecycle } from "@/hooks/api/customApps/deriveLifecycle";
import { cn } from "@/libs/shadcn/utils";
import type { AppBuild } from "@/types/apps";
import type { SmokeLine } from "../AppConsole/BuildChecks/promoteGate";
import type { LifecycleActions } from "./actions";
import { LifecycleCardConfirm } from "./LifecycleCardConfirm";
import { LifecycleControls } from "./LifecycleControls";
import { LifecycleSummary } from "./LifecycleSummary";
import { LifecycleVerdictPill } from "./LifecycleVerdictPill";
import type { OverrideOffer } from "./planChecks";
import { useLifecycleConfirm } from "./useLifecycleConfirm";

/**
 * What a surface asks the card to show. `full` is the console and the dossier: the
 * live build, the draft-ahead line, held writes, and every verb. `row` is a table
 * cell — the partner fleet, an org's app list — verdict plus the verbs, one line.
 */
export type LifecycleVariant = "full" | "row";

/** The build an open confirm would put live, and by which verb. */
export interface LifecycleTarget {
  /** `app_builds.id`. */
  buildId: string;
  act: "promote" | "rollback" | "publish";
}

/** What a surface checked about the target, said inside the confirm. `hold` keeps
 *  the verb disabled until the check has answered. `override` is the offer to promote
 *  past the build's checks with a written reason, when the plan makes one. */
export interface LifecyclePreflight {
  notice: ReactNode;
  hold: boolean;
  override?: OverrideOffer;
}

/** Production's own smoke after a move, as a surface that reads it says it. */
export interface LifecycleSmoke {
  line: SmokeLine;
  /** Where its evidence is; absent, the chip is not a link. */
  to?: string;
  /** The build production served before, when the smoke failed and a rollback can
   *  still choose it. */
  rollback?: AppBuild | null;
}

/**
 * The lifecycle card — one component that answers "what is live, is it OK, and how do
 * I promote or roll back" wherever an app appears.
 *
 * Before this the same three questions were spread across four places with three
 * meanings: a Published/Draft card in Settings (publish / unpublish), "Make live" in the
 * build history (a pointer move to any build), a Switch on each partner row, and the
 * preview's channel toggle — which merely chose what the iframe framed, in the same
 * words. The card owns the verbs; the preview's switch now says Production / Staging.
 *
 * Presentational: data and verbs come in, the confirm is the only state it holds. The
 * admin and partner wrappers in `index.tsx` are what connect it to a backend.
 */
export const LifecycleCard = ({
  lifecycle,
  actions,
  orgSlug,
  variant = "full",
  className,
  onTargetChange,
  preflight,
  checks,
  promoteWaits,
  smoke
}: {
  lifecycle: AppLifecycle;
  actions: LifecycleActions;
  /** For the publish confirm's "Members of <org> can open it"; `null` when unknown. */
  orgSlug: string | null;
  variant?: LifecycleVariant;
  className?: string;
  /** Told which build the open confirm would put live, and `null` when it closes —
   *  so a surface that knows the app can check that build (the admin console's
   *  missing-secrets warning) and hand the answer back as `preflight`. */
  onTargetChange?: (target: LifecycleTarget | null) => void;
  preflight?: LifecyclePreflight;
  /** The staging build's checks, as a surface that reads them says it (the admin
   *  console's Checks row). Absent, the card has no Checks row. */
  checks?: ReactNode;
  /** A check the app requires is still open on the staging build: Promote waits. */
  promoteWaits?: boolean;
  /** Absent, the card has no Smoke row. */
  smoke?: LifecycleSmoke;
}) => {
  // The card's state: what is about to happen, and why a promote past the checks was
  // refused.
  const confirming = useLifecycleConfirm(onTargetChange);
  const { verdict } = lifecycle;

  const controls = (
    <LifecycleControls
      lifecycle={lifecycle}
      actions={actions}
      orgSlug={orgSlug}
      ask={confirming.ask}
      promoteWaits={promoteWaits}
      smoke={smoke}
    />
  );

  const dialog = (
    <LifecycleCardConfirm confirming={confirming} busy={actions.pending} preflight={preflight} />
  );

  if (variant === "row") {
    return (
      <div
        className={cn("flex flex-wrap items-center justify-between gap-2", className)}
        data-testid='app-lifecycle'
        data-variant='row'
      >
        <LifecycleVerdictPill verdict={verdict} compact data-testid='app-lifecycle-verdict' />
        {controls}
        {dialog}
      </div>
    );
  }

  return (
    <div
      className={cn("flex flex-col gap-3 border border-border/60 bg-card p-3", className)}
      data-testid='app-lifecycle'
      data-variant='full'
    >
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <LifecycleVerdictPill verdict={verdict} data-testid='app-lifecycle-verdict' />
        {controls}
      </div>

      <LifecycleSummary lifecycle={lifecycle} checks={checks} smoke={smoke} />
      {dialog}
    </div>
  );
};
