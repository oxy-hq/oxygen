import { describe, expect, it } from "vitest";
import {
  areaPath,
  axisLabels,
  barRects,
  dataMax,
  describeSeries,
  lastValue,
  linePath,
  lonePointsPath,
  nearestIndex,
  niceMax,
  PLOT_HEIGHT,
  PLOT_WIDTH,
  runs,
  spreadLabels,
  timeLabel,
  xAtBar,
  xAtLine,
  yAt,
  yTicks
} from "./chartModel";

describe("niceMax", () => {
  it("rounds up to 1, 2, 5 or 10 times a power of ten", () => {
    expect(niceMax(0.7)).toBe(1);
    expect(niceMax(1.3)).toBe(2);
    expect(niceMax(320)).toBe(500);
    expect(niceMax(500)).toBe(500);
    expect(niceMax(501)).toBe(1000);
  });

  it("never returns zero for an empty series", () => {
    expect(niceMax(0)).toBe(1);
    expect(niceMax(Number.NaN)).toBe(1);
  });

  it("keeps the middle tick a whole number for counts", () => {
    expect(niceMax(1, "integer")).toBe(2);
    expect(niceMax(3, "integer")).toBe(4);
    expect(niceMax(9, "integer")).toBe(10);
    expect(yTicks(niceMax(3, "integer"))).toEqual([0, 2, 4]);
    expect(niceMax(0, "integer")).toBe(2);
  });

  it("rounds bytes within their binary unit", () => {
    const gib = 1024 ** 3;
    expect(niceMax(1.3 * gib, "bytes")).toBe(2 * gib);
    expect(niceMax(840 * gib, "bytes")).toBe(1000 * gib);
    expect(niceMax(900, "bytes")).toBe(1000);
  });
});

describe("scales", () => {
  it("puts the first line point at the left edge and the last at the right", () => {
    expect(xAtLine(0, 5)).toBe(0);
    expect(xAtLine(4, 5)).toBe(PLOT_WIDTH);
    expect(xAtLine(0, 1)).toBe(0);
  });

  it("centres a bar in its slot", () => {
    expect(xAtBar(0, 10)).toBe(PLOT_WIDTH / 20);
    expect(xAtBar(9, 10)).toBe(PLOT_WIDTH - PLOT_WIDTH / 20);
  });

  it("measures y from the top and clamps to the plot", () => {
    expect(yAt(0, 10)).toBe(PLOT_HEIGHT);
    expect(yAt(10, 10)).toBe(0);
    expect(yAt(20, 10)).toBe(0);
    expect(yAt(-5, 10)).toBe(PLOT_HEIGHT);
  });
});

describe("runs and paths", () => {
  it("splits at a null: no queries in a minute is a gap, not zero", () => {
    expect(runs([1, 2, null, 4, null, null, 7, 8])).toEqual([
      { start: 0, values: [1, 2] },
      { start: 3, values: [4] },
      { start: 6, values: [7, 8] }
    ]);
    expect(runs([null, null])).toEqual([]);
  });

  it("draws a sub-path per run and nothing for a gap", () => {
    const path = linePath([10, 10, null, 10, 10], 10);
    expect(path.match(/M/g)).toHaveLength(2);
    expect(path).toBe("M0 0L150 0M450 0L600 0");
  });

  it("draws a lone point as a dot, and an empty series as nothing", () => {
    expect(linePath([null, 5, null], 10)).toBe("M300 70L300 70");
    expect(linePath([null, null], 10)).toBe("");
    // Only the point with a gap on both sides gets the wider dot; a run of two does not.
    expect(lonePointsPath([null, 5, null], 10)).toBe("M300 70L300 70");
    expect(lonePointsPath([5, 5, null], 10)).toBe("");
  });

  it("does not draw a null as a point at zero, nor join across it", () => {
    const path = linePath([0, null, 0], 10);
    expect(path).toBe(`M0 ${PLOT_HEIGHT}L0 ${PLOT_HEIGHT}M600 ${PLOT_HEIGHT}L600 ${PLOT_HEIGHT}`);
    expect(path).not.toContain("300");
  });

  it("closes an area down to the baseline, and skips a lone point", () => {
    expect(areaPath([10, 10], 10)).toBe(`M0 ${PLOT_HEIGHT}L0 0L600 0L600 ${PLOT_HEIGHT}Z`);
    expect(areaPath([null, 5, null], 10)).toBe("");
  });
});

