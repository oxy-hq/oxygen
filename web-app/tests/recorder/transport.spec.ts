import { expect, test } from "@playwright/test";
import { type Chunk, drain, HANG, hide, openApp, type Recording, settle, show } from "./harness";

// Sending (#20): a failed chunk is resent under the same seq, a lost one is
// followed by one recovery snapshot, and nothing grows without bound. The fake
// clock drives the five-second flush and the resend waits; the page changes
// its DOM every second, as an app that polls does.

const TICKING =
  "<p id='tick'>0</p><script>setInterval(() => { tick.textContent = String(Date.now()); }, 1000);</script>";

/** Step the fake clock `ms` forward, letting each step's sends land. */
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

const tries = (rec: Recording, seq: number) => rec.posts.filter((c) => c.seq === seq);
const snapshots = (chunks: Chunk[]) => chunks.flatMap((c) => c.events).filter((e) => e.type === 2);
const recovered = (rec: Recording) => rec.customs("oxy-meta").filter((m) => m.recovered === 1);

test("every chunk says r: 2, and the recording starts with oxy-meta rev 2", async ({ page }) => {
  const rec = await openApp(page, { body: "<p>x</p>" });
  await drain(rec);
  expect(rec.posts.length).toBeGreaterThan(0);
  expect(rec.posts.every((c) => c.r === 2)).toBe(true);
  expect(rec.customs("oxy-meta")[0]).toMatchObject({ rev: 2 });
});

test("#20 a 500 then a 204: the chunk is resent under its seq, stored once, no snapshot", async ({
  page
}) => {
  const rec = await openApp(page, {
    clock: true,
    body: TICKING,
    respond: (_c, n) => (n === 0 ? 500 : 204)
  });
  await paused(rec);
  await advance(rec, 9000);
  const first = tries(rec, 0);
  expect(first.map((c) => c.status)).toEqual([500, 204]);
  expect(first[0].events).toEqual(first[1].events);
  await drain(rec);
  expect(snapshots(rec.stored())).toHaveLength(1);
  expect(recovered(rec)).toHaveLength(0);
});

test("#20 a 502, then the page hides: the waiting chunk goes under its own seq", async ({
  page
}) => {
  const rec = await openApp(page, {
    clock: true,
    body: TICKING,
    respond: (_c, n) => (n === 0 ? 502 : 204)
  });
  await paused(rec);
  for (let i = 0; i < 60 && rec.posts.length === 0; i += 1) await advance(rec, 100, 100);
  expect(rec.posts.map((c) => c.status)).toEqual([502]);
  await hide(page);
  await settle(rec);
  await advance(rec, 12000);
  expect(tries(rec, 0).map((c) => c.status)).toEqual([502, 204]);
  const seqs = rec.posts.map((c) => c.seq);
  expect(new Set(seqs.filter((s) => s !== 0)).size).toBe(seqs.filter((s) => s !== 0).length);
  expect(snapshots(rec.stored())).toHaveLength(1);
});

test("#20 a chunk that fails three times is lost, and one recovery snapshot follows", async ({
  page
}) => {
  const rec = await openApp(page, {
    clock: true,
    body: TICKING,
    respond: (c) => (c.seq === 0 ? 500 : 204)
  });
  await paused(rec);
  await advance(rec, 30000);
  expect(tries(rec, 0).map((c) => c.status)).toEqual([500, 500, 500]);
  await drain(rec);
  expect(rec.stored().some((c) => c.seq === 0)).toBe(false);
  expect(recovered(rec)).toHaveLength(1);
  expect(snapshots(rec.stored())).toHaveLength(1);
});

test("#20 ten minutes of 500s: three tries a chunk, nothing piles up, then one recovery", async ({
  page
}) => {
  test.setTimeout(120_000);
  let failing = true;
  const rec = await openApp(page, {
    clock: true,
    body: TICKING,
    respond: () => (failing ? 500 : 204)
  });
  await paused(rec);
  await advance(rec, 600_000, 5000);
  const bySeq = new Map<number, number>();
  for (const c of rec.posts) bySeq.set(c.seq, (bySeq.get(c.seq) ?? 0) + 1);
  expect(Math.max(...bySeq.values())).toBeLessThanOrEqual(3);
  // One chunk per flush: the queue is not holding chunks back.
  expect(bySeq.size).toBeGreaterThan(110);
  expect(bySeq.size).toBeLessThan(125);
  failing = false;
  await advance(rec, 30000, 1000);
  await drain(rec);
  expect(recovered(rec)).toHaveLength(1);
  expect(snapshots(rec.stored())).toHaveLength(1);
});

