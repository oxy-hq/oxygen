import { ChartPieIcon } from "@phosphor-icons/react";
import type { EChartsOption } from "echarts";
import { useMemo } from "react";
import { ErrorBoundary } from "react-error-boundary";
import EChart from "@/components/Echarts/EChart";
import { resolveColor } from "@/components/Echarts/resolveColor";
import ErrorAlert from "@/components/ui/ErrorAlert";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle
} from "@/components/ui/shadcn/card";
import useTheme, { type ResolvedTheme } from "@/stores/useTheme";
import { EXECUTION_TYPES, type ExecutionSummary } from "../types";

interface DistributionChartProps {
  summary: ExecutionSummary;
  isLoading: boolean;
}

const isVerified = (label: string) =>
  Object.values(EXECUTION_TYPES).find((t) => t.label === label)?.category === "verified";
const legendShape = (label: string) => (isVerified(label) ? "circle" : "diamond");

/** `_mode` is read by nothing here: the colours come from the tokens for the current mode
 *  (`resolveColor`). It is an argument so the option is built again when the mode flips. */
function distributionOption(summary: ExecutionSummary, _mode: ResolvedTheme): EChartsOption {
  const data = [
    {
      value: summary.semanticQueryCount,
      name: EXECUTION_TYPES.semantic_query.label,
      itemStyle: { color: resolveColor(EXECUTION_TYPES.semantic_query.chartColor) }
    },
    {
      value: summary.omniQueryCount,
      name: EXECUTION_TYPES.omni_query.label,
      itemStyle: { color: resolveColor(EXECUTION_TYPES.omni_query.chartColor) }
    },
    {
      value: summary.sqlGeneratedCount,
      name: EXECUTION_TYPES.sql_generated.label,
      itemStyle: { color: resolveColor(EXECUTION_TYPES.sql_generated.chartColor) }
    },
    {
      value: summary.automationCount,
      name: EXECUTION_TYPES.workflow.label,
      itemStyle: { color: resolveColor(EXECUTION_TYPES.workflow.chartColor) }
    },
    {
      value: summary.agentToolCount,
      name: EXECUTION_TYPES.agent_tool.label,
      itemStyle: { color: resolveColor(EXECUTION_TYPES.agent_tool.chartColor) }
    }
  ].filter((d) => d.value > 0);

  const options: EChartsOption = {
    tooltip: {},
    legend: {
      orient: "vertical",
      right: 10,
      itemWidth: 10,
      itemHeight: 10,
      top: "center",
      textStyle: {
        fontSize: 11
      },
      // Verified and generated are told apart by the legend mark's shape (a dot, a
      // diamond), the key in the card's header; not by ✓ / ✦ characters in the text.
      data: data.map((d) => ({ name: d.name, icon: legendShape(d.name) }))
    },
    series: [
      {
        type: "pie",
        radius: ["40%", "70%"],
        center: ["35%", "50%"],
        avoidLabelOverlap: false,
        itemStyle: {
          borderRadius: 4,
          borderColor: resolveColor("--background"),
          borderWidth: 2
        },
        label: {
          show: false
        },
        emphasis: {
          label: {
            show: true,
            fontSize: 12,
            fontWeight: "bold"
          }
        },
        labelLine: {
          show: false
        },
        data
      }
    ]
  };
  return options;
}

function DistributionChartInner({ summary, isLoading }: DistributionChartProps) {
  const mode = useTheme((s) => s.theme);
  const option = useMemo(() => distributionOption(summary, mode), [summary, mode]);

  return (
    <Card className='shadow-none'>
      <CardHeader className='pb-2'>
        <div className='flex items-center justify-between'>
          <div className='flex items-center gap-2'>
            <ChartPieIcon className='h-5 w-5 text-foreground' />
            <CardTitle>Type Breakdown</CardTitle>
          </div>
          <div className='flex items-center gap-3 text-xs'>
            {/* The key to the legend's shapes (`legendShape` above). */}
            <span className='flex items-center gap-1.5'>
              <span aria-hidden className='size-2 rounded-full bg-muted-foreground' />
              Verified
            </span>
            <span className='flex items-center gap-1.5'>
              <span aria-hidden className='size-2 rotate-45 bg-muted-foreground' />
              Generated
            </span>
          </div>
        </div>
        <CardDescription>Distribution by execution type</CardDescription>
      </CardHeader>
      <CardContent>
        <EChart option={option} height={220} loading={isLoading} />
      </CardContent>
    </Card>
  );
}

export default function DistributionChart(props: DistributionChartProps) {
  return (
    <ErrorBoundary
      resetKeys={[props.summary]}
      fallback={
        <ErrorAlert
          title='Failed to render distribution chart'
          message='The execution-type breakdown could not be displayed.'
        />
      }
    >
      <DistributionChartInner {...props} />
    </ErrorBoundary>
  );
}
