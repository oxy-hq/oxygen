/**
 * What is read off a page and what is pressed on it, in a REAL browser.
 *
 * OPT-IN, and local only, like `compare.real.test.ts`:
 *
 *   OXY_CHECKS_REAL_CHROMIUM=1 pnpm exec vitest run src/compare/viewer.real.test.ts
 */

import { once } from "node:events";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { describe, expect, it, vi } from "vitest";
import { DESK, withBrowser } from "../local-app/pages.js";
import { CORNER_SHOP } from "../testing/corner-shop.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { isSeen } from "./spot.js";
import { openViewer, type Viewer } from "./viewer.js";

vi.setConfig(BUSY_MACHINE);

/** Pressing `Late` draws in 80 short steps, as a page does that keeps answering meanwhile. */
const SLOW_PRESS = `
  <button aria-pressed="true">All</button>
  <button aria-pressed="false" onclick="draw()">Late</button>
  <p>240 units</p>
  <script>
    function draw() {
      const steps = new MessageChannel();
      let done = 0;
      steps.port1.onmessage = () => {
        const until = performance.now() + 5;
        while (performance.now() < until);
        done += 1;
        if (done < 80) steps.port2.postMessage(0);
        else document.querySelector("p").textContent = "15 units";
      };
      steps.port2.postMessage(0);
    }
  </script>`;

const CONTROLS = `
  <body onkeydown="if (event.key === 'Escape') (menu.hidden ? item : menu).hidden = true">
  <button role="tab" aria-selected="true">Plan</button>
  <button role="tab" aria-selected="false">Suppliers</button>
  <button aria-pressed="true">Bold</button>
  <p><button class="tab active">Open</button><button class="tab">Done</button><button class="send">Send</button></p>
  <p><button class="big">Order</button><button class="big">Cancel</button></p>
  <button onclick="document.body.append('ordered')">Place the order</button>
  <p style="position: absolute; top: 9px; left: 0">
    <b role="radio" aria-checked="true">7</b> <b role="radio">8</b></p>
  <button aria-expanded="false" onclick="menu.hidden = false; this.textContent += '!'">Parts</button>
  <p id="menu" role="menu" style="position: fixed; inset: 0" hidden>in store</p>
  <p id="item" role="dialog">CS-1001 in full</p>
  <details><summary>Notes</summary><p>3 notes</p></details>
  <p id="more" style="margin-top: 9000px"><button onclick="more.textContent = '12 more'">Show 12 more</button></p>
  <ul><li>CS-1001 <button aria-expanded="false" onclick="this.after('its lots')">Lots</button></li></ul>
  <div style="position: absolute; top: 0; left: 0; width: 60px; height: 60px"></div>`;

/** An app that remembers the period that was chosen, and that somebody has been here. */
const REMEMBERS = `
  <button aria-pressed="true" onclick="choose(4)">4 weeks</button>
  <button aria-pressed="false" onclick="choose(12)">12 weeks</button><p></p>
  <script>
    const before = localStorage.getItem("seen") ?? "no";
    localStorage.setItem("seen", "yes");
    const show = () => {
      const weeks = localStorage.getItem("weeks") ?? 4;
      document.querySelector("p").textContent = weeks + " weeks, opened before: " + before;
    };
    const choose = (weeks) => {
      localStorage.setItem("weeks", weeks);
      show();
    };
    show();
  </script>`;

/** The same shops twice. One of them is over its target, and only that one says so. */
const TWO_TABLES = `
  <table><thead><tr><th>Shop</th><th>Food cost</th><th>Against target</th></tr></thead><tbody>
    <tr><td>Harbor Street</td><td>30.1%</td><td>+0.9 pts <b>Over target</b></td></tr>
    <tr><td>Mill Road</td><td>27.4%</td><td>-1.0 pts</td></tr></tbody></table>
  <table><thead><tr><th>Shop</th><th>Invoices</th></tr></thead><tbody>
    <tr><td>Harbor Street</td><td>12 late</td></tr><tr><td>Mill Road</td><td>3 late</td></tr>
  </tbody></table>`;

