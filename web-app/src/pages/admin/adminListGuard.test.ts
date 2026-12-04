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
 *    their own fetching are a backlog that only shrinks.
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

describe("admin pages use the kit", () => {
  it("finds the pages it checks", () => {
    expect(pages.length).toBeGreaterThan(15);
  });

  it.each(pages)("%s draws its frame with the kit", (name) => {
    const src = readFileSync(path.join(ADMIN, name, "index.tsx"), "utf8");
    expect(src).toMatch(/\b(AdminPage|AdminPageBar|AdminDetailHeader|ColumnBrowser|ColumnPane)\b/);
  });

  it.each(pages)("%s states loading, failure and empty through the kit", (name) => {
    const src = readFileSync(path.join(ADMIN, name, "index.tsx"), "utf8");
    const usesKit = /\b(AdminAsync|useAdminList)\b/.test(src);
    if (NO_ASYNC_BACKLOG.includes(name)) {
      // Fixed: take it off the backlog.
      expect(usesKit, `${name} now uses the kit; delete it from NO_ASYNC_BACKLOG`).toBe(false);
    } else {
      expect(usesKit, `${name}/index.tsx renders no AdminAsync`).toBe(true);
    }
  });

  it("keeps the backlog to pages that exist", () => {
    for (const name of NO_ASYNC_BACKLOG) expect(pages).toContain(name);
  });
});
