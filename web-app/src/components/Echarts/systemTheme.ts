import { resolveColor, resolveColorWithAlpha } from "./resolveColor";
import base from "./theme.json";

/**
 * The ECharts theme in the design system's colours, read from the tokens for the mode the
 * page is in now. ECharts draws on a canvas, which cannot read `var()`, so `theme.json`
 * (sizes, spacing, line styles) has its colours filled in here when a chart is made; a
 * host (`EChart`, `EchartsChart`) makes its chart again when the mode changes, so a chart
 * drawn in light mode does not keep light ink on a dark page.
 *
 * Series take the categorical set (`--chart-cat-*`), a ramp the sequential one; ink, axes
 * and grid lines the text and hairline tokens; the tooltip is a card, as the app's popovers.
 */
export function systemEchartsTheme(mode: "light" | "dark"): typeof base & { darkMode: boolean } {
  // ECharts picks its own label inks (inside a bar, on a pie) by this.
  const t = { ...structuredClone(base), darkMode: mode === "dark" };
  const cat = [1, 2, 3, 4, 5, 6, 7, 8].map((n) => resolveColor(`--chart-cat-${n}`));
  const ink = resolveColor("--foreground");
  const muted = resolveColor("--muted-foreground");
  const hairline = resolveColorWithAlpha("--muted-foreground", 0.18);
  const strong = resolveColor("--border-strong");
  const brand = resolveColor("--brand");

  t.color = cat;
  t.title.textStyle.color = ink;
  t.title.subtextStyle.color = muted;
  t.candlestick.itemStyle.color = resolveColor("--status-error-series");
  t.candlestick.itemStyle.borderColor = resolveColor("--status-error-series");
  t.candlestick.itemStyle.borderColor0 = resolveColor("--status-success-series");
  t.graph.color = cat;
  t.graph.lineStyle.color = strong;
  t.graph.label.color = ink;
  for (const axis of [t.categoryAxis, t.valueAxis, t.logAxis, t.timeAxis]) {
    axis.axisLabel.color = muted;
    axis.splitLine.lineStyle.color = [hairline];
  }
  t.toolbox.iconStyle.borderColor = muted;
  t.toolbox.emphasis.iconStyle.borderColor = ink;
  t.legend.textStyle.color = muted;
  t.legend.pageTextStyle.color = muted;
  t.tooltip.backgroundColor = resolveColor("--popover");
  t.tooltip.textStyle.color = ink;
  t.tooltip.axisPointer.lineStyle.color = strong;
  t.tooltip.axisPointer.crossStyle.color = strong;
  t.visualMap.color = [3, 2, 1].map((n) => resolveColor(`--chart-seq-${n}`));
  t.dataZoom.dataBackgroundColor = resolveColorWithAlpha("--brand", 0.2);
  t.dataZoom.fillerColor = resolveColorWithAlpha("--brand", 0.15);
  t.dataZoom.handleColor = brand;
  t.dataZoom.textStyle.color = muted;
  t.markPoint.label.color = resolveColor("--inverse-foreground");
  t.markPoint.emphasis.label.color = resolveColor("--inverse-foreground");
  return t;
}
