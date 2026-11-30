import { resolveColor } from "@/components/Echarts/resolveColor";
import type { ResolvedTheme } from "@/stores/useTheme";

// Chart colours, resolved from the tokens for the canvas. `success` / `error` are statuses
// (their series colour); `info` / `warning` name the counts and durations the mini charts
// draw, which are series, not verdicts, so they take the categorical set. `_mode` is read by
// nothing: it is an argument so a caller's memo is built again when the mode flips.
export const getChartColors = (_mode: ResolvedTheme) => ({
  success: resolveColor("--status-success-series"),
  error: resolveColor("--status-error-series"),
  info: resolveColor("--chart-cat-1"),
  warning: resolveColor("--chart-cat-4")
});

// Common axis styling for mini charts
export const AXIS_STYLE = {
  axisLabel: { show: false },
  axisTick: { show: false },
  axisLine: { show: false },
  splitLine: { show: false }
} as const;

export const CHART_GRID = {
  top: 5,
  right: 5,
  bottom: 20,
  left: 5
} as const;

export const getAxisLabelStyle = (_mode: ResolvedTheme) =>
  ({
    show: true,
    fontSize: 10,
    color: resolveColor("--muted-foreground")
  }) as const;
