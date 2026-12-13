// Screenshots of seeded pages that demo.sh cannot reach by path alone (a click, a typed query, a
// workspace-scoped route). Runs on the box, after capture-demo.sh's browser setup:
//   crabbox run --id <slug> --no-hydrate --artifact-glob 'artifacts/seed-shots/**' \
//     --shell '. /var/lib/crabbox/browser.env; CRABBOX_DEMO_BROWSER=$CHROME_BIN node scripts/crabbox/seed-shots.mjs artifacts/seed-shots'
// Prints what each page shows, so an empty page is reported, not just photographed.
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";

const require = createRequire(resolve("web-app/package.json"));
const { chromium } = require("@playwright/test");
const out = resolve(process.argv[2] || "artifacts/seed-shots");
mkdirSync(out, { recursive: true });
const base = "http://127.0.0.1:3000";
const size = { width: 1280, height: 800 };
const query = process.env.SHOT_QUERY || "SELECT * FROM fruit_sales LIMIT 20";

async function session(persona, next = "/") {
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CRABBOX_DEMO_BROWSER || undefined });
  const page = await (await browser.newContext({ viewport: size })).newPage();
  await page.goto(`${base}/dev-login?as=${persona}&next=${next}`, { waitUntil: "networkidle", timeout: 30000 }).catch(() => {});
  await page.waitForTimeout(2000);
  return { browser, page };
}
const text = async (page) => (await page.innerText("body").catch(() => "")).replace(/\s+/g, " ").slice(0, 600);
const shot = async (page, name) => {
  await page.waitForTimeout(2500);
  await page.screenshot({ path: `${out}/${name}.png` });
  console.log("SHOT", name, page.url(), "|", await text(page));
};
const go = (page, url) => page.goto(url, { waitUntil: "networkidle", timeout: 30000 }).catch((e) => console.log("NOTE", String(e.message).split("\n")[0]));

// Staff: the workspace prefix, the Insights Inbox and the SQL client.
{
  const { browser, page } = await session("staff");
  const prefix = new URL(page.url()).pathname.replace(/\/(home)?\/?$/, "");
  console.log("PREFIX", prefix);

  await go(page, `${base}${prefix}/ide/semantic`);
  const tab = page.getByRole("tab", { name: /anomalies/i }).first();
  if (await tab.count()) await tab.click().catch(() => {});
  await shot(page, "insights-inbox");

  await go(page, `${base}${prefix}/ide/database`);
  await shot(page, "sql-client-empty");
  console.log("BUTTONS", JSON.stringify(await page.$$eval("button", (b) => b.map((x) => x.innerText.trim() || x.getAttribute("aria-label")).filter(Boolean).slice(0, 40))));
  await page.getByText("Create new query").first().click().catch(() => {});
  await page.waitForTimeout(1500);
  await page.getByRole("combobox").first().click().catch((e) => console.log("NOTE", String(e.message).split("\n")[0]));
  await page.waitForTimeout(800);
  const want = process.env.SHOT_DB || "local";
  await page.getByRole("option", { name: want, exact: true }).click().catch((e) => console.log("NOTE", String(e.message).split("\n")[0]));
  await page.waitForTimeout(800);
  const editor = page.locator(".cm-content, .monaco-editor textarea, textarea").first();
  console.log("EDITOR", await editor.count());
  if (await editor.count()) {
    await editor.click();
    await page.keyboard.type(query);
    await page.getByRole("button", { name: "Run" }).click().catch(() => {});
    await page.waitForTimeout(8000);
  }
  await shot(page, "sql-client-rows");
  await browser.close();
}

// An Acme persona: Chat with the three seeded threads.
{
  const { browser, page } = await session("owner", "/");
  console.log("OWNER HOME", page.url());
  const prefix = new URL(page.url()).pathname.replace(/\/(home)?\/?$/, "");
  await go(page, `${base}${prefix}/threads`);
  await shot(page, "chat-acme");
  await browser.close();
}
