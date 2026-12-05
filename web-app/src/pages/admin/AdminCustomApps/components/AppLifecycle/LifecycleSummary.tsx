import type { ReactNode } from "react";
import type { AppLifecycle } from "@/hooks/api/customApps/deriveLifecycle";
import type { LifecycleSmoke } from "./LifecycleCard";
import { BuildLine, ChecksRow, SmokeRow } from "./LifecycleCardParts";

const Muted = ({ children }: { children: ReactNode }) => (
  <span className='text-muted-foreground'>{children}</span>
);

const ProductionBuild = ({ lifecycle }: { lifecycle: AppLifecycle }) => {
  if (lifecycle.liveBuild) {
    return <BuildLine build={lifecycle.liveBuild} promoted={lifecycle.lastPromoted} />;
  }
  return lifecycle.published ? (
    <Muted>Published, no build recorded</Muted>
  ) : (
    <Muted>Nothing in production — staging only</Muted>
  );
};

const StagingBuild = ({ lifecycle }: { lifecycle: AppLifecycle }) => {
  const { draftAhead, draftBuild } = lifecycle;
  if (draftAhead && draftBuild) {
    return (
      <span className='flex items-center gap-1.5'>
        <span className='size-1.5 shrink-0 rounded-full bg-warning' aria-hidden />
        <BuildLine build={draftBuild} />
        <span className='text-muted-foreground'>· ahead of production</span>
      </span>
    );
  }
  return <Muted>{draftBuild ? "Same as production" : "Nothing on staging"}</Muted>;
};

const HeldRow = ({ lifecycle }: { lifecycle: AppLifecycle }) => {
  const { heldCount, heldTruncated } = lifecycle;
  if (heldCount === null) return null;
  return (
    <>
      <dt className='text-muted-foreground'>Held</dt>
      <dd data-testid='app-lifecycle-held'>
        {heldTruncated ? `${heldCount}+` : heldCount}{" "}
        {heldCount === 1 && !heldTruncated ? "write" : "writes"} held on staging
      </dd>
    </>
  );
};

/** Production, its smoke, staging, checks and held writes, as one definition list. */
export const LifecycleSummary = ({
  lifecycle,
  checks,
  smoke
}: {
  lifecycle: AppLifecycle;
  checks?: ReactNode;
  smoke?: LifecycleSmoke;
}) => (
  <dl className='grid grid-cols-[max-content_minmax(0,1fr)] gap-x-3 gap-y-1 text-xs'>
    {/* "Production" and "Staging", the names the preview toolbar and the publish
        pipeline use (`published_to: staging`). This card said "Live" and "Draft"
        for the same two places, so one app was described in two vocabularies a
        panel apart. */}
    <dt className='text-muted-foreground'>Production</dt>
    <dd className='min-w-0 truncate' data-testid='app-lifecycle-live'>
      <ProductionBuild lifecycle={lifecycle} />
    </dd>

    <SmokeRow smoke={smoke} />

    <dt className='text-muted-foreground'>Staging</dt>
    <dd className='min-w-0 truncate' data-testid='app-lifecycle-draft'>
      <StagingBuild lifecycle={lifecycle} />
    </dd>

    <ChecksRow checks={checks} />

    <HeldRow lifecycle={lifecycle} />
  </dl>
);
