/**
 * One built app, served on this machine the way the platform serves it: under
 * `/customer-apps/<org>/<app>/`, every address that is not a file answered with
 * the page, `window.__OXY_APP__` in it, and its data calls answered by an
 * {@link AnswerSource}.
 *
 * On the loopback interface only, and it asks nothing of any other host: what a
 * source cannot answer is refused here.
 */

import { existsSync, readFileSync, statSync } from "node:fs";
import {
  createServer,
  type IncomingMessage,
  type RequestListener,
  type ServerResponse
} from "node:http";
import type { AddressInfo } from "node:net";
import { extname, join, resolve, sep } from "node:path";
import { admitsLocalRequest } from "../commands/proxy-app.js";
import { type Answer, type AnswerSource, LOCAL_IDS, messageOf, refusal } from "./answers.js";
import type { LocalApp } from "./app.js";
import { callAt, type DataCall } from "./calls.js";
import { bytesOf, type Files, sendStored, withFilesAt } from "./files.js";

const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".webmanifest": "application/manifest+json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".webp": "image/webp",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
  ".wasm": "application/wasm"
};

/** One data call and how it went, in the order they came. */
export interface LoggedCall extends DataCall {
  status: number;
}

export interface ServeOptions {
  answer: AnswerSource;
  /** A free one when absent. */
  port?: number;
  /** HTML put at the start of every page's `<head>`, before the app's own scripts. */
  head?: string;
  /** Told of every call a page waits for, and its answer: `undefined` when nothing here answers it. */
  hear?(call: DataCall, answer: Answer | undefined): void;
  /** What the app's functions have stored, and where a page adds a file. */
  files?: Files;
}

export interface ServedApp {
  /** The app's root. */
  url: string;
  origin: string;
  log: LoggedCall[];
  close(): Promise<void>;
}

/** `<` would let a value end the script it is written in. */
export const inScript = (value: unknown): string =>
  JSON.stringify(value).replaceAll("<", "\\u003c");

