/**
 * Everything on a made-up app pressed in a REAL browser: what goes wrong in the
 * ways that count, next to what only looks as if it did.
 *
 * OPT-IN, and local only, like `local-app/pages.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/demo/press
 */

import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { beforeAll, describe, expect, it, vi } from "vitest";
import type { DataCall } from "../../local-app/calls.js";
import type { FunctionRun } from "../../sample-data/own-functions.js";
import { BUSY_MACHINE, ownApp } from "../../testing/own-app.js";
import { openDemo } from "../open.js";
import { Hand } from "./hand.js";
import { type Pressed, pressAll } from "./index.js";
import { wayTo } from "./say.js";

vi.setConfig(BUSY_MACHINE);

/** Each screen by the last part of its address, and what some buttons bring. */
const PAGE = `<meta name="viewport" content="width=device-width"><body>
<style>.phone, [hidden] { display: none } [disabled] { pointer-events: none }
  @media (max-width: 500px) { .phone { display: inline } }
  pre { height: 99px; overflow: hidden } pre * { margin: 70px 0 200px }</style>
<template id="home"><p id="said"></p><button id="undo" hidden onclick="call('undo')">Undo</button>
  <a href="stock">Stock</a> <a href="plan">Plan</a> <a href="shop">Shop</a>
  <table><tr><td>9:05 AM</td><td>Milk</td><td><button onclick="edit.showModal()">Edit</button></td></tr>
    <tr><td>9:15 AM</td><td>Eggs</td><td><button onclick="edit.showModal()">Edit</button></td></tr></table>
  <dialog id="edit" ontoggle="undo.hidden = !this.open; history.pushState(0, '', '?edit')">
    <form onsubmit="call('save-order'); return false"><input type="number" placeholder="8" aria-label="Quantity"><button>Save</button></form></dialog>
  <span style="cursor: pointer"><button>Refresh</button></span> <button onclick="location = 'https://pay.example/'">Pay</button>
  <button onclick="file.click()">Import</button><input id="file" type="file" hidden>
  <button onclick="endDay()">End the day</button> <button onclick="endDay()">Try again</button>
  <button onclick="app.innerHTML = ''">Delete all</button>
  <button onclick="app.innerHTML = ''; lost()">Clear</button>
  <div role="tablist"><button role="tab" aria-selected="true">Open</button>
    <button role="tab" onclick="tab(this)">Done</button>
    <button role="tab" onclick="tab(this)">Old</button></div>
  <button onclick="call('post-bill').then(() => say('Not connected.'))">Post the bill</button>
  <section><button onclick="window.open(pdf, '', 'noopener')">Export</button></section></template>
<template id="Done"><section><div role="tablist"><button role="tab" aria-selected="true">Week</button>
  </div><button onclick="missing()">Export</button></section></template>
<template id="Old"><section><button onclick="call('reopen')">Reopen</button></section></template>
<template id="stock"><h1>Stock</h1><dialog id="beep">Escape does not shut this.</dialog>
  <label>Note<input oninput="later(); order.disabled = false"></label> <select aria-label="Unit"><option value="kg">Kilo</option></select>
  <label>Item<input role="combobox" onblur="this.value = ''"></label>
  <label><input type="checkbox" onchange="this.checked = false">Open late</label>
  <label>Mail<input value="kim@example.com" onchange="this.value = 'kim@example.com'"></label>
  <button onclick="showAll()">Show all</button><p id="more" hidden><a href="?all">Ten more</a></p>
  <button disabled>Sort</button> <button id="load" onclick="call('load-rows')">Load</button>
  <pre onscroll="this.remove()"><button onclick="call('count-all')">Count all</button></pre>
  <pre onscroll="this.scrollTop = 0"><button style="margin-top: 110px">Pin</button></pre>
  <button onclick="beep.showModal()">Show more</button> <button id="order" disabled onclick="call('set-order')">Save the order</button>
  <p class="phone"><button onclick="call('scan-one')">Scan</button> <button onclick="call('scan-two')">Show more</button></p></template>
<template id="plan"><h1>Plan a visit</h1><form onsubmit="call('plan-visit'); return false">
  <div id="help" hidden style="position: fixed; inset: 0">Escape shuts this.</div>
  <select aria-label="Store" onchange="help.hidden = false"><option value="">Choose</option><option value="s7">Oak Hill</option>
  </select><input type="date" aria-label="Day" required><button>Plan the visit</button></form></template>
<template id="shop"><h1>Shop</h1><p id="said"></p>
  <label>Name<input value="Corner shop" oninput="save.disabled = false; save.textContent = 'Save 1'"></label>
  <button id="save" disabled onclick="call('save-shop')">Save</button>
  <button onclick="this.replaceWith(copy('ask'))">Delete</button>
  <button onmouseenter="timer = setTimeout(say, 500, 'By weight.')" onclick="clearTimeout(timer); say('')">About sizes</button>
  <p><button onclick="this.textContent = 'And ' + this.textContent">Go on</button></p>
  <button onclick="say('It beeps.'); console.error('No beep:', new Error('Muted'))">Scan</button> <button onclick="window.going.abort()">Stop</button>
  <footer><button onclick="fetch('https://rain.example/').catch(() => say('No weather.'))">Weather</button>
    <button onclick="say('Something broke here.'); console.error(new Error('No such state'))">Sizes</button></footer>
  <button onclick="try { absent() } catch (error) { console.error('The chart broke:', error) }">Draw</button> <h2>Stock</h2><button onclick="call('sort-shelves')">Sort</button>
  <h2>Hours</h2><div><button onclick="say('Kept.')">Keep</button></div><h2>Prices</h2><div><button onclick="call('keep-prices')">Keep</button></div></template>
<template id="ask">For good? <button onclick="call('delete-shop')">Delete</button></template>
<template id="blank"></template><main id="app"></main><script src="app.js"></script></body>`;