test("#20 offline: nothing is sent; back online, everything goes in order", async ({ page }) => {
  const rec = await openApp(page, { clock: true, body: TICKING });
  await paused(rec);
  await advance(rec, 6000);
  const before = rec.posts.length;
  expect(before).toBeGreaterThan(0);
  await page.context().setOffline(true);
  await advance(rec, 30000);
  expect(rec.posts.length).toBe(before);
  await page.context().setOffline(false);
  await advance(rec, 2000);
  const seqs = rec.posts.map((c) => c.seq);
  expect(seqs.length).toBeGreaterThan(before + 4);
  expect(seqs).toEqual(seqs.map((_, i) => i));
  expect(recovered(rec)).toHaveLength(0);
});

test("#20 a send nobody answers is given up after 15 s and resent", async ({ page }) => {
  const rec = await openApp(page, {
    clock: true,
    body: TICKING,
    respond: (_c, n) => (n === 0 ? HANG : 204)
  });
  await paused(rec);
  await advance(rec, 25000);
  expect(tries(rec, 0).map((c) => c.status)).toEqual([HANG, 204]);
});

// A first screen as large as production's (its snapshot alone is over the 60 KiB
// every keepalive request of a page shares), and one under it.
const ROWS = (n: number) =>
  Array.from({ length: n }, (_, i) => `<div class='row'>Row ${i} lorem ipsum</div>`).join("");
const BIG = `<button id='go' onclick="this.textContent+='!'">Go</button>${ROWS(1500)}`;
const MID = `<button id='go' onclick="this.textContent+='!'">Go</button>${ROWS(280)}`;

/** A closing tab: `visibilitychange` and `pagehide` in one task, as the browser fires them. */
const close = (rec: Recording) =>
  rec.page.evaluate(`
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false }));
  `);

/** Keepalive posts are sent as they are; the normal path gzips. */
const keepalive = (chunks: Chunk[]) => chunks.filter((c) => !c.gz);
const marks = (chunks: Chunk[]) =>
  chunks
    .flatMap((c) => c.events)
    .filter((e) => e.type === 5)
    .map((e) => {
      const tag = String(e.data.tag);
      const state = (e.data.payload as { state?: string } | undefined)?.state;
      return state ? `${tag}:${state}` : tag;
    });

test("#20 a waiting chunk too large for keepalive does not hold back a closing tab's tail", async ({
  page
}) => {
  const rec = await openApp(page, { body: BIG, respond: (_c, n) => (n === 0 ? 503 : 204) });
  await expect.poll(() => rec.posts.length, { timeout: 15_000 }).toBeGreaterThan(0);
  expect(rec.posts[0].bytes).toBeGreaterThan(0);
  await page.click("#go");
  const before = rec.posts.length;
  await close(rec);
  await settle(rec);
  const tail = keepalive(rec.posts.slice(before)).filter((c) => c.seq !== 0);
  expect(marks(tail)).toEqual(
    expect.arrayContaining(["oxy-click", "oxy-visibility:hidden", "oxy-visibility:gone"])
  );
});

// A screen change in a page's last seconds can be larger than the keepalive room.
// It used to hold back the page's `hidden` / `gone` with it, so Live kept a person
// who had left listed as idle for fifteen minutes. That moment's events now go
// alone, with every visibility state still queued, and nothing sent after them
// says an older state. A closing tab fires `visibilitychange` first; a page
// navigated away from fires `pagehide` first.
const GROW =
  "<button id='grow'>Grow</button><div id='list'></div><script>grow.onclick = () => { " +
  "list.innerHTML = Array.from({ length: 1500 }, (_, i) => " +
  '"<div class=\'row\'>Row " + i + " lorem ipsum</div>").join(""); };</script>';

/** A page navigated away from: `pagehide`, then `visibilitychange`. */
const navigateAway = (rec: Recording) =>
  rec.page.evaluate(`
    window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false }));
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
  `);

/** Live's reading: the last visibility state of the chunks kept, in `seq` order. */
const lastState = (chunks: Chunk[]) => {
  const bySeq = new Map<number, Chunk>();
  for (const c of chunks) if (!bySeq.has(c.seq)) bySeq.set(c.seq, c);
  const states = [...bySeq.values()]
    .sort((a, b) => a.seq - b.seq)
    .flatMap((c) =>
      marks([c])
        .filter((m) => m.startsWith("oxy-visibility:"))
        .slice(-1)
    );
  return states[states.length - 1];
};

