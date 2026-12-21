import { expect, test } from "@playwright/test";
import { drain, hide, openApp, show } from "./harness";

// Scroll reach (`oxy-scroll`), measured in Chromium's real layout.

const SHELL =
  "<style>body{margin:0;height:100vh;overflow:hidden}main{height:100vh;overflow-y:auto}</style>";

// Page code is a string: tsconfig.node.json, which typechecks tests/, has no DOM lib.
/** How much of <main> shows with no scroll, as a percentage. */
const MAIN_DEPTH = `(() => {
  const main = document.querySelector("main");
  return Math.round((main.clientHeight / main.scrollHeight) * 100);
})()`;
const MAIN_HEIGHT = `document.querySelector("main").scrollHeight`;

test("#7 a page that fits the window reports nothing; a long one does", async ({ page }) => {
  const rec = await openApp(page, { body: "<p>Short page</p>" });
  await page.evaluate(`
    history.pushState({}, "", "long");
    document.body.innerHTML = "<div style='height:3000px'>long</div>";
  `);
  await page.evaluate(`
    history.pushState({}, "", "after");
    document.body.innerHTML = "<p>Short again</p>";
  `);
  await drain(rec);
  const scrolls = rec.customs("oxy-scroll");
  expect(scrolls).toHaveLength(1);
  expect(scrolls[0].path).toBe("/long");
});

test("#7 a visit with no scroll is measured on the region that scrolls, not the page", async ({
  page
}) => {
  const rec = await openApp(page, {
    body: `${SHELL}<main><div style='height:1600px'>tasks</div></main>`
  });
  await drain(rec);
  const [scroll] = rec.customs("oxy-scroll");
  const expected = await page.evaluate(MAIN_DEPTH);
  expect(scroll.depth).toBe(expected);
  expect(scroll.dh).toBe(1600);
});

test("#7 the page moving under a keyboard is not the person scrolling", async ({ page }) => {
  // Store Ops' shape: the list scrolls in <main>; the page itself overflows
  // only a little, and an iOS keyboard scrolls the page, not the list.
  const rec = await openApp(page, {
    body:
      "<style>body{margin:0}main{height:100vh;overflow-y:auto}</style>" +
      "<main><div style='height:300px'></div><input id='qty'><div style='height:1600px'></div></main>" +
      "<footer style='height:200px'></footer>"
  });
  await page.click("#qty");
  await page.evaluate("window.scrollBy(0, 200)");
  await page.waitForTimeout(300);
  await drain(rec);
  const [scroll] = rec.customs("oxy-scroll");
  const still = {
    depth: Number(await page.evaluate(MAIN_DEPTH)),
    dh: Number(await page.evaluate(MAIN_HEIGHT))
  };
  expect(scroll).toMatchObject(still);
  // Control: a wheel over the list counts.
  await show(page);
  await page.mouse.move(300, 300);
  await page.mouse.wheel(0, 800);
  await page.waitForTimeout(300);
  await hide(page);
  await page.waitForTimeout(400);
  const scrolls = rec.customs("oxy-scroll");
  expect(scrolls).toHaveLength(2);
  expect(Number(scrolls[1].depth)).toBeGreaterThan(still.depth);
});

test("#26 a lock and unlock with no scrolling adds no visit", async ({ page }) => {
  const rec = await openApp(page, { body: "<div style='height:3000px'>long</div>" });
  await page.mouse.move(300, 300);
  await page.mouse.wheel(0, 600);
  await page.waitForTimeout(300);
  await hide(page);
  await show(page);
  // The position a returning tab restores, with no gesture.
  await page.evaluate("window.scrollBy(0, 900)");
  await page.waitForTimeout(200);
  await drain(rec);
  expect(rec.customs("oxy-scroll")).toHaveLength(1);
});

test("#26 the width is the one at the deepest point; a sideways scroll is not depth", async ({
  page
}) => {
  await page.setViewportSize({ width: 440, height: 800 });
  const rec = await openApp(page, {
    body:
      "<div id='wide' style='width:300px;height:500px;overflow-x:auto;overflow-y:hidden'>" +
      "<div style='width:3000px;height:500px'>wide</div></div><div style='height:2600px'></div>"
  });
  await page.evaluate(`document.getElementById("wide").scrollLeft = 2700`);
  await page.mouse.move(200, 400);
  await page.mouse.wheel(0, 1000);
  await page.waitForTimeout(300);
  await page.setViewportSize({ width: 956, height: 440 });
  await page.waitForTimeout(200);
  await drain(rec);
  const [scroll] = rec.customs("oxy-scroll");
  expect(scroll.vw).toBe(440);
  expect(Number(scroll.depth)).toBeLessThan(100);
  expect(Number(scroll.depth)).toBeGreaterThan(50);
});
