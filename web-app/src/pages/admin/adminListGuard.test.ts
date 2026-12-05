import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

/**
 * The staff console's one pagination contract and its page kit, held mechanically
 * (proposal 2026-11-14, step 4).
 *
 * 1. **One `Link` reader.** A paged admin list answers a bare array with `Link:
 *    rel="next"` (`services/api/adminList.ts`). The console had three hand-written
 *    parsers and two lists that guessed "a full page means more" instead; a new list
 *    reads its pages through `fetchAdminPage` / `useAdminList`, never its own regex.
 * 2. **Every admin page is drawn with the kit.** Its `index.tsx` names a frame
 *    (`AdminPage`, `AdminPageBar`, a column browser) and a loading/failed/empty
 *    state (`AdminAsync`, or `useAdminList`). Pages that compose children which do
 *    their own fetching are a backlog that only shrinks. A page whose index routes to
 *    pages of its own keeps them in `pages/`, and every one of those states its own.
 */

const SRC = path.resolve(__dirname, "../..");
const ADMIN = path.resolve(__dirname);

function sources(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const full = path.join(dir, name);
    if (statSync(full).isDirectory()) {
      if (name !== "node_modules") sources(full, out);
    } else if (/\.(ts|tsx)$/.test(name) && !/\.test\.tsx?$/.test(name)) {
      out.push(full);
    }
  }
  return out;
}

const rel = (file: string) => path.relative(SRC, file).split(path.sep).join("/");

describe("admin list pagination", () => {
  it("reads Link headers only in services/api/adminList.ts", () => {
    // A `rel="next"` regex, or a read of the `link` header off a response.
    const parser = /rel=\\?"\?next|rel="\?next|headers\??\.link\b|headers\??\.\[?["']link["']/;
    const offenders = sources(SRC)
      .filter((file) => rel(file) !== "services/api/adminList.ts")
      .filter((file) =>
        readFileSync(file, "utf8")
          .split("\n")
          // Prose may name the header; code may not read it.
          .filter((line) => !/^\s*(\/\/|\*|\/\*)/.test(line))
          .some((line) => parser.test(line))
      )
      .map(rel);
    expect(offenders).toEqual([]);
  });
});

/** Pages that compose children which fetch for themselves; shrink only. */
const NO_ASYNC_BACKLOG = [
  "AdminHome", // each report renders its own `okTone: "unknown"` state
  "AdminObservability", // tabs, each its own `AdminAsync`
  "AdminTenantsCockpit" // `TenantBrowser` holds the `AdminAsync`
];
/** Not a page: the console's shell. */
const NOT_A_PAGE = ["AdminLayout"];

const pages = readdirSync(ADMIN)
  .filter((name) => /^Admin[A-Z]/.test(name) && !NOT_A_PAGE.includes(name))
  .filter((name) => {
    try {
      return statSync(path.join(ADMIN, name, "index.tsx")).isFile();
    } catch {
      return false;
    }
  });

/**
 * The files that must state loading, failure and empty: the index, or, for a page whose
 * index routes to pages of its own, every file in its `pages/`.
 */
function stateFiles(name: string): string[] {
  const routed = path.join(ADMIN, name, "pages");
  try {
    const files = readdirSync(routed)
      .filter((file) => /\.tsx$/.test(file) && !/\.test\.tsx$/.test(file))
      .map((file) => path.join(routed, file));
    if (files.length > 0) return files;
  } catch {
    // No `pages/`: the index is the page.
  }
  return [path.join(ADMIN, name, "index.tsx")];
}

describe("admin pages use the kit", () => {
  it("finds the pages it checks", () => {
    expect(pages.length).toBeGreaterThan(15);
  });

  it.each(pages)("%s draws its frame with the kit", (name) => {
    const src = readFileSync(path.join(ADMIN, name, "index.tsx"), "utf8");
    expect(src).toMatch(/\b(AdminPage|AdminPageBar|AdminDetailHeader|ColumnBrowser|ColumnPane)\b/);
  });

  it.each(pages)("%s states loading, failure and empty through the kit", (name) => {
    const without = stateFiles(name)
      .filter((file) => !/\b(AdminAsync|useAdminList)\b/.test(readFileSync(file, "utf8")))
      .map((file) => path.relative(ADMIN, file).split(path.sep).join("/"));
    if (NO_ASYNC_BACKLOG.includes(name)) {
      // Fixed: take it off the backlog.
      expect(
        without.length,
        `${name} now uses the kit; delete it from NO_ASYNC_BACKLOG`
      ).toBeGreaterThan(0);
    } else {
      expect(without, "these render no AdminAsync").toEqual([]);
    }
  });

  it("keeps the backlog to pages that exist", () => {
    for (const name of NO_ASYNC_BACKLOG) expect(pages).toContain(name);
  });
});
