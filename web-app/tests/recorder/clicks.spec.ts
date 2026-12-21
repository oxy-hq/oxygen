import { expect, type Page, test } from "@playwright/test";
import { drain, openApp, type Recording, settle } from "./harness";

// Clicks: where they land (`oxy-click`), which ones nothing answered
// (`oxy-dead-click`) and which were rage (`oxy-rage`). Every "none" below is
// paired with a count that shows the clicks themselves were recorded.

type Point = { x: number; y: number };

const fakeNow = (page: Page) => page.evaluate(() => Date.now());

/** Pause the fake clock, then step it until the first interval flush lands:
 *  the next one is due 5 s later. */
async function pauseAtAFlush(rec: Recording) {
  await rec.page.clock.pauseAt((await fakeNow(rec.page)) + 50);
  for (let i = 0; i < 80 && rec.posts.length === 0; i += 1) {
    await rec.page.clock.runFor(100);
    await settle(rec, 150, 2000);
  }
  expect(rec.posts.length).toBe(1);
}

test("#5 three quick clicks across a flush are one oxy-rage", async ({ page }) => {
  const rec = await openApp(page, { clock: true, body: "<button id='b'>Nothing</button>" });
  await pauseAtAFlush(rec);
  await page.clock.runFor(4800);
  await page.click("#b");
  await page.clock.runFor(300);
  await settle(rec);
  expect(rec.posts.length).toBe(2);
  await page.click("#b");
  await page.click("#b");
  await page.clock.runFor(1500);
  await drain(rec);
  expect(rec.customs("oxy-click")).toHaveLength(3);
  const rage = rec.customs("oxy-rage");
  expect(rage).toHaveLength(1);
  expect(rage[0]).toMatchObject({ path: "/", n: 3 });
});

test("#5 six quick clicks are one burst, not two", async ({ page }) => {
  const rec = await openApp(page, { body: "<button id='b'>Nothing</button>" });
  for (let i = 0; i < 6; i += 1) await page.click("#b");
  await drain(rec);
  expect(rec.customs("oxy-click")).toHaveLength(6);
  expect(rec.customs("oxy-rage")).toHaveLength(1);
});

test("#6 presses the page answers are not rage; a dead button's are", async ({ page }) => {
  const rec = await openApp(page, {
    body:
      "<p id='display'>0</p>" +
      "<button id='key' onclick=\"display.textContent += '1'\">1</button>" +
      "<button id='dead' style='margin-left:200px'>Nothing</button>"
  });
  for (let i = 0; i < 3; i += 1) await page.click("#key");
  await page.waitForTimeout(1100);
  for (let i = 0; i < 3; i += 1) await page.click("#dead");
  await drain(rec);
  const clicks = rec.customs("oxy-click");
  expect(clicks).toHaveLength(6);
  const rage = rec.customs("oxy-rage");
  expect(rage).toHaveLength(1);
  expect(String(rage[0].el)).toBe(String(clicks[5].el));
});

test("#21 keyboard clicks land on the control and are never rage; script clicks are not recorded", async ({
  page
}) => {
  const rec = await openApp(page, {
    body:
      "<div style='height:300px'></div><div style='padding-left:200px'>" +
      "<button id='a'>Approve</button><button id='b'>Next</button><button id='c'>Done</button></div>"
  });
  await page.focus("#a");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Space");
  await page.evaluate(`document.getElementById("a").click()`);
  await page.click("#b");
  await page.waitForTimeout(1100);
  await drain(rec);
  const clicks = rec.customs("oxy-click");
  expect(clicks).toHaveLength(4);
  const boxes = (await page.evaluate(`["a", "b", "c"].map((id) => {
    const r = document.getElementById(id).getBoundingClientRect();
    return { x: r.left + r.width / 2 + scrollX, y: r.top + r.height / 2 + scrollY };
  })`)) as Point[];
  clicks.slice(0, 3).forEach((c, i) => {
    expect(c.kb).toBe(1);
    expect(Math.abs(Number(c.x) - boxes[i].x)).toBeLessThanOrEqual(1);
    expect(Math.abs(Number(c.y) - boxes[i].y)).toBeLessThanOrEqual(1);
  });
  expect(clicks[3].kb).toBeUndefined();
  expect(rec.customs("oxy-rage")).toHaveLength(0);
});

