import { TrendUpIcon } from "@phosphor-icons/react";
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
import { useExecutionTimeSeries } from "@/hooks/api/useExecutionAnalytics";
import useTheme, { type ResolvedTheme } from "@/stores/useTheme";
import type { ExecutionTimeBucket } from "../types";

interface TrendChartProps {
  projectId: string | undefined;
  days: number;
}

/** `_mode` is read by nothing here: the colours come from the tokens for the current mode
 *  (`resolveColor`). It is an argument so the option is built again when the mode flips. */
function trendOption(timeSeries: ExecutionTimeBucket[], _mode: ResolvedTheme): EChartsOption {
  const timestamps = timeSeries.map((item) => {
    const date = new Date(item.timestamp);
    return date.toLocaleDateString("en-US", {
      month: "short",
      day: "numeric"
    });
  });

  const options: EChartsOption = {
    tooltip: {},
    legend: {
      data: ["Verified", "Generated"],
      bottom: 0,
      textStyle: {
        fontSize: 11
      }
    },
    grid: {
      left: "3%",
      right: "4%",
      bottom: "15%",
      top: "10%",
      containLabel: true
    },
    xAxis: {
      type: "category",
      data: timestamps,
      axisLabel: {
        fontSize: 10,
        rotate: 0
      }
    },
    yAxis: {
      type: "value",
      axisLabel: {
        fontSize: 10
      }
    },
    series: [
      {
        name: "Verified",
        type: "bar",
        stack: "total",
        emphasis: {
          focus: "series"
        },
        data: timeSeries.map((item) => item.verifiedCount),
        itemStyle: { color: resolveColor("--status-success-series") }
      },
      {
        name: "Generated",
        type: "bar",
        stack: "total",
        emphasis: {
          focus: "series"
        },
        data: timeSeries.map((item) => item.generatedCount),
        itemStyle: { color: resolveColor("--status-warning-series") }
      }
    ]
  };
  return options;
}

function TrendChartInner({ projectId, days }: TrendChartProps) {
  const { data: timeSeries = [], isLoading } = useExecutionTimeSeries(projectId, { days });
  const mode = useTheme((s) => s.theme);
  const option = useMemo(() => trendOption(timeSeries, mode), [timeSeries, mode]);

  return (
    <Card className='shadow-none'>
      <CardHeader className='pb-2'>
        <div className='flex items-center gap-2'>
          <TrendUpIcon className='h-5 w-5 text-foreground' />
          <CardTitle>Verified vs Generated</CardTitle>
        </div>
        <CardDescription>Execution breakdown over time</CardDescription>
      </CardHeader>
      <CardContent>
        <EChart option={option} height={220} loading={isLoading} />
      </CardContent>
    </Card>
  );
}

export default function TrendChart(props: TrendChartProps) {
  return (
    <ErrorBoundary
      resetKeys={[props.projectId, props.days]}
      fallback={
        <ErrorAlert
          title='Failed to render trend chart'
          message='The trend chart could not be displayed.'
        />
      }
    >
      <TrendChartInner {...props} />
    </ErrorBoundary>
  );
}
