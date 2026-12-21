import { expect, type Page, test } from "@playwright/test";
import { drain, hide, openApp, type Recording, settle, show } from "./harness";

// The page hidden, shown and gone (#11), and a field visit a hide interrupts
// (#41). Hidden time is counted once per stretch; the flush rests while hidden.

const TICKING =
  "<p id='tick'>0</p><script>setInterval(() => { tick.textContent = String(Date.now()); }, 1000);</script>";

async function advance(rec: Recording, ms: number, step = 500) {
  for (let t = 0; t < ms; t += step) {
    await rec.page.clock.runFor(step);
    await settle(rec, 60, 3000);
  }
}

async function paused(rec: Recording) {
  const now = await rec.page.evaluate(() => Date.now());
  await rec.page.clock.pauseAt(now + 50);
}

const visibility = (rec: Recording) =>
  rec.customs("oxy-visibility").map((v) => ({ state: v.state, hiddenMs: v.hiddenMs }));

test("#11 a page that loads hidden says so, sends nothing until shown, and counts the time", async ({
  page
}) => {
  const rec = await openApp(page, { clock: true, hidden: true, body: TICKING });
  await paused(rec);
  await advance(rec, 12000);
  expect(rec.posts).toHaveLength(0);
  await show(page);
  await advance(rec, 6000);
  expect(rec.posts.length).toBeGreaterThan(0);
  await drain(rec);
  const [first, back] = visibility(rec);
  expect(first).toEqual({ state: "hidden", hiddenMs: undefined });
  expect(back.state).toBe("visible");
  expect(Number(back.hiddenMs)).toBeGreaterThanOrEqual(12000);
  expect(Number(back.hiddenMs)).toBeLessThan(13000);
});

test("#11 hide and show: the flush rests while hidden, the stretch is counted", async ({
  page
}) => {
  const rec = await openApp(page, { clock: true, body: TICKING });
  await paused(rec);
  await advance(rec, 6000);
  await hide(page);
  await settle(rec);
  const atHide = rec.posts.length;
  await advance(rec, 20000);
  expect(rec.posts.length).toBe(atHide);
  await show(page);
  await advance(rec, 6000);
  expect(rec.posts.length).toBeGreaterThan(atHide);
  await drain(rec);
  expect(visibility(rec).slice(0, 2)).toEqual([
    { state: "hidden", hiddenMs: undefined },
    { state: "visible", hiddenMs: 20000 }
  ]);
});

test("#11 gone, then back from the back-forward cache: each hidden second once", async ({
  page
}) => {
  const rec = await openApp(page, { clock: true, body: TICKING });
  await paused(rec);
  await hide(page);
  await advance(rec, 3000);
  await page.evaluate(
    `window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true }))`
  );
  await advance(rec, 4000);
  await show(page);
  await drain(rec);
  expect(visibility(rec).slice(0, 3)).toEqual([
    { state: "hidden", hiddenMs: undefined },
    { state: "gone", hiddenMs: 3000 },
    { state: "visible", hiddenMs: 4000 }
  ]);
});

// ── #41 ─────────────────────────────────────────────────────────────────────

const FORM = "<input id='qty' aria-label='Quantity'><p id='out'>elsewhere</p>";

/** The window losing focus: `focusout` with nowhere to go. */
async function focusLost(page: Page) {
  await page.evaluate(`
    document.hasFocus = () => false;
    const qty = document.getElementById("qty");
    qty.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: null }));
  `);
}

async function focusBack(page: Page) {
  await page.evaluate(`
    delete document.hasFocus;
    document.getElementById("qty").dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
  `);
}

const ORDERS = [
  { away: "focusout, then hide", back: "show, then focusin" },
  { away: "hide, then focusout", back: "focusin, then show" },
  { away: "focusout, then hide", back: "focusin, then show" },
  { away: "hide, then focusout", back: "show, then focusin" }
];

for (const order of ORDERS) {
  test(`#41 a visit a hide interrupts is one visit (${order.away}; ${order.back})`, async ({
    page
  }) => {
    const rec = await openApp(page, { body: FORM });
    await page.click("#qty");
    if (order.away.startsWith("focusout")) {
      await focusLost(page);
      await hide(page);
    } else {
      await hide(page);
      await focusLost(page);
    }
    if (order.back.startsWith("show")) {
      await show(page);
      await focusBack(page);
    } else {
      await focusBack(page);
      await show(page);
    }
    await page.keyboard.type("12");
    await page.click("#out");
    await drain(rec);
    const fields = rec.customs("oxy-field");
    expect(fields).toHaveLength(2);
    expect(fields[0]).toMatchObject({ field: "Quantity", filled: false });
    expect(fields[0].cont).toBeUndefined();
    expect(fields[1]).toMatchObject({ field: "Quantity", filled: true, cont: 1 });
  });
}