test("#24 a label tap is one click; a direct tap on a control is one too", async ({ page }) => {
  const rec = await openApp(page, {
    body:
      "<label id='photo'><span>Take photo</span>" +
      "<input type='checkbox' style='opacity:0;width:1px;height:1px'></label>" +
      "<input id='direct' type='checkbox' style='margin-left:200px'>"
  });
  await page.click("#photo span");
  await page.waitForTimeout(300);
  await page.click("#direct");
  await drain(rec);
  const clicks = rec.customs("oxy-click");
  expect(clicks).toHaveLength(2);
  expect(String(clicks[0].el)).toContain("label");
  expect(String(clicks[1].el)).toContain("input");
});

test("#28 keys are told apart, occurrence ids merge, and no text names an element", async ({
  page
}) => {
  const keys = Array.from({ length: 9 }, (_, i) => `<button class='key flex'>${i + 1}</button>`);
  const rec = await openApp(page, {
    body:
      `<div class='grid grid-cols-3'>${keys.join("")}</div>` +
      "<ul><li id='crew-item-98076-1-prepare'><button class='pass'>Pass</button></li>" +
      "<li id='crew-item-98112-1-prepare'><button class='pass'>Pass</button></li></ul>" +
      "<div data-testid='row-3f2a9c1e-8b7d-4e2f-9a1c-5d6e7f8a9b0c'><button class='go'>Go</button></div>" +
      "<button id=':r1:' class='made' aria-label='Salmon: 36 °F'>Reading</button>" +
      "<button data-oxy-click='temp-save' aria-label='Save 9.96'>Save</button>"
  });
  await page.click("button.key >> nth=0");
  await page.click("button.key >> nth=4");
  await page.click("#crew-item-98076-1-prepare button");
  await page.click("#crew-item-98112-1-prepare button");
  await page.click("button.go");
  await page.click("button.made");
  await page.click("[data-oxy-click]");
  await drain(rec);
  const els = rec.customs("oxy-click").map((c) => String(c.el));
  expect(els).toHaveLength(7);
  expect(els[0]).toContain("button.key.flex:nth-of-type(1)");
  expect(els[1]).toContain("button.key.flex:nth-of-type(5)");
  expect(els[2]).toBe(els[3]);
  expect(els[2]).toContain("crew-item-*-1-prepare");
  expect(els[4]).toContain("row-*");
  expect(els[5]).not.toContain(":r1:");
  expect(els[6]).toContain("temp-save");
  const all = els.join(" ");
  for (const text of ["Salmon", "36", "9.96", "Reading", "Pass"]) expect(all).not.toContain(text);
});

test("#27 a tap on a stuck heading is drawn where the heading sits; a fixed bar is the viewport", async ({
  page
}) => {
  const rec = await openApp(page, {
    body:
      "<style>body{margin:0;height:100vh;overflow:hidden}main{height:100vh;overflow-y:auto}" +
      "h3{position:sticky;top:0;height:40px;margin:0;background:#eee}" +
      "nav{position:fixed;left:0;right:0;bottom:0;height:60px}</style>" +
      "<main><div><div style='height:400px'>intro</div><h3 id='head'>Area</h3>" +
      "<div style='height:3000px'>items</div></div></main>" +
      "<nav><button id='tab' style='margin-left:100px'>Tab</button></nav>"
  });
  await page.evaluate(`document.querySelector("main").scrollTop = 1115`);
  await page.waitForTimeout(200);
  await page.click("#head");
  await page.click("#tab");
  await drain(rec);
  const [head, tab] = rec.customs("oxy-click");
  expect(head.sc).toContain("main");
  expect(Math.abs(Number(head.y) - 420)).toBeLessThanOrEqual(2);
  const vp = page.viewportSize() as { width: number; height: number };
  const centre = (await page.evaluate(`(() => {
    const r = document.getElementById("tab").getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  })()`)) as Point;
  expect(tab.sc).toBe("@viewport");
  expect(Math.abs(Number(tab.x) - centre.x)).toBeLessThanOrEqual(2);
  expect(Math.abs(Number(tab.y) - centre.y)).toBeLessThanOrEqual(2);
  expect(tab.dh).toBe(vp.height);
});

