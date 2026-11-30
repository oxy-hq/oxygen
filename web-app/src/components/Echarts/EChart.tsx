import type { ECElementEvent, ECharts, EChartsOption } from "echarts";
import { getInstanceByDom, init } from "echarts";
import { useCallback, useEffect, useRef, useState } from "react";
import { ErrorBoundary } from "react-error-boundary";
import { useResizeDetector } from "react-resize-detector";
import ErrorAlert from "@/components/ui/ErrorAlert";
import { cn } from "@/libs/shadcn/utils";
import useTheme from "@/stores/useTheme";
import { systemEchartsTheme } from "./systemTheme";

/**
 * Map of ECharts event name → handler. Pass a memoized object (useMemo /
 * useCallback) so handlers are not rebound on every render.
 */
type EChartEventHandlers = Record<string, (params: ECElementEvent) => void>;

interface EChartProps {
  /** The chart option. Rebuild (memoize) it when data changes — it drives `setOption`. */
  option: EChartsOption;
  /** Chart height in px. Defaults to 220. */
  height?: number;
  className?: string;
  /** ECharts events, e.g. `{ click: (p) => ... }`. Keep the object referentially stable. */
  onEvents?: EChartEventHandlers;
  /** Show ECharts' built-in loading spinner. */
  loading?: boolean;
}

/**
 * Shared ECharts host. Encapsulates the init / getInstanceByDom / setOption /
 * resize-observer / dispose lifecycle plus the repo `theme.json`, wrapped in a
 * `react-error-boundary` so a bad option never takes down the surrounding page.
 *
 * This is the one place obs (and other) charts should mount ECharts — do not
 * hand-roll another `echarts.init` block.
 */
function EChartInner({ option, height = 220, className, onEvents, loading }: EChartProps) {
  const chartRef = useRef<HTMLDivElement>(null);
  // The instance, in state so every effect below runs again on a new one.
  const [chart, setChart] = useState<ECharts | null>(null);

  const onResize = useCallback(() => {
    if (chartRef.current) {
      getInstanceByDom(chartRef.current)?.resize();
    }
  }, []);

  useResizeDetector({ targetRef: chartRef, onResize });

  // Made in the page's current mode and made again when it changes (a canvas cannot follow
  // `var()`, so `systemEchartsTheme` reads the tokens once per mode); disposed on unmount.
  const mode = useTheme((s) => s.theme);
  useEffect(() => {
    if (!chartRef.current) return;
    const made = init(chartRef.current, systemEchartsTheme(mode));
    setChart(made);
    return () => {
      made.dispose();
      setChart(null);
    };
  }, [mode]);

  // Push option whenever it, or the instance, changes.
  useEffect(() => {
    chart?.setOption(option, true);
    chart?.resize();
  }, [chart, option]);

  // (Re)bind event handlers.
  useEffect(() => {
    if (!chart || !onEvents) return;
    const entries = Object.entries(onEvents);
    // ECharts' `on`/`off` type the handler as `(...args: unknown[]) => …`; our
    // handlers take the concrete event param, so bridge the two here.
    type RawHandler = (...args: unknown[]) => void;
    for (const [name, handler] of entries) {
      chart.on(name, handler as RawHandler);
    }
    return () => {
      for (const [name, handler] of entries) {
        chart.off(name, handler as RawHandler);
      }
    };
  }, [chart, onEvents]);

  // Loading spinner.
  useEffect(() => {
    if (loading) chart?.showLoading();
    else chart?.hideLoading();
  }, [chart, loading]);

  return <div ref={chartRef} className={cn("w-full", className)} style={{ height }} />;
}

export default function EChart(props: EChartProps) {
  return (
    <ErrorBoundary
      resetKeys={[props.option]}
      fallback={
        <ErrorAlert title='Failed to render chart' message='This chart could not be displayed.' />
      }
    >
      <EChartInner {...props} />
    </ErrorBoundary>
  );
}
