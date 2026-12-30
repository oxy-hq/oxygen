/**
 * A made-up app in a folder of its own, with the migrations and the functions a
 * test gives it, and a world that has nothing in it but plain values.
 */

import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { type LocalApp, localApp } from "../local-app/app.js";
import { type Command, spawned } from "../sample-data/own-functions-bundle.js";
import type { TableColumn, World } from "../sample-data/world.js";

/**
 * How long a test may take that starts a real database, the app's own build or
 * a browser: that is the machine's time, and a busy one needs ten times as long.
 */
export const BUSY_MACHINE = { testTimeout: 120_000, hookTimeout: 120_000 };

/** The SDK's own esbuild: an app brings one, and this package has none. */
export const esbuild: Command = (_pnpm, [, , ...args], app) => {
  const sdk = createRequire(new URL("../../../typescript/package.json", import.meta.url));
  return spawned(join(dirname(sdk.resolve("esbuild/package.json")), "bin", "esbuild"), args, app);
};

/** The text of a function with this body. */
export const handler = (body: string): string =>
  `export default async function handler(req: { body: string }, ctx: any) {\n${body}\n}\n`;

export interface OwnApp {
  /** SQL by file name. */
  migrations?: Record<string, string>;
  /** TypeScript by function name. */
  functions?: Record<string, string>;
  /** What the manifest says of a function, by name: `{ oltp: { enabled: true } }`. */
  declared?: Record<string, object>;
  /** The secrets it reads. */
  secrets?: string[];
}

/** Write it down as a customer's project has it, and read it back. */
export function ownApp({
  migrations = {},
  functions = {},
  declared = {},
  secrets = []
}: OwnApp): LocalApp {
  const top = realpathSync(mkdtempSync(join(tmpdir(), "own-app-")));
  const dir = join(top, "apps", "shop-notes");
  const write = (path: string, text: string) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  };
  const names = [...new Set([...Object.keys(functions), ...Object.keys(declared)])];
  const manifest = {
    schemaVersion: 2,
    slug: "shop-notes",
    orgSlug: "corner-shop",
    name: "Shop notes",
    build: { outDir: "out" },
    migrations: { dir: "migrations" },
    env: Object.fromEntries(secrets.map((key) => [key, { required: true }])),
    functions: Object.fromEntries(names.map((name) => [name, { route: true, ...declared[name] }]))
  };
  write("oxy-app.json", JSON.stringify(manifest));
  for (const [name, sql] of Object.entries(migrations)) write(`public/migrations/${name}`, sql);
  for (const [name, code] of Object.entries(functions)) write(`functions/${name}.ts`, code);
  return localApp(dir);
}

const VALUES = {
  string: (name: string, i: number) => `${name} ${i + 1}`,
  integer: (_name: string, i: number) => i + 1,
  number: (_name: string, i: number) => i + 0.5,
  boolean: (_name: string, i: number) => i % 2 === 0,
  date: (_name: string, i: number) => `2026-12-${String(i + 1).padStart(2, "0")}`,
  datetime: (_name: string, i: number) => `2026-12-${String(i + 1).padStart(2, "0")}T09:00:00Z`
};

const valueFor = ({ name, type, oneOf }: TableColumn, i: number): unknown =>
  oneOf ? oneOf[i % oneOf.length] : VALUES[type](name, i);

/** A world of plain values: `item 1`, `2`, `2026-12-03`. */
export const plainWorld = (answers: Partial<World> = {}): World => ({
  semantic: async () => ({ columns: ["items__item"], rows: [["tray"]] }),
  sql: async () => ({ columns: ["one"], rows: [[1]] }),
  add: () => undefined,
  rowsFor: async ({ columns }) =>
    Array.from({ length: 6 }, (_, i) =>
      Object.fromEntries(columns.map((column) => [column.name, valueFor(column, i)]))
    ),
  copy: async () => undefined,
  note: () => undefined,
  close: async () => undefined,
  ...answers
});
