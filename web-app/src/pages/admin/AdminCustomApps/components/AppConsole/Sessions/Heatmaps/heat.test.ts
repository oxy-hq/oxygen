import { describe, expect, it } from "vitest";
import {
  canvasRatio,
  documentLayer,
  expandStyles,
  heatSpots,
  MAX_ALPHA,
  MIN_ALPHA,
  regionLayer,
  spotAlpha,
  spotRadius,
  spotTone,
  withAlpha
} from "./heat";

const GRID = { columns: 100, rowPx: 16 };

describe("heatSpots", () => {
  it("puts a cell at the middle of its column and row on the drawn document", () => {
    const { spots } = heatSpots(
      [
        { x: 0, y: 0, count: 1 },
        { x: 99, y: 10, count: 1 }
      ],
      GRID,
      {
        width: 1000,
        height: 800
      }
    );
    expect(spots[0]).toEqual({ x: 5, y: 8, weight: 1 });
    expect(spots[1]).toEqual({ x: 995, y: 168, weight: 1 });
  });

  it("scales columns to the document's width, so a share of the page lands on the same share", () => {
    const { spots } = heatSpots([{ x: 49, y: 0, count: 1 }], GRID, { width: 1440, height: 100 });
    expect(spots[0].x).toBeCloseTo(0.495 * 1440);
  });

  it("weights every cell by the busiest one", () => {
    const { spots } = heatSpots(
      [
        { x: 1, y: 1, count: 8 },
        { x: 2, y: 2, count: 2 }
      ],
      GRID,
      { width: 100, height: 100 }
    );
    expect(spots.map((s) => s.weight)).toEqual([1, 0.25]);
  });

  it("holds a column past the grid to the last one, and counts rows below the page", () => {
    const { spots, outside } = heatSpots(
      [
        { x: 140, y: 0, count: 1 },
        { x: 5, y: 100, count: 3 }
      ],
      GRID,
      { width: 100, height: 200 }
    );
    expect(spots).toEqual([{ x: 99.5, y: 8, weight: 1 / 3 }]);
    expect(outside).toBe(3);
  });

  it("draws nothing for no clicks or an unmeasured page", () => {
    expect(heatSpots([], GRID, { width: 100, height: 100 })).toEqual({ spots: [], outside: 0 });
    expect(heatSpots([{ x: 1, y: 1, count: 1 }], GRID, { width: 0, height: 0 }).spots).toEqual([]);
  });
});

describe("spot look", () => {
  it("runs alpha from faint to strong, never opaque, and clamps the weight", () => {
    expect(spotAlpha(0)).toBe(MIN_ALPHA);
    expect(spotAlpha(1)).toBe(MAX_ALPHA);
    expect(spotAlpha(7)).toBe(MAX_ALPHA);
    expect(spotAlpha(0.5)).toBeCloseTo((MIN_ALPHA + MAX_ALPHA) / 2);
  });

  it("draws the busier half hot and the rest warm", () => {
    expect(spotTone(0.49)).toBe("warm");
    expect(spotTone(0.5)).toBe("hot");
  });

  it("glows a cell and a half: a row on a narrow page, a column on a wide one", () => {
    expect(spotRadius(GRID, 390)).toBe(24);
    expect(spotRadius(GRID, 2000)).toBe(30);
  });
});

describe("canvasRatio", () => {
  it("keeps the screen's ratio when the canvas fits", () => {
    expect(canvasRatio(800, 2000, 2)).toBe(2);
  });

  it("lowers it for a page too long to allocate at full ratio", () => {
    const ratio = canvasRatio(1000, 12_000, 2);
    expect(ratio).toBeLessThan(2);
    expect(12_000 * ratio).toBeLessThanOrEqual(16_384);
    expect(1000 * 12_000 * ratio * ratio).toBeLessThanOrEqual(16_777_216 + 1);
  });
});

describe("withAlpha", () => {
  it("reads hex and rgb theme colours", () => {
    expect(withAlpha("#b91c1c", 0.5)).toBe("rgba(185, 28, 28, 0.5)");
    expect(withAlpha("#fff", 0)).toBe("rgba(255, 255, 255, 0)");
    expect(withAlpha("rgb(245, 158, 11)", 2)).toBe("rgba(245, 158, 11, 1)");
  });

  it("passes any other colour through", () => {
    expect(withAlpha("oklch(0.6 0.2 30)", 0.5)).toBe("oklch(0.6 0.2 30)");
  });
});

describe("heat layers", () => {
  it("covers the whole document when the clicks were placed in it", () => {
    expect(documentLayer({ width: 1280, height: 3000 })).toEqual({
      left: 0,
      top: 0,
      width: 1280,
      height: 3000
    });
  });

  it("lies over a region at its box's place in the document, as long as its content", () => {
    // A shell: a 48 px rail on the left, a 56 px header above, the main region below it.
    expect(
      regionLayer({ left: 48, top: 56 }, { x: 0, y: 0 }, { width: 1232, height: 2400 })
    ).toEqual({ left: 48, top: 56, width: 1232, height: 2400 });
  });

  it("adds the document's own scroll, so a scrolled replay still places the region right", () => {
    expect(
      regionLayer({ left: 48, top: -344 }, { x: 0, y: 400 }, { width: 1232, height: 2400 })
    ).toEqual({ left: 48, top: 56, width: 1232, height: 2400 });
  });

  it("places a cell in a region at the same share of the region as in the document", () => {
    const layer = regionLayer({ left: 48, top: 56 }, { x: 0, y: 0 }, { width: 1000, height: 2400 });
    const { spots } = heatSpots([{ x: 49, y: 100, count: 1 }], GRID, layer);
    // Inside the layer: the canvas is placed at the layer's offset, so spots are not.
    expect(spots[0]).toEqual({ x: 495, y: 1608, weight: 1 });
  });
});

describe("expandStyles", () => {
  it("lets a box show all it holds and grow downward, at the width it was drawn", () => {
    expect(expandStyles("static", 952)).toEqual({
      overflow: "visible",
      height: "auto",
      "max-height": "none",
      width: "952px"
    });
    expect(expandStyles("relative", 952)).not.toHaveProperty("position");
  });

  it("puts a fixed or sticky box back in the flow, still a containing block", () => {
    expect(expandStyles("fixed", 1000).position).toBe("relative");
    expect(expandStyles("sticky", 1000).position).toBe("relative");
  });
});
