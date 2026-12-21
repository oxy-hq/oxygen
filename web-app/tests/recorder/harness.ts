import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";
import type { Page, Route } from "@playwright/test";

// Runs the platform's session recorder in a real browser, the way a custom app
// gets it: the page carries `window.__OXY_APP__` and the inline insights loader,
// which fetches `<base>__oxy/replay.js` after `load`. That script is assembled
// here from the same files, in the same order and inside the same scope, as
// `replay/script.rs` serves it. Every chunk the recorder posts is decoded and
// kept; nothing leaves the browser for a real network.

const HERE = fileURLToPath(new URL(".", import.meta.url));

/** `crates/custom-apps/api-serve/src`, or the copy `OXY_RECORDER_SRC` names. */
export const SRC =
  process.env.OXY_RECORDER_SRC || join(HERE, "../../../crates/custom-apps/api-serve/src");
export const ORIGIN = "https://app.test";
export const BASE = "/customer-apps/o/a/";

/** A `&str` constant of script.rs, as its string value. */
function rustStr(rs: string, name: string): string {
  const m = rs.match(new RegExp(`const ${name}: &str = ("(?:[^"\\\\]|\\\\.)*");`));
  if (!m) throw new Error(`replay/script.rs has no \`const ${name}: &str\``);
  return JSON.parse(m[1]) as string;
}

/** The part files `RECORDER_PARTS` lists, in its order (empty before the split). */
export function recorderParts(rs: string): string[] {
  const block = rs.match(/const RECORDER_PARTS:[^=]*=\s*\[([\s\S]*?)\];/);
  if (!block) return [];
  return [...block[1].matchAll(/include_str!\("recorder\/([a-z]+\.js)"\)/g)].map((m) => m[1]);
}

/** `GET <base>__oxy/replay.js`, byte for byte what `replay::script::script()` builds. */
export function recorderScript(src = SRC): string {
  const dir = join(src, "replay");
  const read = (p: string) => readFileSync(join(dir, p), "utf8");
  const rs = read("script.rs");
  const head =
    "/*! @rrweb/record 2.2.2 (https://github.com/rrweb-io/rrweb)\n" +
    `${read("vendor/LICENSE-rrweb.txt")}*/\n` +
    "(function (define, module, exports) {\n" +
    `${read("vendor/rrweb-record-2.2.2.umd.min.js")}\n` +
    "}).call(window);\n";
  const parts = recorderParts(rs);
  if (!parts.length) {
    if (existsSync(join(dir, "recorder"))) {
      throw new Error("replay/recorder/ exists but script.rs lists no RECORDER_PARTS");
    }
    return head + read("recorder.js");
  }
  const body = parts.map((p) => read(`recorder/${p}`)).join("") + read("recorder.js");
  return head + rustStr(rs, "SCOPE_OPEN") + body + rustStr(rs, "SCOPE_CLOSE");
}

export type Payload = Record<string, unknown>;
export type RrEvent = { type: number; timestamp: number; data: Payload };
/** One POST to `__oxy/replay`, decoded, with the status the fake server gave it. */
export type Chunk = {
  v: number;
  rid: string;
  seq: number;
  b: string;
  r?: number;
  events: RrEvent[];
  status: number;
  gz: boolean;
  bytes: number;
};

export type ApiAnswer = { status?: number; body?: string; delayMs?: number; hang?: boolean };

export type AppOptions = {
  body?: string;
  head?: string;
  insights?: Payload;
  basePath?: string;
  /** The page's path; defaults to the base. */
  path?: string;
  /** Status for the n-th chunk POST (0 = a network failure, `HANG` = no
   *  answer). Default 204; a chunk the server could not parse is a 400. */
  respond?: (chunk: Chunk, n: number) => number;
  /** Answers the app's own requests; default 200 `{}`. */
  api?: (url: URL, method: string) => ApiAnswer | undefined;
  /** Install Playwright's fake clock before the page loads. */
  clock?: boolean;
  /** The page loads in a background tab (`visibilityState` "hidden"). */
  hidden?: boolean;
  src?: string;
};

export type Recording = {
  page: Page;
  /** Every chunk POST, in arrival order, whatever it was answered. */
  posts: Chunk[];
  /** What the server kept: 2xx chunks, one per seq, in seq order. */
  stored(): Chunk[];
  events(): RrEvent[];
  /** The recorder's own custom events (`oxy-*`), payloads with `tag` added. */
  customs(tag?: string): Payload[];
};

const scripts = new Map<string, string>();

/** A `\uD800`-`\uDFFF` escape with no partner: JSON that `serde_json` (the
 *  server) refuses with a 400, though `JSON.parse` takes it. */
const LONE_SURROGATE =
  /\\ud[89ab][0-9a-f]{2}(?!\\ud[c-f][0-9a-f]{2})|(?<!\\ud[89ab][0-9a-f]{2})\\ud[c-f][0-9a-f]{2}/i;

/** Status `HANG`: the fake server never answers. */
export const HANG = -1;

