/** Tables of a made-up app, made by its migrations in the real Postgres in memory. */

import { createTestContext } from "@oxy-hq/sdk/testing";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { LocalApp } from "../local-app/app.js";
import { BUSY_MACHINE, ownApp, plainWorld } from "../testing/own-app.js";
import { type OwnTables, ownTables } from "./own-tables.js";
import type { TableShape } from "./world.js";

vi.setConfig(BUSY_MACHINE);

const TABLES = `
  CREATE TABLE deliveries (
    id int PRIMARY KEY,
    store text NOT NULL REFERENCES stores(name),
    receipt text,
    state text NOT NULL CHECK (state IN ('here', 'late')),
    arrived date NOT NULL
  );
  CREATE UNIQUE INDEX one_receipt ON deliveries (receipt) WHERE receipt IS NOT NULL;

  CREATE TABLE plans (
    id int PRIMARY KEY,
    share numeric(4, 3) NOT NULL CHECK (share > 0 AND share <= 1),
    starts date NOT NULL,
    ends date NOT NULL,
    CHECK (ends > starts),
    content jsonb NOT NULL CHECK (jsonb_typeof(content) = 'array')
  );
  CREATE TABLE codes (code text NOT NULL CHECK (code = 'x' || code));
  CREATE TABLE units (name text PRIMARY KEY);
  INSERT INTO units VALUES ('case'), ('each');
  CREATE TABLE bills (
    id int PRIMARY KEY, picture_key text, deleted_at timestamptz, counts jsonb NOT NULL,
    file_key text NOT NULL
  );
  CREATE TABLE contracts (id int PRIMARY KEY, agreement jsonb NOT NULL);
  CREATE TABLE payments (id int PRIMARY KEY, contract int NOT NULL REFERENCES contracts(id));
  CREATE TABLE changes (id int PRIMARY KEY, state text NOT NULL, way text);
  CREATE TABLE moves (id int PRIMARY KEY, way text NOT NULL CHECK (way IN ('in', 'out')));
  CREATE TABLE trips (id int PRIMARY KEY, way text NOT NULL CHECK (way IN ('car', 'foot')));
  CREATE TABLE rounds (id int PRIMARY KEY, step text NOT NULL CHECK (step IN ('open', 'reported')));
  INSERT INTO rounds VALUES (1, 'reported'), (2, 'open');
  CREATE TABLE reports (id int PRIMARY KEY, round int UNIQUE REFERENCES rounds(id));
  CREATE TABLE schema_migrations (version text PRIMARY KEY);
`;

let own: OwnTables;
const told: TableShape[] = [];

beforeAll(async () => {
  const migrations = {
    "0001_stores.sql": "CREATE TABLE stores (name text PRIMARY KEY)",
    "0002_lost.sql": "CREATE TABLE lost (id int); CREATE EXTENSION no_such_thing",
    "0003_tables.sql": TABLES
  };
  const world = plainWorld();
  const rowsFor: typeof world.rowsFor = async (table, count) => {
    told.push(table);
    return world.rowsFor(table, count);
  };
  own = (await ownTables(ownApp({ migrations }), { ...world, rowsFor })) as OwnTables;
});

afterAll(() => own.store.close());

const filled = (name: string) => own.tables.find((table) => table.name === name);

