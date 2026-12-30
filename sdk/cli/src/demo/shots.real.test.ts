/**
 * The pictures `oxyc demo --shots` takes, the mark on every page and how far a
 * page can reach, in a REAL browser: the made-up shop with a page of our own,
 * whose screens go wrong in the ways that count.
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/demo/shots.real.test.ts
 */

import { chmodSync, mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { localApp } from "../local-app/app.js";
import { DESK, newPage, openAt, PHONE, withBrowser } from "../local-app/pages.js";
import { copyOfShop, withBundler } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { type Demo, openDemo } from "./open.js";
import { notOpened } from "./say.js";
import { takePictures } from "./shots.js";

vi.setConfig(BUSY_MACHINE);

/** What each screen shows, by the last part of its address. */
const PAGE = `<html><meta name="viewport" content="width=device-width">
<div class="bar oxy-topbar">Corner shop, orders, stock, Sam <i class="oxy-modeswitch" aria-haspopup="menu">Light</i></div>
<nav class="oxy-phone-tabbar"><button aria-expanded="false">More</button></nav>
<div class="oxy-shell__main"></div>
<script>
  // A clock in the bar, which says how long ago the first screen was opened.
  const began = (localStorage.began ??= Date.now());
  document.querySelector(".bar").append(" " + Math.round((Date.now() - began) / 2000));
  const at = location.pathname.split("/").pop();
  const words = "<p>Orders of the week</p>";
  const screens = {
    "": words + ["empty", "find", "chart", "broken", "stuck", "waits", "map", "asks", "state", "worker", "dialog", "rain"]
      .map((to) => '<a href="' + to + '">' + to + "</a>").join(" "),
    find: '<h1>Orders</h1><input placeholder="Number, name or phone">',
    chart: '<canvas width="300" height="200"></canvas>',
    broken: words,
    map: words + '<img src="https://maps.example/tile.png">',
    stuck: words,
    waits: words,
    state: words + '<link rel="stylesheet" href="https://fonts.example/css">',
    worker: words,
    rain: words,
    asks: words + '<b role="tab" aria-selected="true">Week</b><b role="tab" aria-selected="false">' +
      'Month</b><b aria-haspopup="menu">More</b>' +
      (innerWidth < 600 ? "<details><summary>Why</summary>So</details>" : words.repeat(2e5)),
    dialog: words + "<dialog>Sure about that?</dialog>"
  };
  document.querySelector(".oxy-shell__main").innerHTML = screens[at] ?? "";
  if (at === "broken") setTimeout(() => { throw new Error("no such order") });
  if (at === "broken") ["no name", "Failed to fetch"].map((why) => console.error(new TypeError(why)));
  if (at === "stuck") setTimeout(() => { for (;;); }, 300);
  // The picture never comes, and the other is asked again and again.
  const again = () => fetch("find").then(again);
  if (at === "waits") again(new Image().src = "fn/list-notes");
  if (at === "map") fetch("https://maps.example/today");
  // A page may write that down twice: as it comes, and in words of its own.
  if (at === "map") import("https://maps.example/map.js").catch((error) => {
    console.error("No map:", error);
    console.error(new Error("no map today"));
  });
  // The one it writes down, and the other it does not catch.
  if (at === "rain") fetch("fn/save-note", { method: "POST" }).then((answer) => answer.text()).then((text) => {
    const error = new Error(JSON.parse(text.split("data: ")[1]).message);
    console.error("No rain:", error);
    throw error;
  });
  // The one is all that a boundary around a part that broke says, and the other an app that can do without.
  if (at === "state") console.error(new Error("no such state"));
  if (at === "find") console.error("Nothing was kept yet:", new Error("no such key"));
  if (at === "worker") navigator.serviceWorker.register("worker.js").then((one) => one.update());
  if (at === "worker") setTimeout(() => location.replace("find"), 900);
  if (at === "asks") fetch("/api/projects/00000000-0000-4000-8000-000000000003/semantic-query", {
    method: "POST",
    body: JSON.stringify({ topic: "order_plan", dimensions: ["suppliers.colour"] })
  }).then(({ status }) => console.error(new Error("answered " + status)));
</script></html>`;

/** IN THE PAGE: four ways to reach another host, tried until each has ended. */
const reaching = (host: string) => `(async () => {
  const loaded = (element) => new Promise((ended) => {
    element.onload = element.onerror = ended;
    element.src = "${host}/" + element.tagName.toLowerCase();
    document.body.append(element);
  });
  navigator.sendBeacon("${host}/beacon", "sold 3");
  await fetch("${host}/fetch", { method: "POST" }).catch(() => undefined);
  await Promise.all(["img", "script"].map((tag) => loaded(document.createElement(tag))));
})()`;

/** IN THE PAGE: whether the mark is in the window, and which way a click on it goes. */
const MARK = `(() => {
  const [mark] = document.getElementsByTagName("oxyc-made-up");
  const { left, right, top, height } = mark.getBoundingClientRect();
  const at = document.elementFromPoint(left + 4, top + height / 2);
  return { isInView: right === innerWidth && top > 0 && height > 60, takesClicks: at === mark };
})()`;

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("an app in a browser", () => {
  let demo: Demo;
  beforeAll(async () => {
    const app = localApp(withBundler(copyOfShop()));
    Object.assign(app.manifest.functions?.["list-notes"] ?? {}, { timeoutSeconds: 60 });
    const never = "export default () => new Promise(() => undefined);";
    writeFileSync(join(app.dir, "functions", "list-notes.ts"), never);
    const slips = `export default async (_req, ctx) => {
      const week = await ctx.fetch("https://rain.example/week").catch(() => undefined);
      return Response.json(week.days);
    };`;
    writeFileSync(join(app.dir, "functions", "save-note.ts"), slips);
    mkdirSync(app.built, { recursive: true });
    writeFileSync(join(app.built, "index.html"), PAGE);
    demo = await openDemo(app);
  });
  afterAll(() => demo.close());

  it("has a picture of every screen it links to, and says what is wrong with each", async () => {
    const folder = mkdtempSync(join(tmpdir(), "demo-shots-"));
    const { screens, ...counts } = await takePictures(demo, folder, undefined, 25_000);
    const found = screens.map(({ path, problems, besides }) => [path, [...problems], [...besides]]);
    expect(found).toEqual([
      ["/", [], []],
      ["/empty", ["it stays empty"], []],
      ["/find", [], []],
      ["/chart", [], []],
      ["/broken", ["the page breaks: no name", "the page breaks: no such order"], []],
      ["/stuck", ["the page stands still, and answers nothing any more"], []],
      ["/waits", [], ["still waiting for list-notes: no answer after 15 s"]],
      ["/map", [], ["the page needs maps.example, which it did not get"]],
      ["/asks", [expect.stringMatching(/^the data model, asked for .* answered 400/)], []],
      [
        "/state",
        [],
        [
          "the page writes down an error: no such state",
          "the page needs fonts.example, which it did not get"
        ]
      ],
      ["/worker", [], []],
      ["/dialog", [], []],
      [
        "/rain",
        [],
        [
          expect.stringMatching(/^save-note failed: TypeError: .* only without rain\.example\.\)$/),
          "save-note needs rain.example, which it did not get"
        ]
      ]
    ]);
    // There is none of what stands still.
    expect(readdirSync(folder)).toHaveLength(screens.length * 2 - 2);
    // A blank chart looks like an empty screen, and six more look alike, whatever time it is.
    expect(counts).toEqual({ distinct: 12, alike: 12, left: 0 });
    // The menu in the platform's bar is on every screen, and is none of the app's parts.
    expect(notOpened({ screens, ...counts })).toEqual([
      expect.stringMatching(/^not opened: 3 parts behind a tab, a menu, .* on \/asks\. `oxyc/)
    ]);
  });

  it("tells of a folder that takes no picture what the disk says, and faults no screen", async () => {
    const folder = mkdtempSync(join(tmpdir(), "demo-shots-"));
    chmodSync(folder, 0o555);
    await expect(takePictures(demo, folder)).rejects.toThrow(/^EACCES: .*root\.\w+\.png/);
  });

  it("reaches no other host, also in a browser of the person's own", async () => {
    const reached = new Set<string>();
    const elsewhere = createServer(({ url }, answer) => {
      reached.add(url as string);
      answer.setHeader("content-type", "text/html");
      answer.end("<body></body>");
    });
    await new Promise<void>((ready) => elsewhere.listen(0, "127.0.0.1", ready));
    const host = `http://127.0.0.1:${(elsewhere.address() as AddressInfo).port}`;
    const { url } = await demo.serve({ hear: () => undefined });
    const from = (address: string) =>
      withBrowser({ dir: tmpdir() }, async (browser) => {
        // Not `newPage`, which keeps every page in: here only the app's own page may do that.
        const page = await (await browser.newContext()).newPage();
        await page.goto(address);
        reached.clear();
        await page.evaluate(reaching(host));
        await page.waitForTimeout(500);
        return [...reached].sort();
      });
    try {
      expect(await from(`${host}/`)).toEqual(["/beacon", "/fetch", "/img", "/script"]);
      expect(await from(url)).toEqual([]);
    } finally {
      elsewhere.close();
    }
  });

  it("is marked as made up at every width, out of the way, and over a dialog too", async () => {
    const { url } = await demo.serve({ hear: () => undefined });
    await withBrowser({ dir: demo.app.dir }, async (browser) => {
      for (const viewport of [DESK, PHONE]) {
        const page = await newPage(browser, { viewport });
        await openAt(page, `${url}dialog`);
        expect(await page.evaluate(MARK)).toEqual({ isInView: true, takesClicks: false });
        // A part inside the mark: under the dialog's shade it would be darker.
        const clip = { x: viewport.width - 12, y: viewport.height / 2 - 20, width: 8, height: 40 };
        const before = await page.screenshot({ clip });
        await page.evaluate("document.querySelector('dialog').showModal()");
        expect((await page.screenshot({ clip })).equals(before)).toBe(true);
      }
    });
  });
});