/** A browser reaches out for such a hint whatever else the page may load. */
const HINTS = /<link\b[^>]*\brel=["']?[^"'>]*\b(preconnect|dns-prefetch)\b[^>]*>/gi;

function pageOf(written: string, app: LocalApp, head: string): string {
  const html = written.replace(HINTS, "");
  const config = {
    ...LOCAL_IDS,
    orgSlug: app.orgSlug,
    slug: app.slug,
    branch: "main",
    environment: "production",
    buildId: "local",
    basePath: app.basePath,
    apiBaseUrl: "",
    updates: "off"
  };
  const added = `<script>window.__OXY_APP__=${inScript(config)}</script>${head}`;
  const at = html.indexOf("<head>");
  return at < 0 ? added + html : html.slice(0, at + 6) + added + html.slice(at + 6);
}

/** The file a path names inside `folder`; `undefined` when it is none, or outside it. */
function fileAt(folder: string, path: string): string | undefined {
  const file = join(folder, path);
  if (file !== folder && !file.startsWith(folder + sep)) return undefined;
  // An exported multi-page app has `stores.html` for `stores`.
  return [file, `${file}.html`, join(file, "index.html")].find(
    (candidate) => existsSync(candidate) && statSync(candidate).isFile()
  );
}

function decoded(path: string): string {
  try {
    return decodeURIComponent(path);
  } catch {
    return path;
  }
}

async function bodyOf(request: IncomingMessage): Promise<unknown> {
  const text = (await bytesOf(request)).toString("utf8");
  if (text === "") return undefined;
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

/** A function answers as an event stream: what it returned, then the status it returned it with. */
function stream({ status, json, thrown }: Answer): string {
  if (thrown !== undefined) {
    return `event: error\ndata: ${JSON.stringify({ error: "FunctionError", message: thrown })}\n\n`;
  }
  const value = JSON.stringify(json ?? null);
  return `event: data\ndata: ${value}\n\nevent: done\ndata: ${JSON.stringify({ status })}\n\n`;
}

/** The older addresses send the header as the first row, and every value as text. */
function withHeaderRow(json: unknown): unknown {
  const { columns, rows } = json as { columns?: string[]; rows?: unknown[][] };
  if (!columns || !rows) return json;
  const text = (value: unknown): string => {
    if (value === null || value === undefined) return "";
    return typeof value === "string" ? value : JSON.stringify(value);
  };
  return [columns, ...rows.map((row) => row.map(text))];
}

function send(response: ServerResponse, call: DataCall, answer: Answer): void {
  if (call.kind === "function") {
    response.writeHead(200, { "content-type": "text/event-stream" });
    response.end(withFilesAt(`http://${response.req.headers.host}`, stream(answer)));
    return;
  }
  response.writeHead(answer.status, { "content-type": "application/json" });
  if (answer.json === undefined) response.end();
  else response.end(JSON.stringify(call.headerRow ? withHeaderRow(answer.json) : answer.json));
}

/**
 * A file with a sum of what is in it for a name: a browser keeps it, as on the
 * platform. Else Safari holds the scripts once more for every page that is
 * opened again.
 */
const KEPT = /^assets\/.*[-.][\w-]{8,}\.\w+$/;
const FOR_GOOD = { "cache-control": "public, max-age=31536000, immutable" };

/** The page or file at `path`, or 404 when it names a file the app does not have. */
function sendFile(response: ServerResponse, path: string, app: LocalApp, head = ""): void {
  const inside = path.startsWith(app.basePath) ? path.slice(app.basePath.length) : undefined;
  const folder = resolve(app.built);
  const found = inside === undefined ? undefined : fileAt(folder, inside);
  const isPage = inside !== undefined && !/\.\w+$/.test(inside);
  if (!found && !isPage) {
    response.writeHead(404).end();
    return;
  }
  const file = found ?? join(folder, "index.html");
  const type = extname(file).toLowerCase();
  const bytes = readFileSync(file);
  response.writeHead(200, {
    "content-type": TYPES[type] ?? "application/octet-stream",
    ...(found && inside && KEPT.test(inside) ? FOR_GOOD : {})
  });
  response.end(type === ".html" ? pageOf(bytes.toString("utf8"), app, head) : bytes);
}

/** Answers a call, tells who listens, and keeps it in `log`. */
async function answerCall(
  response: ServerResponse,
  call: DataCall,
  { answer: source, hear }: ServeOptions,
  log: LoggedCall[]
): Promise<void> {
  const found = await source(call).catch((cause) => refusal(500, messageOf(cause)));
  // A page that has gone on does not wait for it, and what closing cuts off is nobody's fault.
  if (!response.req.socket.destroyed) hear?.(call, found);
  const answer = found ?? refusal(404, `nothing here answers ${call.method} ${call.path}`);
  log.push({ ...call, status: answer.status });
  send(response, call, answer);
}

/**
 * A server on this machine's own interface only, at a free port unless one is
 * named. Another site in the same browser finds that address, too: it gets nothing.
 */
export async function onThisMachine(
  listener: RequestListener,
  port = 0
): Promise<{ origin: string; close(): Promise<void> }> {
  const server = createServer((request, response) => {
    if (admitsLocalRequest(request.headers)) listener(request, response);
    else response.writeHead(403).end();
  });
  await new Promise<void>((ready, failed) => {
    server.once("error", failed);
    server.listen(port, "127.0.0.1", ready);
  });
  return {
    origin: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
    close: () =>
      new Promise((closed) => {
        server.close(() => closed());
        server.closeAllConnections();
      })
  };
}

/** Serve `app`'s built pages. The caller closes it. */
export async function serveApp(app: LocalApp, options: ServeOptions): Promise<ServedApp> {
  if (!existsSync(join(app.built, "index.html"))) throw new Error(`no index.html in ${app.built}`);
  const log: LoggedCall[] = [];
  const respond = async (request: IncomingMessage, response: ServerResponse): Promise<void> => {
    const { pathname, search } = new URL(request.url ?? "/", "http://localhost");
    const path = decoded(pathname);
    const named = callAt(path, app.basePath);
    if (!named && (await sendStored(request, response, path, options.files ?? new Map()))) return;
    if (!named) return sendFile(response, path, app, options.head);
    const method = request.method ?? "GET";
    const call = { ...named, method, path, query: search, body: await bodyOf(request) };
    return answerCall(response, call, options, log);
  };
  const { origin, close } = await onThisMachine((request, response) => {
    respond(request, response).catch(() => response.destroy());
  }, options.port);
  return { url: `${origin}${app.basePath}`, origin, log, close };
}

/** The person ends it: with Ctrl-C, or by ending the terminal it runs in. Gives the code to end with. */
export const untilEnded = (): Promise<number> =>
  new Promise((done) => {
    for (const [signal, number] of Object.entries({ SIGHUP: 1, SIGINT: 2, SIGTERM: 15 }))
      process.once(signal, () => done(128 + number));
  });

/** Then leave at once in the ordinary way: it takes the browser and every `claude` along. */
export const endWithEverything = (): void => void untilEnded().then((code) => process.exit(code));
