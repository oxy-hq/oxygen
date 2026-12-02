import type { EChartsOption } from "echarts";
import { resolveColor, resolveColorWithAlpha } from "@/components/Echarts/resolveColor";
import type { StepSeries } from "../../stepSeries";

const CANDIDATE_TOKEN = "--chart-seq-4";
const LIVE_TOKEN = "--chart-label";
const GRID_TOKEN = "--chart-grid";

/**
 * The candidate's p05–p95 band and p50 over the steps, with live's p50 dashed beside it.
 * Colours are resolved when the option is built, so `_themeKey` makes a theme switch
 * rebuild it (the same contract as the storage charts).
 */
export function stepChartOption(s: StepSeries, _themeKey: string): EChartsOption {
  const line = resolveColor(CANDIDATE_TOKEN);
  const live = resolveColor(LIVE_TOKEN);
  const grid = resolveColor(GRID_TOKEN);
  const width = s.p95.map((hi, i) => {
    const lo = s.p05[i];
    return hi === null || lo === null ? null : hi - lo;
  });
  return {
    animation: false,
    grid: { left: 48, right: 16, top: 28, bottom: 28 },
    legend: { top: 0, right: 0, textStyle: { color: live }, data: ["Candidate p50", "Live p50"] },
    tooltip: { trigger: "axis" },
    xAxis: {
      type: "category",
      name: "step",
      nameLocation: "middle",
      nameGap: 22,
      data: s.steps.map(String),
      axisLabel: { color: live },
      axisLine: { lineStyle: { color: grid } }
    },
    yAxis: {
      type: "value",
      scale: true,
      axisLabel: { color: live },
      splitLine: { lineStyle: { color: grid } }
    },
    series: [
      {
        name: "p05",
        type: "line",
        data: s.p05,
        stack: "band",
        symbol: "none",
        lineStyle: { opacity: 0 },
        tooltip: { show: false }
      },
      {
        name: "p05 – p95",
        type: "line",
        data: width,
        stack: "band",
        symbol: "none",
        lineStyle: { opacity: 0 },
        areaStyle: { color: resolveColorWithAlpha(CANDIDATE_TOKEN, 0.18) },
        tooltip: { show: false }
      },
      {
        name: "Candidate p50",
        type: "line",
        data: s.p50,
        symbol: "none",
        lineStyle: { color: line, width: 2 },
        itemStyle: { color: line }
      },
      {
        name: "Live p50",
        type: "line",
        data: s.live,
        symbol: "none",
        lineStyle: { color: live, width: 1.5, type: "dashed" },
        itemStyle: { color: live }
      }
    ]
  };
}
