import { expect, test } from "@playwright/test";
import { drain, openApp } from "./harness";

// Requests (`oxy-network`): which ones the app cancelled (#42), and the path
// of one made with a `URL` (#44).

test("#42 an abort soon after the start is cancelled; one after 10 s is a failure", async ({
  page
}) => {
  const rec = await openApp(page, {
    clock: true,
    body: "<p>x</p>",
    api: (url) => (url.pathname.startsWith("/api/slow") ? { hang: true } : undefined)
  });
  const now = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(now + 50);
  await page.evaluate(`
    const abortAfter = (path, ms) => {
      const c = new AbortController();
      fetch(path, { signal: c.signal }).catch(() => undefined);
      setTimeout(() => c.abort(), ms);
    };
    abortAfter("/api/slow/upload", 200);
    abortAfter("/api/slow/query", 12000);
    const x = new XMLHttpRequest();
    x.open("PUT", "/api/slow/xhr");
    x.send("{}");
    setTimeout(() => x.abort(), 300);
  `);
  await page.clock.runFor(12500);
  await page.waitForTimeout(200);
  await drain(rec);
  const byPath = Object.fromEntries(rec.customs("oxy-network").map((n) => [n.path, n]));
  expect(byPath["/api/slow/upload"]).toMatchObject({ status: 0, cancelled: true, ms: 200 });
  expect(byPath["/api/slow/xhr"]).toMatchObject({ method: "PUT", status: 0, cancelled: true });
  expect(byPath["/api/slow/query"]).toMatchObject({ status: 0, ms: 12000 });
  expect(byPath["/api/slow/query"].cancelled).toBeUndefined();
});

test("#44 fetch(URL) and fetch(Request) are logged under their own path", async ({ page }) => {
  const rec = await openApp(page, {
    body: "<p>x</p>",
    api: (url) => (url.pathname === "/api/people" ? { status: 500 } : undefined)
  });
  await page.evaluate(`(async () => {
    await fetch(new URL("/api/people?page=2", location.href));
    await fetch(new Request("/api/request"));
  })()`);
  await page.waitForTimeout(200);
  await drain(rec);
  const network = rec.customs("oxy-network");
  expect(network).toContainEqual(expect.objectContaining({ path: "/api/people", status: 500 }));
  expect(network).toContainEqual(expect.objectContaining({ path: "/api/request", status: 200 }));
  expect(network.some((n) => String(n.path).includes("customer-apps"))).toBe(false);
});
