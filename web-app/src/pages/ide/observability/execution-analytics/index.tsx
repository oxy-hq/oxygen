import { PulseIcon } from "@phosphor-icons/react";
import { useState } from "react";
import ErrorAlert from "@/components/ui/ErrorAlert";
import { Button } from "@/components/ui/shadcn/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/shadcn/tabs";
import { useExecutionSummary } from "@/hooks/api/useExecutionAnalytics";
import PageHeader from "@/pages/ide/components/PageHeader";
import { timeRangeToDays } from "@/services/api/executionAnalytics";
import useCurrentWorkspace from "@/stores/useCurrentWorkspace";
import AgentBreakdownTable from "./components/AgentBreakdownTable";
import CostByModel from "./components/CostByModel";
import DistributionChart from "./components/DistributionChart";
import ExecutionList from "./components/ExecutionList";
import InfoLegend from "./components/InfoLegend";
import LatencyHistogram from "./components/LatencyHistogram";
import PercentileTiles from "./components/PercentileTiles";
import PercentileTrend from "./components/PercentileTrend";
import SummaryCards from "./components/SummaryCards";
import TrendChart from "./components/TrendChart";

import type { ExecutionSummary } from "./types";

type TimeRange = "7d" | "30d" | "90d";

const TIME_RANGE_OPTIONS: { value: TimeRange; label: string }[] = [
  { value: "7d", label: "7d" },
  { value: "30d", label: "30d" },
  { value: "90d", label: "90d" }
];

// Default empty state
const emptySummary: ExecutionSummary = {
  totalExecutions: 0,
  verifiedCount: 0,
  generatedCount: 0,
  verifiedPercent: 0,
  generatedPercent: 0,
  successRateVerified: 0,
  successRateGenerated: 0,
  mostExecutedType: "none",
  semanticQueryCount: 0,
  omniQueryCount: 0,
  sqlGeneratedCount: 0,
  automationCount: 0,
  agentToolCount: 0
};

export default function ExecutionAnalytics() {
  const { workspace: project } = useCurrentWorkspace();
  const projectId = project?.id;

  const [timeRange, setTimeRange] = useState<TimeRange>("7d");
  const days = timeRangeToDays(timeRange);

  const {
    data: summary = emptySummary,
    isLoading,
    error,
    refetch
  } = useExecutionSummary(projectId, { days });

  if (!projectId) {
    return (
      <div className='flex h-full items-center justify-center text-muted-foreground'>
        No project selected
      </div>
    );
  }

  const timeRangeActions = (
    <Tabs value={timeRange} onValueChange={(v) => setTimeRange(v as TimeRange)}>
      <TabsList>
        {TIME_RANGE_OPTIONS.map((option) => (
          <TabsTrigger key={option.value} value={option.value}>
            {option.label}
          </TabsTrigger>
        ))}
      </TabsList>
    </Tabs>
  );

  return (
    <div className='flex h-full flex-col overflow-auto'>
      <PageHeader icon={PulseIcon} title='Execution Analytics' actions={timeRangeActions} />

      <div className='min-h-0 flex-1 overflow-auto p-6'>
        {error ? (
          <div className='flex h-64 flex-col items-center justify-center gap-4'>
            <ErrorAlert message={error.message} />
            <Button variant='outline' size='sm' onClick={() => refetch()}>
              Retry
            </Button>
          </div>
        ) : (
          <div className='mx-auto max-w-7xl space-y-6'>
            <InfoLegend />

            <SummaryCards summary={summary} isLoading={isLoading} />

            <PercentileTiles projectId={projectId} days={days} summary={summary} />

            <div className='grid gap-4 md:grid-cols-2'>
              <LatencyHistogram projectId={projectId} days={days} />

              <PercentileTrend projectId={projectId} days={days} />
            </div>

            <div className='grid gap-4 md:grid-cols-2'>
              <DistributionChart summary={summary} isLoading={isLoading} />

              <TrendChart projectId={projectId} days={days} />
            </div>

            <AgentBreakdownTable projectId={projectId} days={days} limit={10} />
            <CostByModel projectId={projectId} days={days} />
            <ExecutionList projectId={projectId} days={days} />
          </div>
        )}
      </div>
    </div>
  );
}