/** Boxes to fill in, with something in them. */
const BOXES = `
  <table><thead><tr><th>Item</th><th>Lead</th><th>Pack</th></tr></thead><tbody>
    <tr><td>Bamboo tray</td><td><input type="number" value="19"></td>
      <td><select><option>By 6</option><option selected>By 12</option></select></td></tr>
  </tbody></table>
  <input placeholder="Find an item"><input type="password" value="open sesame"><input type="hidden" value="7">
  <input type="checkbox" value="yes"><textarea>Call first</textarea>`;

/** What a person sees here is one heading, a list of two and nothing else. */
const LIST = `
  <style>.reader { position: absolute; width: 1px; height: 1px; overflow: hidden }
    .phone { display: none } th b { display: block }</style>
  <span style="position: absolute; top: -20000px">measured by a chart</span>
  <table><thead><tr>
    <th>Item</th><th><b>In stock</b><small>every shop</small> <i>60</i>d<i>ay</i> plan</th>
    <th><i class="phone">Profit</i><i>Net profit</i></th>
  </tr></thead><tbody>
    <tr><td>Bamboo tray</td><td>300</td><td>$90</td></tr>
    <tr><td>Steel bottle</td><td>12<i class="reader">for a screen reader</i></td><td>$7</td></tr>
  </tbody></table>`;

/** Taller than a window, with a menu that stays where it is; `script` runs when it opens. */
const tallPage = (script: string) => `
  <style>@keyframes turn { to { transform: rotate(360deg) } }
    .busy { width: 40px; height: 40px; background: linear-gradient(red, blue);
      animation: turn 0.7s linear infinite }</style>
  <aside style="position: fixed; left: 0; top: 0">Menu <div class="busy"></div></aside>
  <main style="margin-left: 200px">
    <input autofocus value="12 weeks"><div style="height: 3000px"></div>
    <p id="item">Bamboo tray</p>
  </main>
  <script>${script}</script>`;

/** Open the page at `url`, and do `act` with it. */
const at = <T>(url: string, act: (viewer: Viewer) => Promise<T>): Promise<T> =>
  withBrowser({ dir: CORNER_SHOP }, async (browser) => {
    const clock = Date.UTC(2026, 0, 5);
    const viewer = await openViewer(browser, { url, viewport: DESK, clock });
    await viewer.open("");
    return act(viewer);
  });

/** The same with a page that has an address, as an app has. */
async function served<T>(page: string, act: (viewer: Viewer) => Promise<T>): Promise<T> {
  const server = createServer((_, answer) =>
    answer.setHeader("content-type", "text/html").end(page)
  );
  await once(server.listen(0, "127.0.0.1"), "listening");
  try {
    return await at(`http://127.0.0.1:${(server.address() as AddressInfo).port}/`, act);
  } finally {
    server.close();
  }
}

/** Open a page with this in it, and do `act` with it. */
const onPage = <T>(html: string, act: (viewer: Viewer) => Promise<T>): Promise<T> =>
  at(`data:text/html,${encodeURIComponent(html)}`, act);

const textsOf = async (viewer: Viewer) =>
  (await viewer.read()).filter(isSeen).map(({ text }) => text);