describe("an app's own tables", () => {
  it("are filled, the ones another points at first, with what their rules let in", () => {
    expect(filled("deliveries")).toEqual({ name: "deliveries", rows: 6 });
    // The plain world offers a share of 1.5, and one day for the start and the end.
    expect(filled("plans")).toEqual({ name: "plans", rows: 6 });
    const names = told.map(({ name }) => name);
    expect(names.indexOf("stores")).toBeLessThan(names.indexOf("deliveries"));
  });

  it("are told to the world with their words, their keys and what no two rows share", () => {
    expect(told).toContainEqual({
      name: "deliveries",
      columns: [
        { name: "id", type: "integer", nullable: false, unique: true },
        { name: "store", type: "string", nullable: false },
        { name: "receipt", type: "string", nullable: true, unique: true },
        { name: "state", type: "string", nullable: false, oneOf: ["here", "late"] },
        { name: "arrived", type: "date", nullable: false }
      ],
      primaryKey: ["id"],
      references: [{ column: "store", table: "stores", toColumn: "name" }]
    });
  });

  it("lend their words to a column of the same name, unless two of them mean different things", () => {
    const { columns } = told.find(({ name }) => name === "changes") as TableShape;
    expect(columns.slice(1)).toEqual([
      { name: "state", type: "string", nullable: false, oneOf: ["here", "late"] },
      { name: "way", type: "string", nullable: true }
    ]);
  });

  it("have no file, nothing that says a row is gone, and an empty list", async () => {
    const { rows } = await own.store.pg.query(
      `SELECT DISTINCT counts, picture_key AS photo, deleted_at AS gone FROM bills`
    );
    expect(rows).toEqual([{ counts: [], photo: null, gone: null }]);
  });

  it("name a file that has to be there as one of the app's own, so that a function can ask for it", async () => {
    const { rows } = await own.store.pg.query<{ key: string }>("SELECT file_key AS key FROM bills");
    const functions = { papers: { storage: { read: true } } };
    const { ctx } = createTestContext({ slug: "shop", functions }, { function: "papers" });
    const { storage } = ctx as { storage: { get(key: string): Promise<unknown> } };
    await expect(storage.get(rows[0]?.key ?? "")).resolves.toBeNull();
  });

  it("have a report on what is reported, and none on what is open", async () => {
    const { rows } = await own.store.pg.query("SELECT id, round FROM reports ORDER BY id");
    expect(rows).toEqual([
      { id: 1, round: 1 },
      { id: 2, round: null }
    ]);
  });

  it("are left as the migrations filled them, and what the app counts for itself is left out", () => {
    expect(filled("units")).toEqual({ name: "units", rows: 2, byMigrations: true });
    expect(filled("schema_migrations")).toBeUndefined();
  });

  it("say what is missing, and why", () => {
    const refused = 'new row for relation "codes" violates check constraint "codes_code_check"';
    expect(filled("codes")).toEqual({ name: "codes", rows: 0, refused });
    expect(own.gaps).toEqual([
      expect.stringMatching(/^its migration 0002_lost\.sql does not run here: .*no_such_thing/),
      `its table codes is empty: ${refused}`,
      "its table contracts is empty: only the app knows what goes in agreement",
      "its table payments is empty: it needs contracts, which is empty",
      "the entries of bills.counts, plans.content, which only the app knows"
    ]);
  });
});

it("an app without migrations has a store when a function says it uses one", async () => {
  const appWith = (functions: object) =>
    ({ ...ownApp({}), manifest: { functions } }) as unknown as LocalApp;
  expect(await ownTables(appWith({ "list-notes": {} }), plainWorld())).toBeUndefined();
  const keeps = appWith({ "list-notes": { oltp: { enabled: true } } });
  const empty = await ownTables(keeps, plainWorld());
  expect(empty?.tables).toEqual([]);
  await empty?.store.close();
});

it("rows name a place by the id that the organization's list of places has for it", async () => {
  const table = "CREATE TABLE visits (id int PRIMARY KEY, location_id text NOT NULL)";
  const declared = { "show-visits": { org: { read: true } } };
  const app = ownApp({ migrations: { "0001_visits.sql": table }, declared });
  const visits = (await ownTables(app, plainWorld())) as OwnTables;
  expect(visits.places[0]).toEqual({ id: "location_id 1", name: "location_name 1" });
  const { rows } = await visits.store.pg.query("SELECT location_id FROM visits LIMIT 1");
  expect(rows).toEqual([{ location_id: "location_id 1" }]);
  await visits.store.close();
});