for (const leave of [
  { how: "a closing tab", go: close, says: "oxy-visibility:gone" },
  { how: "a page navigated away from", go: navigateAway, says: "oxy-visibility:hidden" }
]) {
  test(`#20 a screen change too large for keepalive does not hold back the state of ${leave.how}`, async ({
    page
  }) => {
    const rec = await openApp(page, { body: GROW });
    await expect.poll(() => rec.posts.length, { timeout: 15_000 }).toBeGreaterThan(0);
    await page.click("#grow");
    const before = rec.posts.length;
    await leave.go(rec);
    await settle(rec);
    // What a page that is really gone gets out: its keepalive requests (the
    // normal way compresses first, too late for a page that is gone).
    const after = rec.posts.slice(before);
    const now = keepalive(after);
    expect(marks(now)).toContain(leave.says);
    // The first of them already says the page is away: a later keepalive
    // request from the same unload does not always arrive.
    expect(marks(now.slice(0, 1)).some((m) => /^oxy-visibility:(hidden|gone)$/.test(m))).toBe(true);
    expect(now.some((c) => c.events.some((e) => e.type === 3))).toBe(false);
    expect(lastState([...rec.posts.slice(0, before), ...now])).toMatch(/:(hidden|gone)$/);
    // The held screen change still goes the normal way here (the page is not
    // really gone), under a seq of its own, and says no state.
    expect(after.some((c) => c.events.some((e) => e.type === 3))).toBe(true);
    expect(new Set(after.map((c) => c.seq)).size).toBe(after.length);
    expect(lastState(rec.posts)).toMatch(/:(hidden|gone)$/);
  });
}

for (const away of [
  { how: "hidden (a tab switch)", go: (rec: Recording) => hide(rec.page) },
  { how: "navigated away from", go: navigateAway }
]) {
  test(`#20 shown, changed and ${away.how} within one flush: what goes later says no older state`, async ({
    page
  }) => {
    const rec = await openApp(page, { body: GROW });
    await expect.poll(() => rec.posts.length, { timeout: 15_000 }).toBeGreaterThan(0);
    await hide(page);
    await settle(rec);
    await show(page);
    await page.click("#grow");
    const before = rec.posts.length;
    await away.go(rec);
    await settle(rec);
    const after = rec.posts.slice(before);
    expect(marks(after)).toEqual(
      expect.arrayContaining(["oxy-visibility:visible", "oxy-visibility:hidden"])
    );
    // The screen change went later, under a higher seq than the hide: had it
    // kept the earlier `visible`, Live would list the page as on screen.
    expect(after.some((c) => c.events.some((e) => e.type === 3))).toBe(true);
    expect(lastState(rec.posts)).toBe("oxy-visibility:hidden");
  });
}

test("#20 a closing tab posts a waiting chunk once, not again at pagehide", async ({ page }) => {
  const rec = await openApp(page, { body: MID, respond: (_c, n) => (n === 0 ? 503 : 204) });
  await expect.poll(() => rec.posts.length, { timeout: 15_000 }).toBeGreaterThan(0);
  await page.click("#go");
  const before = rec.posts.length;
  await close(rec);
  await settle(rec);
  const sent = keepalive(rec.posts.slice(before));
  expect(sent.filter((c) => c.seq === 0)).toHaveLength(1);
  expect(marks(sent)).toEqual(expect.arrayContaining(["oxy-visibility:gone"]));
});

test("#20 a resend the server refuses is dropped, not posted again at every hide", async ({
  page
}) => {
  let firstTry = true;
  const rec = await openApp(page, {
    body: BIG,
    respond: (c) => {
      if (c.seq !== 0) return 204;
      const status = firstTry ? 503 : 404;
      firstTry = false;
      return status;
    }
  });
  await expect.poll(() => tries(rec, 0).length, { timeout: 20_000 }).toBe(2);
  for (let i = 0; i < 2; i += 1) {
    await page.click("#go");
    const before = rec.posts.length;
    await hide(page);
    await settle(rec);
    // The first hide's tail fits a keepalive request; the second carries the recovery
    // snapshot that followed the loss, so it goes the normal way, as a tab switch allows.
    expect(marks(rec.posts.slice(before))).toContain("oxy-visibility:hidden");
    await show(page);
  }
  expect(tries(rec, 0).map((c) => c.status)).toEqual([503, 404]);
});