describe.skipIf(!process.env.OXY_CHECKS_REAL_CHROMIUM)("looking at a page", () => {
  it("waits for what a press draws a little at a time", async () => {
    const texts = await onPage(SLOW_PRESS, async (viewer) => {
      const [views] = await viewer.switches();
      expect(await viewer.press(views?.[1]?.id ?? -1)).toBe(true);
      return textsOf(viewer);
    });
    expect(texts).toContain("15 units");
  });

  it("shows lists and sections whole, but presses nothing in a row or that does something", async () => {
    await onPage(CONTROLS, async (viewer) => {
      const texts = await textsOf(viewer);
      // The menu was opened once and shut again, and not the item that was there from the start.
      const shown = ["3 notes", "12 more", "Parts!", "CS-1001 in full"];
      expect(texts).toEqual(expect.arrayContaining(shown));
      expect(texts.join(" ")).not.toMatch(/ordered|its lots|in store/);
      expect(await viewer.folded()).toBe(2);
    });
  });

  it("knows the switches between views, and that something lies over one", async () => {
    await onPage(CONTROLS, async (viewer) => {
      const groups = await viewer.switches();
      const labels = groups.map((all) => all.map(({ label }) => label));
      // Some pages say only in a class which of their tabs is on.
      expect(labels).toEqual([
        ["Plan", "Suppliers"],
        ["Open", "Done"]
      ]);
      const [plan, suppliers] = groups[0] ?? [];
      expect(await viewer.press(suppliers?.id ?? -1)).toBe(true);
      expect(await viewer.press(plan?.id ?? -1)).toBe(false);
    });
  });

  it("knows the card of each switch by its heading, before or after it", async () => {
    const tabs = '<p><b role="tab" aria-selected="true">Today</b> <b role="tab">Week</b></p>';
    const cards = `<div><h2>Sales <i>12</i></h2>${tabs}</div><div>${tabs}<h2>Waste</h2></div>`;
    await onPage(`<h1>The shop</h1>${tabs}${cards}`, async (viewer) => {
      const groups = await viewer.switches();
      const headings = ["The shop", "Sales 12", "Waste"];
      expect(groups.map(([first]) => first?.card)).toEqual(headings);
    });
  });

  it("takes three choices of a list for switches, and counts it and what it does not press", async () => {
    const choices = "<option>Jan<option>Feb<option>Mar<option selected>May<option disabled>Jun";
    const list = `<select onchange="month.textContent = value">${choices}</select>`;
    const page = `${list}<p id="month"></p><form>${list}</form><button>Next</button>
      <ul><li style="cursor: pointer">CS-1001 ${list}</li></ul><i role="combobox">Supplier</i>`;
    await onPage(page, async (viewer) => {
      const groups = await viewer.switches();
      expect(groups.flat().map(({ label }) => label)).toEqual(["May", "Jan", "Feb"]);
      expect(await viewer.press(groups[0]?.[1]?.id ?? -1)).toBe(true);
      expect(await textsOf(viewer)).toContain("Jan");
      expect(await viewer.folded()).toBe(4);
    });
  });

  it("opens a list that begins with a choice nobody can take", async () => {
    const shops = "<option disabled selected>Pick a shop<option>Harbor Street<option>Mill Road";
    const list = `<select onchange="shop.textContent = value + ' is open'">${shops}</select>`;
    await onPage(`${list}<p id="shop"></p>`, async (viewer) => {
      const [group] = await viewer.switches();
      expect(group?.map(({ label, on }) => `${label} ${on}`)).toEqual([
        "Pick a shop true",
        "Harbor Street false",
        "Mill Road false"
      ]);
      expect(await viewer.press(group?.[2]?.id ?? -1)).toBe(true);
      expect(await textsOf(viewer)).toContain("Mill Road is open");
    });
  });

  it("knows a list and a menu that an app puts in the bar at the top, and not the platform's own", async () => {
    const list = "<select><option>Harbor Street<option>Mill Road</select>";
    const menu = '<button aria-haspopup="menu">More screens</button>';
    const look = `<p class="oxy-modeswitch">${menu.replace("More screens", "Appearance")}</p>`;
    await onPage(`<nav class="oxy-topbar">${list}${menu}${look}</nav>`, async (viewer) => {
      const [stores] = await viewer.switches();
      expect(stores?.map(({ label }) => label)).toEqual(["Harbor Street", "Mill Road"]);
      expect(await viewer.folded()).toBe(1);
    });
  });

  it("knows each menu, also one in the frame, and reads what is in it once it is open", async () => {
    const more = (is: string) => `<button ${is} onclick="nextSibling.hidden = false">More</button>`;
    const screens = `${more('aria-expanded="false"')}<p hidden>Stock takes</p>`;
    const asMenu = more('aria-haspopup="menu"');
    const html = `<nav class="oxy-rail">${screens}</nav>${asMenu}<ul><li>CS-1001 ${asMenu}</li></ul>`;
    await onPage(html, async (viewer) => {
      const groups = await viewer.switches();
      expect(groups.map((all) => all.map(({ label }) => label))).toEqual([["More"], ["More"]]);
      expect(await textsOf(viewer)).not.toContain("Stock takes");
      expect(await viewer.press(groups[0]?.[0]?.id ?? -1)).toBe(true);
      expect(await textsOf(viewer)).toContain("Stock takes");
      // One stays shut: that in the frame is the platform's, and one in a row is for that row alone.
      expect(await viewer.folded()).toBe(1);
    });
  });

  it("reads what a person sees, a heading word by word", async () => {
    const spots = (await onPage(LIST, (viewer) => viewer.read())).filter(isSeen);
    const texts = spots.map(({ text }) => text);
    expect(texts).not.toContain("for a screen reader");
    expect(texts).not.toContain("measured by a chart");
    const cell = (text: string) => spots.find((spot) => spot.text === text);
    expect(cell("12")).toMatchObject({
      row: "Steel bottle",
      col: "In stock every shop 60day plan"
    });
    expect(cell("$7")).toMatchObject({ row: "Steel bottle", col: "Net profit" });
  });

  it("reads what stands in a box, and nothing that a person does not see there", async () => {
    const spots = await onPage(BOXES, (viewer) => viewer.read());
    const texts = spots.filter(isSeen).map(({ text }) => text);
    expect(texts.slice(3)).toEqual(["Bamboo tray", "19", "By 12", "Find an item", "Call first"]);
    expect(spots.find(({ text }) => text === "19")).toMatchObject({
      row: "Bamboo tray",
      col: "Lead"
    });
  });

  it("reads and pictures a page from its top, whatever moves on it", async () => {
    const look = (script: string) =>
      onPage(tallPage(script), async (viewer) => [
        await viewer.read(),
        (await viewer.picture(400)).url
      ]);
    const [texts, url] = await look("");
    const [textsAfter, urlAfter] = await look("onload = () => item.scrollIntoView()");
    expect(textsAfter).toEqual(texts);
    // Not the pictures themselves in what is said when it fails: they are long.
    expect(urlAfter === url).toBe(true);
  });

  it("calls a link what a person reads on it, wherever it leads in the app", async () => {
    const page = `
      <a href="#main">Skip to content</a>
      <nav><a href="/a?of=late"><b>OP</b><i>Order plan</i> <span>12</span></a></nav>
      <a href="/b#/notes">Notes</a><a href="/c#top" aria-label="Returns">&nbsp;</a>
      <a href="https://example.com/">Elsewhere</a>`;
    expect(await served(page, (viewer) => viewer.links())).toEqual([
      { path: "/a?of=late", label: "Order plan", nav: true },
      { path: "/b#/notes", label: "Notes", nav: false },
      { path: "/c", label: "Returns", nav: false }
    ]);
  });

  it("opens every screen with what the app kept at first, whatever was pressed since", async () => {
    await served(REMEMBERS, async (viewer) => {
      const [weeks] = await viewer.switches();
      expect(await viewer.press(weeks?.[1]?.id ?? -1)).toBe(true);
      expect(await textsOf(viewer)).toContain("12 weeks, opened before: no");
      await viewer.open("sales");
      expect(await textsOf(viewer)).toContain("4 weeks, opened before: yes");
    });
  });

  it("calls a row by its shop where two tables have the same shops, and by no number", async () => {
    const spots = await onPage(TWO_TABLES, (viewer) => viewer.read());
    const rowOf = (text: string) => spots.find((spot) => spot.text === text)?.row;
    expect(["30.1%", "+0.9 pts", "12 late"].map(rowOf)).toEqual([
      "Harbor Street",
      "Harbor Street",
      "Harbor Street #2"
    ]);
    expect(rowOf("-1.0 pts")).toBe("Mill Road");
  });
});
