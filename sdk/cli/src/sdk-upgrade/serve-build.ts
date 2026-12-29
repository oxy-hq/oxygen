/**
 * One build of an app, served on this machine the way the platform serves it:
 * under `/customer-apps/<org>/<app>/`, every path that is not a file answered
 * with the page, and `window.__OXY_APP__` in it.
 *
 * NO DATA. Every other request gets a 503, so a screen draws its frame and
 * what it says when it cannot reach the server. That is what makes the
 * pictures of it safe to keep on disk, and it is why a screen that needs an
 * answer before it draws anything cannot be judged here.
 */

import { existsSync, readFileSync, statSync } from "node:fs";
import { createServer, type RequestListener } from "node:http";
import type { AddressInfo } from "node:net";
import { extname, join, resolve, sep } from "node:path";

/** Who the page is told it is. No such app exists, on any deployment. */
export const LOCAL_APP = {
  appId: "00000000-0000-4000-8000-000000000001",
  orgId: "00000000-0000-4000-8000-000000000002",
  projectId: "00000000-0000-4000-8000-000000000003",
  environment: "production",
  buildId: "local"
} as const;

const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".webp": "image/webp",
  ".woff2": "font/woff2",
  ".wasm": "application/wasm"
};

/**
 * Tell the check when the page has drawn something, by the rule the platform's
 * own runtime uses (`looksMounted` in `api-serve/src/client/runtime.js`):
 * an element with a height that holds something. An empty mount node is a
 * blank page.
 */
const TELL_WHEN_DRAWN = `(function (beacon) {
  var send = window.fetch.bind(window);
  function holds(el) {
    return /^(img|svg|canvas|video|iframe|input|object|embed)$/i.test(el.tagName) ||
      el.childElementCount > 0 || !!el.shadowRoot || (el.textContent || "").trim() !== "";
  }
  function drawn() {
    var all = document.body ? document.body.querySelectorAll("*") : [];
    for (var i = 0; i < Math.min(all.length, 200); i++) {
      if (/^(SCRIPT|STYLE|LINK|NOSCRIPT)$/.test(all[i].tagName) || !holds(all[i])) continue;
      if (all[i].getBoundingClientRect().height > 0) return true;
    }
    return false;
  }
  var timer = setInterval(function () {
    if (!drawn()) return;
    clearInterval(timer);
    send(beacon, { method: "POST", body: "oxy-app-ready" });
  }, 100);
})`;

/** Where the platform serves an app, for `<org>/<app>`. */
export const basePathOf = (app: string): string => `/customer-apps/${app}/`;

/** The page as the platform hands it over: the app's identity before its own scripts. */
function pageOf(html: string, app: string): string {
  const [orgSlug, slug] = app.split("/");
  const config = { ...LOCAL_APP, orgSlug, slug, branch: "main", apiBaseUrl: "", updates: "off" };
  const beacon = `${basePathOf(app)}__oxy/beacon`;
  // `<` would let a value end the script it is written in.
  const json = (value: unknown) => JSON.stringify(value).replaceAll("<", "\\u003c");
  const script = `<script>window.__OXY_APP__=${json(config)};${TELL_WHEN_DRAWN}(${json(beacon)})</script>`;
  const at = html.indexOf("</head>");
  return at < 0 ? script + html : html.slice(0, at) + script + html.slice(at);
}

/** The file a path names inside `folder`; `undefined` when it is none, or outside it. */
function fileAt(folder: string, path: string): string | undefined {
  const file = join(folder, path);
  if (!file.startsWith(folder + sep)) return undefined;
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

function answers(folder: string, app: string): RequestListener {
  const base = basePathOf(app);
  return (request, response) => {
    const path = decoded((request.url ?? "/").split("?")[0] ?? "/");
    const inside = path.startsWith(base) ? path.slice(base.length) : undefined;
    if (inside === undefined || /^(?:fn|__oxy)\//.test(inside)) {
      response.writeHead(503, { "content-type": "application/json" });
      response.end('{"error":"there is no server behind this check"}');
      return;
    }
    const file = fileAt(folder, inside) ?? join(folder, "index.html");
    const body = readFileSync(file);
    response.writeHead(200, {
      "content-type": TYPES[extname(file).toLowerCase()] ?? "application/octet-stream"
    });
    response.end(extname(file) === ".html" ? pageOf(body.toString("utf8"), app) : body);
  };
}

export interface ServedBuild {
  /** The app's root. */
  url: string;
  origin: string;
  close(): Promise<void>;
}

/** Serve `folder` as `app` (`<org>/<app>`), on the loopback interface only. */
export async function serveBuild(folder: string, app: string): Promise<ServedBuild> {
  if (!existsSync(join(folder, "index.html"))) throw new Error(`no index.html in ${folder}`);
  const server = createServer(answers(resolve(folder), app));
  await new Promise<void>((ready, failed) => {
    server.once("error", failed);
    server.listen(0, "127.0.0.1", ready);
  });
  const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  return {
    url: `${origin}${basePathOf(app)}`,
    origin,
    close: () =>
      new Promise((closed) => {
        server.close(() => closed());
        server.closeAllConnections();
      })
  };
}