describe("barRects", () => {
  it("stacks layers bottom first, with a gap between bars", () => {
    const rects = barRects(
      [
        [10, 5],
        [0, 5]
      ],
      10
    );
    const first = rects.filter((r) => r.index === 0);
    expect(first).toHaveLength(1);
    expect(first[0]).toMatchObject({ layer: 0, y: 0, height: PLOT_HEIGHT });
    const second = rects.filter((r) => r.index === 1);
    expect(second.map((r) => r.layer)).toEqual([0, 1]);
    expect(second[1].y + second[1].height).toBe(second[0].y);
    expect(rects[0].x + rects[0].width + 1).toBeLessThanOrEqual(rects[1].x + 1);
  });

  it("keeps a tiny non-zero value at least one unit tall and draws no bar for zero or null", () => {
    const rects = barRects([[1000, 0, null]], 100000);
    expect(rects).toHaveLength(1);
    expect(rects[0].height).toBeGreaterThanOrEqual(1);
  });
});

describe("dataMax", () => {
  it("is the tallest stack, or the tallest single value", () => {
    expect(
      dataMax(
        [
          [3, 1],
          [1, 5]
        ],
        true
      )
    ).toBe(6);
    expect(
      dataMax(
        [
          [3, 1],
          [1, 5]
        ],
        false
      )
    ).toBe(5);
    expect(dataMax([[null, null]], false)).toBe(0);
    expect(dataMax([], true)).toBe(0);
  });
});

describe("nearestIndex", () => {
  it("picks the closest point of a line", () => {
    expect(nearestIndex(0, 5, false)).toBe(0);
    expect(nearestIndex(0.26, 5, false)).toBe(1);
    expect(nearestIndex(1, 5, false)).toBe(4);
  });

  it("picks the slot a pointer is in over bars", () => {
    expect(nearestIndex(0.19, 10, true)).toBe(1);
    expect(nearestIndex(1, 10, true)).toBe(9);
  });

  it("clamps outside the plot and gives nothing for no points or no position", () => {
    expect(nearestIndex(-3, 5, false)).toBe(0);
    expect(nearestIndex(7, 5, false)).toBe(4);
    expect(nearestIndex(0.5, 0, false)).toBe(-1);
    expect(nearestIndex(Number.NaN, 5, false)).toBe(-1);
  });
});

describe("labels", () => {
  it("reads a minute as a clock time and a day as a date, in UTC", () => {
    expect(timeLabel("2026-12-04T14:02:00Z", 60)).toBe("14:02");
    expect(timeLabel("2026-12-04T23:30:00Z", 86_400)).toBe("4 Dec");
    expect(timeLabel("nope", 60)).toBe("nope");
  });

  it("labels the start, the middle and the end", () => {
    const times = ["2026-12-04T10:00:00Z", "2026-12-04T10:01:00Z", "2026-12-04T10:02:00Z"];
    expect(axisLabels(times, 60)).toEqual(["10:00", "10:01", "10:02"]);
    expect(axisLabels([], 60)).toEqual([]);
  });
});

describe("spreadLabels", () => {
  it("keeps labels apart and in the order given", () => {
    expect(spreadLabels([50, 52, 90], 11)).toEqual([50, 61, 90]);
    expect(spreadLabels([52, 50], 11)).toEqual([61, 50]);
    expect(spreadLabels([], 11)).toEqual([]);
  });
});

describe("describeSeries and lastValue", () => {
  it("summarises a series for a screen reader", () => {
    expect(describeSeries("Latency", ["14:00", "15:00"], ["p95 250 ms"])).toBe(
      "Latency, 14:00 to 15:00, latest p95 250 ms"
    );
    expect(describeSeries("Latency", [], [])).toBe("Latency");
  });

  it("finds the newest value, skipping trailing gaps", () => {
    expect(lastValue([1, 2, null])).toEqual({ index: 1, value: 2 });
    expect(lastValue([null])).toBeNull();
  });
});
