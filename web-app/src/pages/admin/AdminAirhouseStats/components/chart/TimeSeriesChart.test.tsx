// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/shadcn/tooltip";
import { TimeSeriesChart, type TimeSeriesChartProps } from "./TimeSeriesChart";

afterEach(cleanup);

const times = [
  "2026-12-04T14:00:00Z",
  "2026-12-04T14:01:00Z",
  "2026-12-04T14:02:00Z",
  "2026-12-04T14:03:00Z"
];

const draw = (over: Partial<TimeSeriesChartProps> = {}) =>
  render(
    <TooltipProvider>
      <TimeSeriesChart
        id='t'
        title='Queries per minute'
        kind='line'
        times={times}
        intervalSecs={60}
        layers={[{ id: "q", label: "queries", tone: "ink", values: [10, null, 30, 20] }]}
        format={(n) => `${n}`}
        {...over}
      />
    </TooltipProvider>
  );

const plot = () => screen.getByTestId("admin-airhouse-monitor-chart-t-plot");
const readout = () => screen.getByTestId("admin-airhouse-monitor-chart-t-readout").textContent;

describe("TimeSeriesChart", () => {
  it("labels the plot with the series, its range and its latest value", () => {
    draw();
    expect(plot().getAttribute("aria-label")).toBe(
      "Queries per minute, 14:00 to 14:03, latest queries 20"
    );
    expect(plot().getAttribute("tabindex")).toBe("0");
  });

  it("puts the axis on 0, half and a round maximum, and labels the start, middle and end", () => {
    draw();
    expect(
      screen.getAllByTestId("admin-airhouse-monitor-chart-ytick").map((e) => e.textContent)
    ).toEqual(["0", "25", "50"]);
  });

  it("moves through the points with the arrow keys and clears on Escape", async () => {
    draw();
    plot().focus();
    expect(readout()).toBe("");
    await userEvent.keyboard("{ArrowRight}");
    expect(readout()).toBe("14:03 · 20 queries");
    await userEvent.keyboard("{ArrowLeft}");
    expect(readout()).toBe("14:02 · 30 queries");
    await userEvent.keyboard("{ArrowLeft}");
    // A minute with no queries has no value: it reads as no data, never as 0.
    expect(readout()).toBe("14:01 · no data queries");
    expect(screen.getByTestId("admin-airhouse-monitor-chart-cursor")).toBeTruthy();
    await userEvent.keyboard("{Escape}");
    expect(readout()).toBe("");
    expect(screen.queryByTestId("admin-airhouse-monitor-chart-cursor")).toBeNull();
  });

  it("stops at the first and last point", async () => {
    draw();
    plot().focus();
    await userEvent.keyboard("{Home}{ArrowLeft}");
    expect(readout()).toBe("14:00 · 10 queries");
    await userEvent.keyboard("{End}{ArrowRight}");
    expect(readout()).toBe("14:03 · 20 queries");
  });

  it("follows the pointer over the whole plot, not only over a mark", () => {
    draw({ readout: (i) => `point ${i}` });
    const box = {
      left: 100,
      width: 300,
      top: 0,
      right: 400,
      bottom: 140,
      height: 140,
      x: 100,
      y: 0
    };
    plot().getBoundingClientRect = () => ({ ...box, toJSON: () => box });
    fireEvent.pointerMove(plot(), { clientX: 100 });
    expect(readout()).toBe("point 0");
    fireEvent.pointerMove(plot(), { clientX: 400 });
    expect(readout()).toBe("point 3");
    fireEvent.pointerLeave(plot());
    expect(readout()).toBe("");
  });

  it("gives a screen reader the values as a table, with a gap as no data", () => {
    draw();
    const table = screen.getByTestId("admin-airhouse-monitor-chart-table");
    expect(table.className).toContain("sr-only");
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(5);
    expect(rows[2].textContent).toBe("14:01no data");
  });

  it("breaks the line at a gap: two sub-paths, none through the missing minute", () => {
    const { container } = draw();
    const path = container.querySelector("svg path[stroke]");
    expect(path?.getAttribute("d")?.match(/M/g)).toHaveLength(2);
    expect(path?.getAttribute("vector-effect")).toBe("non-scaling-stroke");
  });

  it("draws the frame and one line of text when there are fewer than two points", () => {
    draw({ times: [times[0]], layers: [{ id: "q", label: "queries", tone: "ink", values: [5] }] });
    expect(screen.getByTestId("admin-airhouse-monitor-chart-t-empty").textContent).toBe(
      "Not enough data yet"
    );
    expect(plot().getAttribute("tabindex")).toBe("-1");
    expect(screen.queryByTestId("admin-airhouse-monitor-chart-table")).toBeNull();
  });

  it("stacks the failed part of a bar in the danger tone, over the ink", () => {
    const { container } = draw({
      kind: "bars",
      layers: [
        { id: "ok", label: "queries", tone: "ink", values: [8, 9, 10, 10] },
        { id: "bad", label: "failed", tone: "danger", values: [2, 0, 0, 1] }
      ]
    });
    const rects = [...container.querySelectorAll("svg rect")];
    expect(
      rects.filter((r) => r.getAttribute("class")?.includes("text-status-error"))
    ).toHaveLength(2);
    expect(rects.filter((r) => r.getAttribute("class")?.includes("text-foreground"))).toHaveLength(
      4
    );
    expect(screen.getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      "queries",
      "failed"
    ]);
  });

  it("names each line at its right end instead of a legend", () => {
    draw({
      directLabels: true,
      layers: [
        { id: "p95", label: "p95", tone: "ink", values: [10, 20, 30, 40] },
        { id: "p50", label: "p50", tone: "muted", values: [10, 12, 14, 16] }
      ]
    });
    expect(screen.getByTestId("admin-airhouse-monitor-chart-end-p95")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-chart-end-p50")).toBeTruthy();
  });
});
