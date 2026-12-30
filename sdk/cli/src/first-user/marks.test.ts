import { describe, expect, it } from "vitest";
import { DESK, PHONE } from "../local-app/pages.js";
import { cropsOf } from "./crops.js";
import { markFor } from "./marks.js";
import { asSaid } from "./points.js";
import { claimsOf } from "./second-look.js";
import { madeUpRun, text } from "./testing/made-up-run.js";
import { saidPoint } from "./testing/with-claude.js";

const seen = (words: string, x: number, y: number, picture = 1) => ({ picture, text: words, x, y });

describe("the mark on the words of a point", () => {
  it.each([
    ["the ones by the place, even when others hold them", "192", 110, 385, { y: 400 }],
    ["the ones that say no more", "order", 60, 60, { y: 60, width: 40 }],
    ["the smallest that hold them, whatever the quotes", "“QTY 1,332”", 50, 205, { width: 120 }]
  ])("is on %s", (_, words, x, y, mark) => {
    const texts = [
      text("192", 100, 100),
      text("192", 100, 400),
      text("1920", 100, 380),
      text("Order more", 40, 40),
      text("Order", 40, 60),
      text("All: Order qty 1,332 of these", 40, 200),
      text("Order qty 1,332", 40, 200)
    ];
    expect(markFor(texts, seen(words, x, y))).toMatchObject({ ...mark, isThere: true });
  });

  it("is a rough one at the place when the screen has no such words", () => {
    const mark = markFor([text("To order", 40, 40)], seen("1,332", 300, 300));
    expect(mark.isThere).toBe(false);
    expect([mark.x + mark.width / 2, mark.y + mark.height / 2]).toEqual([300, 300]);
  });
});

describe("the part of a screen that shows a point", () => {
  const texts = [text("64", 600, 300), text("CS-1001", 200, 300), text("1,332", 1390, 880)];
  const partsFor = (places: ReturnType<typeof seen>[], viewport = DESK) => {
    const [claim] = claimsOf([madeUpRun(1, [saidPoint({ seen: places })], { viewport, texts })]);
    return claim ? cropsOf(asSaid(claim, "")).map(({ view }) => view) : [];
  };

  it("is one for two places that are close, and two for two that are far apart", () => {
    const [near, name, far] = [
      seen("64", 600, 300),
      seen("CS-1001", 200, 300),
      seen("1,332", 1400, 890)
    ];
    expect(partsFor([near, name])).toHaveLength(1);
    expect(partsFor([near, far])).toHaveLength(2);
    expect(partsFor([near, { ...name, picture: 2 }])).toHaveLength(2);
  });

  it("shows what stands before a number and above it, and never leaves the screen", () => {
    const [view] = partsFor([seen("64", 600, 300)]);
    expect(view).toEqual({ x: 124, y: 84, width: 520, height: 260 });
    const [corner] = partsFor([seen("1,332", 1400, 890)]);
    expect(corner).toEqual({ x: DESK.width - 520, y: DESK.height - 260, width: 520, height: 260 });
  });

  it("is as wide as the screen of a phone", () => {
    const [view] = partsFor([seen("nowhere", 200, 400)], PHONE);
    expect(view).toMatchObject({ x: 0, width: PHONE.width });
  });
});