/** The first day that a visit can be on. */
const DAY = new Date(Date.now() + 2 * 86_400_000).toISOString().slice(0, 10);
/** What the screens share. Nothing asks for `remind`. */
const SCRIPT = `
const call = (name) => fetch("fn/" + name, { method: "POST", body: "{}" }).then((r) => r.text());
const copy = (id) => document.getElementById(id).content.cloneNode(true); const remind = () => call("remind");
const say = (text) => { said.textContent = text; };
const pdf = URL.createObjectURL(new Blob(["%PDF-1.4"], { type: "application/pdf" }));
const endDay = () => call("close-day").then(() => say("Count the drawer first."));
const showAll = () => { load.disabled = true; more.hidden = false; history.replaceState(0, "", "?all"); };
onkeydown = ({ key }) => { if (window.help) help.hidden ||= key === "Escape"; return !window.beep?.open; };
function later() { clearTimeout(window.timer); timer = setTimeout(call, 600, "save-note"); }
function tab(one) {
  for (const other of one.parentElement.children) other.ariaSelected = String(other === one);
  for (const section of document.querySelectorAll("section")) section.hidden = true;
  app.append(copy(one.textContent));
}
app.append(copy(location.pathname.split("/").pop() || "home"));
for (const day of document.querySelectorAll("[type=date]"))
  day.min = "${DAY}";`;

const LOST = { status: 500, thrown: undefined, json: { error: "Lost." } };
/** How the functions end that are not lost. */
const ENDS: Record<string, Partial<FunctionRun> & { json?: unknown }> = {
  "save-order": { status: 500, thrown: "function threw: no such column\n    at functions/a.ts:7" },
  "close-day": { status: 409, json: { error: "Count the drawer first." } },
  "post-bill": { status: 502, json: { error: "Not connected." }, outside: ["bank.example"] },
  reopen: { status: 409, json: { error: "Try later." }, refused: ['no relation "days"'] }
};

