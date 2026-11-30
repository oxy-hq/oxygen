import type { ECharts, EChartsOption } from "echarts";
import { getInstanceByDom, init } from "echarts";
import { useCallback, useEffect, useRef, useState } from "react";
import { useResizeDetector } from "react-resize-detector";
import { useSearchParams } from "react-router-dom";
import useTheme from "@/stores/useTheme";
import { resolveColor } from "./resolveColor";
import { systemEchartsTheme } from "./systemTheme";

export interface EchartsProps {
  options: EChartsOption;
  isLoading: boolean;
  title?: string;
  testId?: string;
  chartIndex?: number;
  /** CSS height for the canvas. Defaults to `400px`; override where the chart
   *  has to carry extra chrome (a zoom slider) or a tight value range. */
  height?: string;
}

const DEFAULT_HEIGHT = "400px";

/**
 * ECharts host. Kept in a standalone module so `index.tsx` can `React.lazy` it —
 * the `echarts` runtime import lives here, so the ~860KB visualization chunk is
 * only fetched when a chart actually renders, not on the eager app shell.
 */
export default function EchartsChart({
  options,
  isLoading,
  title,
  testId,
  chartIndex,
  height = DEFAULT_HEIGHT
}: EchartsProps) {
  const chartRef = useRef<HTMLDivElement>(null);
  const [searchParams] = useSearchParams();
  // biome-ignore lint/correctness/useExhaustiveDependencies: chartRef identity is stable
  const onResize = useCallback(() => {
    if (chartRef.current) {
      const chart = getInstanceByDom(chartRef.current);
      chart?.resize();
    }
  }, [chartRef]);

  useResizeDetector({
    targetRef: chartRef,
    onResize: onResize
  });

  // The chart is made in the page's current mode, and made again when the mode changes:
  // its colours are read from the tokens once (`systemEchartsTheme`), as a canvas cannot
  // follow `var()`. The instance is state, so the effects below run again on a new one.
  const mode = useTheme((s) => s.theme);
  const [chart, setChart] = useState<ECharts | null>(null);
  useEffect(() => {
    if (!chartRef.current) return;
    const made = init(chartRef.current, systemEchartsTheme(mode));
    setChart(made);
    return () => {
      made.dispose();
      setChart(null);
    };
  }, [mode]);

  const isExportMode = searchParams.get("export") === "true";

  useEffect(() => {
    // Hide toolbox in export mode to avoid buttons in exported image
    const toolboxConfig = isExportMode
      ? { show: false }
      : options.toolbox || {
          feature: {
            dataZoom: {
              yAxisIndex: "none"
            },
            saveAsImage: {}
          }
        };

    chart?.setOption(
      {
        ...options,
        toolbox: toolboxConfig
      },
      true
    );
    chart?.resize();
  }, [chart, options, isExportMode]);

  useEffect(() => {
    if (isLoading) {
      // Resolved: the canvas cannot read `var()`.
      chart?.showLoading("default", {
        text: "Loading",
        color: resolveColor("--status-info-series"),
        textColor: resolveColor("--muted-foreground"),
        maskColor: resolveColor("--background")
      });
    } else {
      chart?.hideLoading();
    }
  }, [chart, isLoading]);

  const handleExportChart = useCallback(() => {
    if (!chartRef.current) return;

    const chart = getInstanceByDom(chartRef.current);
    if (!chart) return;

    const doExport = () => {
      try {
        const option = chart.getOption();

        let chartName = title || `chart-${Date.now()}`;
        if (!title && option?.title) {
          const titleArray = option.title as Array<{ text?: string }>;
          if (titleArray[0]?.text) {
            chartName = titleArray[0].text
              .toLowerCase()
              .replace(/[^a-z0-9]+/g, "-")
              .replace(/^-+|-+$/g, "");
          }
        }

        const bgColor =
          getComputedStyle(document.documentElement).getPropertyValue("--card").trim() || "#212121";
        const imageData = chart.getDataURL({
          type: "png",
          pixelRatio: 2,
          backgroundColor: bgColor
        });

        // Create individual DOM element for this chart with index
        const resultEl = document.createElement("div");
        resultEl.className = `chart-export-result chart-export-result-${chartIndex ?? 0}`;
        resultEl.style.display = "none";
        resultEl.setAttribute(
          "data-chart",
          JSON.stringify({
            name: chartName,
            index: chartIndex ?? 0,
            imageData
          })
        );
        resultEl.setAttribute("data-ready", "true");
        resultEl.setAttribute("data-index", String(chartIndex ?? 0));
        document.body.appendChild(resultEl);
      } catch (error) {
        console.error("Failed to export chart:", error);
      }
    };

    // Wait for chart to finish rendering using 'finished' event
    // 'finished' fires when initial animation and bindings are complete
    let exported = false;

    const onFinished = () => {
      if (exported) return;
      exported = true;
      chart.off("finished", onFinished);
      doExport();
    };

    chart.on("finished", onFinished);

    // Fallback: if chart is already rendered or 'finished' doesn't fire
    // (e.g., animation disabled), export after a short delay
    setTimeout(() => {
      if (!exported) {
        exported = true;
        chart.off("finished", onFinished);
        doExport();
      }
    }, 500);
  }, [title, chartIndex]);

  return (
    <div data-testid={testId} className='chart-wrapper' data-chart-index={chartIndex ?? 0}>
      {title && <h2 className='font-bold text-foreground text-lg'>{title}</h2>}
      <div ref={chartRef} style={{ width: "100%", height }} />
      {isExportMode && !isLoading && (
        <button
          className={`chart-export-trigger chart-export-trigger-${chartIndex ?? 0}`}
          onClick={handleExportChart}
          data-chart-index={chartIndex ?? 0}
          style={{ display: "none" }}
          type='button'
        >
          Export Chart
        </button>
      )}
    </div>
  );
}
