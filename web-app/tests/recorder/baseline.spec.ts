import { expect, test } from "@playwright/test";
import { BASE, drain, openApp, sentText, show } from "./harness";

// What the recorder already did before the split into parts, kept true after it:
// the chunk envelope, each custom event, masking and the hide flush. A change
// that loses a part, or a name in the shared scope, fails here first.

test("chunk 0 carries the envelope, a snapshot and the recording id", async ({ page }) => {
  const rec = await openApp(page, { body: "<main><h1>Hello</h1></main>" });
  await drain(rec);
  const [first] = rec.stored();
  expect(first.v).toBe(1);
  expect(first.seq).toBe(0);
  expect(first.b).toBe("build-1");
  expect(first.events.some((e) => e.type === 2)).toBe(true);
  expect(first.events.some((e) => e.type === 4)).toBe(true);
  expect(await page.evaluate("window.__OXY_REPLAY__.rid")).toBe(first.rid);
});

test("no recorder name reaches window", async ({ page }) => {
  await openApp(page, { body: "<p>x</p>" });
  const leaked = await page.evaluate(
    "Object.getOwnPropertyNames(window).filter((k) => /^(oxyReplay.+|rrwebRecord)$/.test(k))"
  );
  expect(leaked).toEqual([]);
  expect(await page.evaluate("typeof window.oxyReplay.tag")).toBe("function");
});

test("navigation, errors and requests are marked; the recorder's own posts are not", async ({
  page
}) => {
  const rec = await openApp(page, {
    body: "<button id='go'>go</button>",
    api: (url) => (url.pathname.endsWith("/api/missing") ? { status: 404 } : undefined)
  });
  await page.evaluate(`
    history.pushState({}, "", "next?secret=1");
    setTimeout(() => { throw new TypeError("boom"); });
    fetch("/api/missing?token=abc");
    const x = new XMLHttpRequest();
    x.open("POST", "/api/xhr");
    x.send("{}");
  `);
  await page.waitForTimeout(300);
  await drain(rec);
  expect(rec.customs("oxy-nav")).toContainEqual({ tag: "oxy-nav", path: "/next" });
  expect(rec.customs("oxy-error")[0]).toMatchObject({ name: "TypeError", message: "boom" });
  const network = rec.customs("oxy-network");
  expect(network).toContainEqual(
    expect.objectContaining({ method: "GET", path: "/api/missing", status: 404 })
  );
  expect(network).toContainEqual(
    expect.objectContaining({ method: "POST", path: "/api/xhr", status: 200 })
  );
  expect(network.some((n) => String(n.path).includes("__oxy"))).toBe(false);
  expect(sentText(rec)).not.toContain("token=abc");
});

test("a click is placed and named; a dead one is reported, an answered one is not", async ({
  page
}) => {
  const rec = await openApp(page, {
    body:
      "<button id='dead' class='btn primary'>Dead</button>" +
      "<button id='live' onclick=\"this.textContent='done'\">Live</button>"
  });
  await page.click("#dead");
  await page.waitForTimeout(1200);
  await page.click("#live");
  await page.waitForTimeout(1200);
  await drain(rec);
  const clicks = rec.customs("oxy-click");
  expect(clicks).toHaveLength(2);
  for (const c of clicks) {
    expect(c.path).toBe("/");
    expect(Number(c.x)).toBeGreaterThan(0);
    expect(Number(c.y)).toBeGreaterThan(0);
  }
  const dead = rec.customs("oxy-dead-click");
  expect(dead).toHaveLength(1);
  expect(String(dead[0].el)).toContain("dead");
});

test("tags, a field visit and a form submit are reported, values masked", async ({ page }) => {
  const rec = await openApp(page, {
    body:
      "<form id='f' data-oxy-form='checkout' onsubmit='event.preventDefault()'>" +
      "<input id='qty' name='quantity'><button id='s'>Save</button></form><p id='out'>x</p>"
  });
  await page.evaluate("window.oxyReplay.tag({ store: '7' })");
  await page.click("#qty");
  await page.keyboard.type("SECRET-TYPED");
  await page.click("#out");
  await page.click("#s");
  await page.waitForTimeout(200);
  await drain(rec);
  expect(rec.customs("oxy-tags")[0]).toMatchObject({ tags: { store: "7" } });
  expect(rec.customs("oxy-field")[0]).toMatchObject({
    path: "/",
    form: "checkout",
    field: "quantity",
    filled: true
  });
  expect(rec.customs("oxy-form")[0]).toMatchObject({ path: "/", form: "checkout" });
  expect(sentText(rec)).not.toContain("SECRET-TYPED");
});

test("masked text and blocked elements stay on the device", async ({ page }) => {
  const rec = await openApp(page, {
    body:
      "<p class='oxy-mask'>MASKED-TEXT</p><div data-oxy-block>BLOCKED-TEXT</div>" +
      "<p>VISIBLE-TEXT</p>"
  });
  await drain(rec);
  const text = sentText(rec);
  expect(text).toContain("VISIBLE-TEXT");
  expect(text).not.toContain("MASKED-TEXT");
  expect(text).not.toContain("BLOCKED-TEXT");
});

test("a screen is the path under the base, with only the listed parameters", async ({ page }) => {
  const rec = await openApp(page, {
    insights: { replay: true, screenParams: ["module"] },
    path: `${BASE}?module=tasks&x=1`,
    body: "<div style='height:3000px'>long</div>"
  });
  await page.evaluate(`history.pushState({}, "", "?module=waste&x=2")`);
  await drain(rec);
  expect(rec.customs("oxy-nav")).toContainEqual({ tag: "oxy-nav", path: "/?module=waste" });
  expect(rec.customs("oxy-scroll")[0]).toMatchObject({ path: "/?module=tasks" });
});

test("a 413 stops the recording", async ({ page }) => {
  const rec = await openApp(page, { respond: () => 413, body: "<button id='b'>b</button>" });
  await drain(rec);
  expect(rec.posts.length).toBe(1);
  await show(page);
  await page.click("#b");
  await page.evaluate("window.oxyReplay.tag({ after: 'stop' })");
  await page.waitForTimeout(5500);
  await drain(rec);
  expect(rec.posts.length).toBe(1);
});

test("a click in a scrolling region is placed in it, and its depth is reported", async ({
  page
}) => {
  const rec = await openApp(page, {
    body:
      "<style>body{margin:0;height:100vh;overflow:hidden}" +
      "main{height:100vh;overflow-y:auto}</style>" +
      "<main class='shell main'><div style='height:2400px;position:relative'>" +
      "<button id='low' style='position:absolute;top:1500px'>low</button></div></main>"
  });
  await page.evaluate(`document.querySelector("main").scrollTop = 1200`);
  await page.waitForTimeout(300);
  await page.click("#low");
  await page.evaluate(`history.pushState({}, "", "other")`);
  await drain(rec);
  const click = rec.customs("oxy-click")[0];
  expect(click.sc).toBe("html > body > main.shell.main");
  expect(Number(click.y)).toBeGreaterThan(1500);
  expect(Number(click.dh)).toBe(2400);
  const scroll = rec.customs("oxy-scroll")[0];
  expect(scroll).toMatchObject({ path: "/", dh: 2400 });
  expect(Number(scroll.depth)).toBeGreaterThan(70);
});
