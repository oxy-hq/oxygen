import type { AppLifecycle } from "@/hooks/api/customApps/deriveLifecycle";
import type { AppBuild } from "@/types/apps";
import type { LifecycleActions } from "./actions";
import type { LifecycleSmoke } from "./LifecycleCard";
import { RollbackMenu } from "./LifecycleCardParts";
import {
  PromoteButton,
  PublishButton,
  RollbackBeforeButton,
  UnpublishButton
} from "./LifecycleCardVerbs";
import { LIFECYCLE_COPY } from "./lifecycleCopy";
import type { ConfirmedRun, LifecycleConfirming } from "./useLifecycleConfirm";

/**
 * What a failed production smoke changes about the verbs: going back is the first
 * thing to offer, to the build production served before (`before`) when that is
 * known, else through the menu of every retained build (`menuFirst`).
 */
function rollbackAfterSmoke(smoke: LifecycleSmoke | undefined, canRollback: boolean | undefined) {
  const smokeFailed = smoke?.line.state === "failed" && !!canRollback;
  const before = smokeFailed ? (smoke?.rollback ?? null) : null;
  return { smokeFailed, before, menuFirst: smokeFailed && !before };
}

/**
 * Which verbs apply, from the lifecycle alone. A verb the surface did not provide
 * (no `actions.rollbackTo` on the partner console) renders nothing.
 */
function availableVerbs(
  lifecycle: AppLifecycle,
  actions: LifecycleActions,
  smoke: LifecycleSmoke | undefined
) {
  const { draftBuild, draftAhead, published, builds } = lifecycle;
  const canPromote = published && draftAhead && draftBuild && actions.promoteDraft;
  // The partner console knows no builds, so it may publish on the publish fact alone;
  // the admin console, which does, only offers it when there is a draft to point at.
  const canPublish = !published && actions.publish && (builds.length === 0 || draftBuild);
  const rollbackTargets = builds.filter((b) => !b.is_published);
  const canRollback = published && actions.rollbackTo && rollbackTargets.length > 0;
  const canUnpublish = published && actions.unpublish;
  return {
    canPromote,
    canPublish,
    rollbackTargets,
    canRollback,
    canUnpublish,
    ...rollbackAfterSmoke(smoke, canRollback)
  };
}

/** The card's verbs, each only when the lifecycle and the surface both offer it. */
export const LifecycleControls = ({
  lifecycle,
  actions,
  orgSlug,
  ask,
  promoteWaits,
  smoke
}: {
  lifecycle: AppLifecycle;
  actions: LifecycleActions;
  orgSlug: string | null;
  ask: LifecycleConfirming["ask"];
  promoteWaits?: boolean;
  smoke?: LifecycleSmoke;
}) => {
  const { draftBuild, liveBuild } = lifecycle;
  const liveId = liveBuild?.build_id ?? null;
  const verbs = availableVerbs(lifecycle, actions, smoke);

  const askRollback = (b: AppBuild) =>
    ask(
      LIFECYCLE_COPY.rollback(b.build_id, liveId),
      () => (actions.rollbackTo as (b: AppBuild) => Promise<void>)(b),
      { buildId: b.id, act: "rollback" }
    );

  return (
    <div className='flex flex-wrap items-center gap-1.5' data-testid='app-lifecycle-actions'>
      {verbs.before && (
        <RollbackBeforeButton
          build={verbs.before}
          disabled={actions.pending}
          onPick={askRollback}
        />
      )}
      {verbs.canPromote && draftBuild && (
        <PromoteButton
          waits={promoteWaits}
          secondary={verbs.smokeFailed}
          disabled={actions.pending}
          onClick={() =>
            ask(
              LIFECYCLE_COPY.promote(draftBuild.build_id, liveId),
              actions.promoteDraft as ConfirmedRun,
              { buildId: draftBuild.id, act: "promote" }
            )
          }
        />
      )}
      {verbs.canPublish && (
        <PublishButton
          disabled={actions.pending}
          onClick={() =>
            ask(
              LIFECYCLE_COPY.publish(orgSlug),
              actions.publish as () => Promise<void>,
              // A first publish with a draft makes that draft live.
              draftBuild ? { buildId: draftBuild.id, act: "publish" } : undefined
            )
          }
        />
      )}
      {verbs.canRollback && (
        <RollbackMenu
          targets={verbs.rollbackTargets}
          disabled={actions.pending}
          primary={verbs.menuFirst}
          onPick={askRollback}
        />
      )}
      {verbs.canUnpublish && (
        <UnpublishButton
          disabled={actions.pending}
          onClick={() => ask(LIFECYCLE_COPY.unpublish(), actions.unpublish as () => Promise<void>)}
        />
      )}
    </div>
  );
};
