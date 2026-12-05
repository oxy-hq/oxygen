import type { MonitorTenantDetail } from "@/services/api/airhouseMonitor";
import { countOf } from "../../../utils";
import { FinishedTable } from "../activity/FinishedTable";
import { RunningTable } from "../activity/RunningTable";
import { TopTable } from "../activity/TopTable";
import { MonitorSection } from "../MonitorSection";
import { SourceNotRead } from "../SourceNotRead";

const SubHeading = ({ children, count }: { children: string; count: number }) => (
  <h3 className='flex items-baseline justify-between font-semibold text-md'>
    {children}
    <span className='font-normal text-muted-foreground text-xs tabular-nums'>
      {countOf(count, "statement")}
    </span>
  </h3>
);

/** What the pods are running for this tenant, what was slow, and what cost the most. */
export const TenantStatements = ({ detail }: { detail: MonitorTenantDetail }) => (
  <MonitorSection
    id='statements'
    title='Statements'
    info='Read from the data-plane pods. Literal values in a statement are replaced by ?. The totals count from each pod’s start.'
  >
    {detail.sources.pods.state !== "ok" ? (
      <SourceNotRead id='statements' what='Statements' source={detail.sources.pods} />
    ) : (
      <div className='space-y-5'>
        <div className='space-y-2'>
          <SubHeading count={detail.running.length}>Running now</SubHeading>
          <RunningTable rows={detail.running} showTenant={false} />
        </div>
        <div className='space-y-2'>
          <SubHeading count={detail.slow.length}>Slowest in the last hour</SubHeading>
          <FinishedTable
            id='slow'
            rows={detail.slow}
            showTenant={false}
            emptyTitle='No slow statements in the last hour.'
          />
        </div>
        <div className='space-y-2'>
          <SubHeading count={detail.top.length}>Most total time since pod start</SubHeading>
          <TopTable rows={detail.top} showTenant={false} />
        </div>
      </div>
    )}
  </MonitorSection>
);