/** Made-up data whose functions end like that. `load-rows` is lost only in the first app. */
let apps = 0;
vi.mock("../../sample-data/index.js", () => ({
  sampleData: async () => {
    const app = ++apps;
    let tell: (run: FunctionRun) => void;
    const answer = async (call: DataCall) => {
      if (call.kind !== "function") return undefined;
      if (call.name === "count-all") await new Promise((done) => setTimeout(done, 4_000));
      const isWell = call.name === "load-rows" && app > 1;
      const { json = {}, ...end } = isWell ? {} : (ENDS[call.name] ?? LOST);
      const run = { call, status: 200, logs: [], refused: [], outside: [], wouldHave: [], ...end };
      tell(run);
      return { status: run.status, json, thrown: run.thrown };
    };
    const functions = ["remind", "backfill", "close-day"];
    const onRun = (to: typeof tell) => (tell = to);
    return { answer, gaps: () => [], own: { functions, onRun }, close: async () => undefined };
  }
}));

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("pressing everything in an app", () => {
  let pressed: Pressed & { opened: number };
  const press = async (page = PAGE) => {
    const hand = vi.spyOn(Hand.prototype, "open");
    // `oxyc publish` refuses this one.
    const app = ownApp({ functions: { add: "export default (_req, ctx) => ctx.oltp.exec('');" } });
    Object.assign(app.manifest, { checks: { screens: ["blank"] } });
    mkdirSync(app.built, { recursive: true });
    writeFileSync(join(app.built, "index.html"), page);
    writeFileSync(join(app.built, "app.js"), SCRIPT);
    apps = 0;
    return { ...(await pressAll(() => openDemo(app), tmpdir())), opened: hand.mock.calls.length };
  };
  const told = (all: Pressed["notes"]) =>
    all.map((one) => [wayTo(one), one.why, one.what].filter(Boolean).join(": "));
  beforeAll(async () => {
    pressed = await press();
  });

  it("says what does not work, and the way there", () => {
    expect(told(pressed.faults)).toEqual([
      expect.stringMatching(/^`oxyc publish` refuses it: .*add\.ts \(line 1\)/),
      "/ › Edit (in the row “Milk”) › Quantity = 6 › Save: save-order failed: no such column (functions/a.ts:7)",
      "/ › Done › Export: the page breaks: missing is not defined",
      '/ › Old › Reopen: reopen answered 409: Try later. ← no relation "days"',
      "/ › Delete all: the page is empty: the app is gone",
      "/ › Clear: the page breaks: lost is not defined, and the app is gone",
      "/blank › just by opening it: /blank stays empty",
      "/stock › Note = Sample: save-note answered 500: Lost.",
      "/stock › Load: load-rows answered 500: Lost. (It came once, and not again in an app that was just opened.)",
      "/stock › Count all: count-all answered 500: Lost.",
      "/stock › Note = Sample › Save the order: set-order answered 500: Lost.",
      `/plan › Day = ${DAY} › Store = Oak Hill › Plan the visit: plan-visit answered 500: Lost.`,
      "/shop › Name = Corner shop 2 2 › Save 1: save-shop answered 500: Lost.",
      "/shop › Stop: the page breaks: Cannot read properties of undefined (reading 'abort')",
      "/shop › Draw: the page breaks: absent is not defined",
      "/shop › Sort: sort-shelves answered 500: Lost.",
      "/shop › Keep: keep-prices answered 500: Lost.",
      "/shop › Delete › Delete: delete-shop answered 500: Lost.",
      "/stock on a phone › Scan: scan-one answered 500: Lost."
    ]);
  });

  it("says apart what may be meant so", () => {
    expect(told(pressed.doubts)).toEqual([
      "/stock › Open late: it goes back to what it was, and nothing says why",
      "/stock › Mail = kim2@example.com: it goes back to what it was, and nothing says why",
      "/shop › Sizes: the page writes down an error: No such state"
    ]);
  });

  it("says apart what is no fault of the app, and what it left out", () => {
    const steps = Array.from({ length: 7 }, (_, at) => `${"And ".repeat(at)}Go on`).join(" › ");
    expect(told(pressed.notes)).toEqual([
      "/ › Refresh: nothing comes of it that can be seen",
      "/ › Pay: leads out of the app: https://pay.example/",
      "/ › End the day: its own function says no: close-day answered 409: Count the drawer first.",
      "/ › Import: asks for a file",
      "/ › Post the bill: needs what no demo has: post-bill answered 502: Not connected. ← bank.example",
      "/shop › Weather: needs what no demo has: rain.example",
      "/stock › Sort: left out, as it could not be pressed when its turn came",
      "/stock › Pin: left out, as it could not be pressed when its turn came",
      `/shop › ${steps}: left out, as it lies more than 6 presses deep`,
      "remind: a function that the pages name, and nothing asked for",
      "/ › Edit (in the row “Eggs”): left out, as something made like it was pressed"
    ]);
  });

  it("says the same twice, after no more presses than it takes", async () => {
    expect([pressed.presses, pressed.opened]).toEqual([51, 47]);
    expect({ ...(await press()), seconds: 0 }).toEqual({ ...pressed, seconds: 0 });
  });

  it("does not call an app well in which nothing can be pressed", async () => {
    const { isKnown } = await press("<p>There is nothing to press here.</p>");
    expect([pressed.isKnown, isKnown]).toEqual([true, false]);
  });

  it("does not take Back, out of the first page, for an app that is gone", async () => {
    const page = '<p>Orders of the week</p><button onclick="history.back()">Back</button>';
    expect((await press(page)).faults).toHaveLength(1);
  });
});