async function answerChunk(route: Route, posts: Chunk[], respond: AppOptions["respond"]) {
  const req = route.request();
  const body = req.postDataBuffer() ?? Buffer.alloc(0);
  const gz = (req.headers()["content-encoding"] ?? "") === "gzip";
  const text = (gz ? gunzipSync(body) : body).toString("utf8");
  const chunk: Chunk = { ...JSON.parse(text), status: 0, gz, bytes: body.length };
  chunk.status = LONE_SURROGATE.test(text) ? 400 : respond ? respond(chunk, posts.length) : 204;
  posts.push(chunk);
  if (chunk.status === HANG) return;
  if (chunk.status === 0) return route.abort("failed").catch(() => undefined);
  return route.fulfill({ status: chunk.status, body: "" }).catch(() => undefined);
}

async function answerApi(route: Route, url: URL, api: AppOptions["api"]) {
  const a = api?.(url, route.request().method()) ?? {};
  if (a.hang) return;
  if (a.delayMs) await new Promise((r) => setTimeout(r, a.delayMs));
  try {
    await route.fulfill({
      status: a.status ?? 200,
      contentType: "application/json",
      body: a.body ?? "{}"
    });
  } catch {
    // The page gave up on the request first (an abort): nothing to answer.
  }
}

function pageHtml(opts: AppOptions, base: string, src: string): string {
  const app = {
    basePath: base,
    appId: "app-1",
    buildId: "build-1",
    slug: "a",
    insights: opts.insights ?? { replay: true }
  };
  const loader = readFileSync(join(src, "client/insights_loader.js"), "utf8");
  return (
    `<!doctype html><html><head><meta charset="utf-8">` +
    `<meta name="viewport" content="width=device-width, initial-scale=1">${opts.head ?? ""}` +
    `<script>window.__OXY_APP__=${JSON.stringify(app)};</script><script>${loader}</script>` +
    `</head><body>${opts.body ?? ""}</body></html>`
  );
}

/** Page code that makes `document.visibilityState` read `state`.
 *
 *  Code that runs in the page is a string throughout these specs:
 *  `tsconfig.node.json`, which typechecks `tests/`, has no DOM lib. */
const visibilityJs = (state: "hidden" | "visible") =>
  `Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "${state}" });` +
  `Object.defineProperty(document, "hidden", { configurable: true, get: () => ${state === "hidden"} });`;

/** Make `document.visibilityState` read `state`, and tell the page. */
export async function setVisibility(page: Page, state: "hidden" | "visible", fire = true) {
  const event = fire ? 'document.dispatchEvent(new Event("visibilitychange"));' : "";
  await page.evaluate(`${visibilityJs(state)}${event}`);
}

export const hide = (page: Page) => setVisibility(page, "hidden");
export const show = (page: Page) => setVisibility(page, "visible");

/** Open the fake app with the recorder running, and collect what it sends. */
export async function openApp(page: Page, opts: AppOptions = {}): Promise<Recording> {
  const src = opts.src ?? SRC;
  const base = opts.basePath ?? BASE;
  if (!scripts.has(src)) scripts.set(src, recorderScript(src));
  const script = scripts.get(src) as string;
  const posts: Chunk[] = [];
  if (opts.clock) await page.clock.install();
  if (opts.hidden) await page.addInitScript(visibilityJs("hidden"));
  await page.route("**/*", async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    if (url.origin !== ORIGIN) return route.abort();
    if (url.pathname === `${base}__oxy/replay.js`) {
      return route.fulfill({ status: 200, contentType: "text/javascript", body: script });
    }
    if (url.pathname === `${base}__oxy/replay` && req.method() === "POST") {
      return answerChunk(route, posts, opts.respond);
    }
    if (req.resourceType() === "document") {
      return route.fulfill({
        status: 200,
        contentType: "text/html",
        body: pageHtml(opts, base, src)
      });
    }
    return answerApi(route, url, opts.api);
  });
  await page.goto(ORIGIN + (opts.path ?? base));
  await page.waitForFunction("window.oxyReplay && typeof window.oxyReplay.tag === 'function'");
  return recording(page, posts);
}

function recording(page: Page, posts: Chunk[]): Recording {
  const stored = () => {
    const bySeq = new Map<number, Chunk>();
    for (const c of posts) {
      if (c.status >= 200 && c.status < 300 && !bySeq.has(c.seq)) bySeq.set(c.seq, c);
    }
    return [...bySeq.values()].sort((a, b) => a.seq - b.seq);
  };
  const events = () => stored().flatMap((c) => c.events);
  const customs = (tag?: string) =>
    events()
      .filter((e) => e.type === 5 && (!tag || e.data.tag === tag))
      .map((e) => ({ tag: e.data.tag, ...(e.data.payload as Payload) }));
  return { page, posts, stored, events, customs };
}

/** Wait until no chunk has arrived for `quietMs`. */
export async function settle(rec: Recording, quietMs = 400, maxMs = 10_000) {
  const start = Date.now();
  let seen = -1;
  let since = Date.now();
  while (Date.now() - start < maxMs) {
    if (rec.posts.length !== seen) {
      seen = rec.posts.length;
      since = Date.now();
    } else if (Date.now() - since >= quietMs) {
      return;
    }
    await new Promise((r) => setTimeout(r, 50));
  }
}

/** Hide the page, which sends what the recorder holds, and wait for it to land. */
export async function drain(rec: Recording) {
  await hide(rec.page);
  await settle(rec);
}

/** Everything the recorder stored, as one string: for "this text never left the page". */
export const sentText = (rec: Recording) => JSON.stringify(rec.posts.map((c) => c.events));
