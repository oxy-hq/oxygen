import type { EChartsOption } from "echarts";
import { useMemo } from "react";
import useTheme from "@/stores/useTheme";
import { AXIS_STYLE, CHART_GRID, getAxisLabelStyle, getChartColors } from "./constants";
import type { DurationBucket, TimeBucket } from "./types";

type TooltipFormatter = (params: unknown) => string;

function createTooltipFormatter(
  label: string,
  formatValue?: (v: number) => string
): TooltipFormatter {
  return (params: unknown) => {
    const data = (params as Array<{ name: string; value: number }>)[0];
    const value = formatValue ? formatValue(data.value) : data.value;
    return `${data.name}<br/>${label}: ${value}`;
  };
}

export function useAutomationRunsChartOptions(timeBuckets: TimeBucket[]): EChartsOption {
  const mode = useTheme((s) => s.theme);
  return useMemo(
    () => ({
      tooltip: {
        trigger: "axis",
        formatter: createTooltipFormatter("Automation Runs")
      },
      grid: CHART_GRID,
      xAxis: {
        type: "category",
        data: timeBuckets.map((b) => b.time),
        ...AXIS_STYLE,
        axisLabel: getAxisLabelStyle(mode)
      },
      yAxis: {
        type: "value",
        ...AXIS_STYLE
      },
      series: [
        {
          type: "bar",
          data: timeBuckets.map((b) => b.automationCount),
          itemStyle: { color: getChartColors(mode).info },
          barMaxWidth: 20
        }
      ]
    }),
    [timeBuckets, mode]
  );
}

export function useAnalyticsRunsChartOptions(timeBuckets: TimeBucket[]): EChartsOption {
  const mode = useTheme((s) => s.theme);
  return useMemo(
    () => ({
      tooltip: {
        trigger: "axis",
        formatter: createTooltipFormatter("Analytics Runs")
      },
      grid: CHART_GRID,
      xAxis: {
        type: "category",
        data: timeBuckets.map((b) => b.time),
        ...AXIS_STYLE,
        axisLabel: getAxisLabelStyle(mode)
      },
      yAxis: {
        type: "value",
        ...AXIS_STYLE
      },
      series: [
        {
          type: "bar",
          data: timeBuckets.map((b) => b.analyticsCount),
          itemStyle: { color: getChartColors(mode).warning },
          barMaxWidth: 20
        }
      ]
    }),
    [timeBuckets, mode]
  );
}

export function useDurationChartOptions(durationBuckets: DurationBucket[]): EChartsOption {
  const mode = useTheme((s) => s.theme);
  return useMemo(
    () => ({
      tooltip: {
        trigger: "axis",
        formatter: createTooltipFormatter("Count")
      },
      grid: CHART_GRID,
      xAxis: {
        type: "category",
        data: durationBuckets.map((b) => b.range),
        ...AXIS_STYLE,
        axisLabel: { ...getAxisLabelStyle(mode), rotate: 0 }
      },
      yAxis: {
        type: "value",
        ...AXIS_STYLE
      },
      series: [
        {
          type: "bar",
          data: durationBuckets.map((b) => b.count),
          itemStyle: { color: getChartColors(mode).info },
          barMaxWidth: 30
        }
      ]
    }),
    [durationBuckets, mode]
  );
}

export function useTokensChartOptions(timeBuckets: TimeBucket[]): EChartsOption {
  const mode = useTheme((s) => s.theme);
  return useMemo(
    () => ({
      tooltip: {
        trigger: "axis",
        formatter: createTooltipFormatter("Tokens", (v) => v.toLocaleString())
      },
      grid: CHART_GRID,
      xAxis: {
        type: "category",
        data: timeBuckets.map((b) => b.time),
        ...AXIS_STYLE,
        axisLabel: getAxisLabelStyle(mode)
      },
      yAxis: {
        type: "value",
        ...AXIS_STYLE
      },
      series: [
        {
          type: "bar",
          data: timeBuckets.map((b) => b.tokens),
          itemStyle: { color: getChartColors(mode).warning },
          barMaxWidth: 20
        }
      ]
    }),
    [timeBuckets, mode]
  );
}
