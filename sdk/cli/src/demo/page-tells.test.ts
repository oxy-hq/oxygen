import { EventEmitter } from "node:events";
import { expect, it } from "vitest";
import type { Page } from "../local-app/pages.js";
import { isAppsOwn, listen, passesOn } from "./page-tells.js";

const ROOT = "http://127.0.0.1:4000/shop/";

/** What a page tells of that writes these down as errors. */
function toldOf(...lines: string[]): string[] {
  const [page, told] = [new EventEmitter(), [] as string[]];
  listen(page as unknown as Page, ROOT, (kind, what) => told.push(`${kind}, ${what}`));
  for (const text of lines) page.emit("console", { type: () => "error", text: () => text });
  return told;
}

it("takes an error for the app's when it comes out of the app, or nobody knows where from", () => {
  const isOwn = (stack: string) => isAppsOwn({ stack } as Error, ROOT);
  expect(isOwn("Error: x\n    at save (http://127.0.0.1:4000/shop/app.js:3:1)")).toBe(true);
  expect(isOwn("Error: x\n    at <anonymous>:1:20")).toBe(false);
  expect(isOwn("Error: x")).toBe(true);
});

it("takes a part of the app that does not load for one that broke, and no module of another host", () => {
  const failed = "Failed to fetch dynamically imported module: ";
  expect(toldOf(`No map: TypeError: ${failed}https://maps.example/map.js`)).toEqual([]);
  const own = `${failed}${ROOT}chart.js`;
  expect(toldOf(`No chart: TypeError: ${own}`)).toEqual([`broke, the page breaks: ${own}`]);
});

it("tells apart what a page needs of another host, and what it only looks another way without", () => {
  const policy = "the following Content Security Policy directive: \"default-src 'self'\"";
  const told = toldOf(
    `Loading the font 'https://fonts.example/a.woff2' violates ${policy}`,
    `Loading the stylesheet 'https://maps.example/map.css' violates ${policy}`,
    `Connecting to 'https://maps.example/today' violates ${policy}`,
    `Loading the script 'https://maps.example/map.js' violates ${policy}`,
    `Loading media from  'https://film.example/a.mp4' violates ${policy}`,
    // So an older browser says it.
    `Refused to load the image 'https://maps.example/1.png' because it violates ${policy}`
  );
  expect(told).toEqual([
    "looks, fonts.example",
    "looks, maps.example",
    "needs, maps.example",
    "needs, maps.example",
    "needs, film.example",
    "looks, maps.example"
  ]);
});

it("knows how a call failed when a page passes that on, and no mistake of the page's own", () => {
  const isPassed = (error: string) =>
    passesOn(`the page breaks: ${error}`, [
      "weather failed: TypeError: data is not a function (functions/weather.ts:3)",
      "wind failed: no wind (functions/wind.ts:8)",
      "rain answered 502: No rain."
    ]);
  const passed = ["data is not a function", "function threw: TypeError: data is not a function"];
  const told = [...passed, "function threw: no wind", "No rain."];
  expect(told.map(isPassed)).toEqual([true, true, true, true]);
  expect(["a is not a function", ""].map(isPassed)).toEqual([false, false]);
});

it("is not held up by a picture that a page writes down as text", () => {
  expect(toldOf("x".repeat(60_000))).toEqual([]);
});
