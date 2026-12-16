#!/usr/bin/env node
// Screenshots and a screen recording of the running app, for a pull request's Demo section
// (internal-docs/pr-demos.md). Run from the repo root, on a Crabbox box or on the laptop:
//
//   node scripts/crabbox/capture-demo.mjs [--video] [--as staff] [--out artifacts/demo] <path>...
//
// It signs in through /dev-login?as=<persona>, opens each <path> in turn and writes
// NN-<name>.png per path into --out. With --video the whole visit is recorded: flow.webm, and
// flow.gif when an ffmpeg that can write GIF is on PATH (the one Playwright downloads cannot).
//
//   --base-url <url>   default http://127.0.0.1:3000 (the app on the box). From the laptop:
//                      http://<box's 100.x address>:3000 (tailscale ip -4 crabbox-<slug>; the
//                      tailnet.oxy.tech name is forced onto HTTPS by oxy.tech's HSTS)
//   --headed           draw the browser on $DISPLAY (:99 on a box leased with --desktop), so that
//                      `crabbox artifacts collect --video` records it
//   --browser-path <p> use this browser binary instead of the Chromium Playwright downloaded
//                      (default: $CRABBOX_DEMO_BROWSER, which capture-demo.sh sets on a box that has one)
//   --pause <ms>       how long each page stays up before its screenshot (default 1500)
//
// Playwright comes from web-app's dependencies, so `pnpm install` must have run. The browser it
// drives is the one `pnpm --dir web-app exec playwright install chromium` downloads. No credential
// is read or needed: /dev-login is the app's own passwordless development sign-in.
import { spawnSync } from "node:child_process";
import { mkdirSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values: opt, positionals: paths } = parseArgs({
  allowPositionals: true,
  options: {
    "base-url": { type: "string", default: "http://127.0.0.1:3000" },
    as: { type: "string", default: "staff" },
    out: { type: "string", default: "artifacts/demo" },
    video: { type: "boolean", default: false },
    headed: { type: "boolean", default: false },
    "browser-path": { type: "string" },
    pause: { type: "string", default: "1500" },
    width: { type: "string", default: "1280" },
    height: { type: "string", default: "800" },
  },
});
if (paths.length === 0) paths.push("/");

const require = createRequire(resolve("web-app/package.json"));
const { chromium } = require("@playwright/test");

const out = resolve(opt.out);
mkdirSync(out, { recursive: true });
const size = { width: Number(opt.width), height: Number(opt.height) };
const pause = Number(opt.pause);
const base = opt["base-url"].replace(/\/+$/, "");

const browser = await chromium.launch({
  headless: !opt.headed,
  executablePath: opt["browser-path"] || process.env.CRABBOX_DEMO_BROWSER || undefined,
  args: opt.headed ? [`--window-size=${size.width},${size.height + 90}`, "--window-position=0,0"] : [],
});
const context = await browser.newContext({
  viewport: size,
  ...(opt.video ? { recordVideo: { dir: out, size } } : {}),
});
const page = await context.newPage();

// A page that keeps a connection open never reaches "networkidle"; the screenshot is taken anyway.
async function open(url) {
  try {
    await page.goto(url, { waitUntil: "networkidle", timeout: 20_000 });
  } catch (err) {
    console.log(`NOTE ${url}: ${String(err.message).split("\n")[0]}`);
  }
  await page.waitForTimeout(pause);
}

let failed = false;
try {
  let n = 0;
  for (const path of paths) {
    n += 1;
    const url =
      n === 1
        ? `${base}/dev-login?as=${encodeURIComponent(opt.as)}&next=${encodeURIComponent(path)}`
        : `${base}${path}`;
    await open(url);
    const name = path.replace(/[^A-Za-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "home";
    const file = join(out, `${String(n).padStart(2, "0")}-${name}.png`);
    await page.screenshot({ path: file });
    console.log(`CAPTURED ${file} (${page.url()})`);
  }
} catch (err) {
  failed = true;
  console.error(`capture failed: ${err.message}`);
}

// Closing the context is what finishes the .webm. saveAs waits for it to be written out.
const video = page.video();
await context.close();
const webm = join(out, "flow.webm");
let recorded = false;
if (video) {
  try {
    await video.saveAs(webm);
    await video.delete();
    recorded = true;
  } catch (err) {
    failed = true;
    console.error(`no recording was written: ${String(err.message).split("\n")[0]}`);
  }
}
await browser.close();

if (recorded) {
  console.log(`CAPTURED ${webm}`);
  // The conversion internal-docs/pr-demos.md gives. A GIF plays inline in a pull request; a .webm does not.
  const gif = join(out, "flow.gif");
  const filter = `fps=12,scale=${size.width}:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse`;
  const done = spawnSync("ffmpeg", ["-y", "-loglevel", "error", "-i", webm, "-vf", filter, gif], { stdio: "inherit" });
  if (done.status === 0) {
    console.log(`CAPTURED ${gif} (${(statSync(gif).size / 1e6).toFixed(1)} MB)`);
  } else {
    console.log("NOTE no ffmpeg here that writes GIF; convert flow.webm on the laptop");
  }
}
process.exit(failed ? 1 : 0);