test("#8 a dead tap followed by a live one within a second is still dead", async ({ page }) => {
  const rec = await openApp(page, {
    body:
      "<button id='title'>Item title</button>" +
      "<button id='pass' onclick=\"this.textContent='Passed'\">Pass</button>" +
      "<button id='other'>Other</button>"
  });
  await page.click("#title");
  await page.waitForTimeout(300);
  await page.click("#pass");
  await page.waitForTimeout(1200);
  // Two dead taps 300 ms apart: two.
  await page.click("#title");
  await page.waitForTimeout(300);
  await page.click("#other");
  await page.waitForTimeout(1200);
  await drain(rec);
  expect(rec.customs("oxy-click")).toHaveLength(4);
  const dead = rec.customs("oxy-dead-click").map((d) => String(d.el));
  expect(dead).toHaveLength(3);
  expect(dead.filter((e) => e.includes("title"))).toHaveLength(2);
  expect(dead.some((e) => e.includes("pass"))).toBe(false);
});

test("#8 a dead tap during a flush is still dead: the recorder's own post is no answer", async ({
  page
}) => {
  const rec = await openApp(page, { clock: true, body: "<button id='b'>Nothing</button>" });
  await pauseAtAFlush(rec);
  await page.clock.runFor(4900);
  await page.click("#b");
  await page.clock.runFor(200);
  await settle(rec);
  expect(rec.posts.length).toBe(2);
  await page.clock.runFor(1000);
  await drain(rec);
  expect(rec.customs("oxy-dead-click")).toHaveLength(1);
});

test("#8 a tap that starts a request is answered", async ({ page }) => {
  const rec = await openApp(page, {
    body: "<button id='save' onclick=\"fetch('/api/save', { method: 'POST' })\">Save</button>",
    api: () => ({ delayMs: 3000 })
  });
  await page.click("#save");
  await page.waitForTimeout(1200);
  await drain(rec);
  expect(rec.customs("oxy-click")).toHaveLength(1);
  expect(rec.customs("oxy-dead-click")).toHaveLength(0);
});

test("#33 new-tab, download and tel: links answer; taps in a blocked element are not recorded", async ({
  page
}) => {
  const stop = "onclick='event.preventDefault()'";
  const rec = await openApp(page, {
    insights: { replay: true, block: [".signature"] },
    body:
      `<a id='tab' href='/photo.jpg' target='_blank' ${stop}><img alt='' width='20' height='20'></a>` +
      `<a id='dl' href='/report.csv' download ${stop}>CSV</a>` +
      `<a id='tel' href='tel:+15550100' ${stop}>Call</a>` +
      "<div class='signature' style='height:80px'><button id='clear'>Clear</button></div>" +
      "<button id='dead'>Nothing</button>"
  });
  for (const id of ["#tab", "#dl", "#tel"]) {
    await page.click(id);
    await page.waitForTimeout(1100);
  }
  await page.click("#clear", { force: true });
  await page.waitForTimeout(1100);
  await page.click("#dead");
  await page.waitForTimeout(1100);
  await drain(rec);
  const clicks = rec.customs("oxy-click");
  expect(clicks).toHaveLength(4);
  const dead = rec.customs("oxy-dead-click");
  expect(dead).toHaveLength(1);
  expect(String(dead[0].el)).toContain("dead");
});
