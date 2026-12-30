/**
 * What an app's function reaches on this machine.
 *
 * The SDK's own test context stands in for the platform: it refuses what the
 * manifest does not declare, in the platform's words, and what it is asked to
 * send it only writes down. Two things are put in its place here. The app's own
 * store is the Postgres in memory (`own-tables-store.ts`), and what a function
 * reads of the data model, the warehouse and Airhouse comes from the made-up
 * world. What a call to another host or to an AI would bring back nobody can
 * make up, so those fail and say that nothing was sent.
 */

import { randomUUID } from "node:crypto";
import {
  createTestContext,
  type HostCall,
  hostError,
  type ManifestLike,
  REFUSALS,
  refuse,
  SURFACES,
  type TestContext,
  type TestDatabase
} from "@oxy-hq/sdk/testing";
import { isolateColumnNames } from "../commands/fn-dev-read-through.js";
import { declaredSecrets } from "../commands/fn-dev-seed.js";
import { LOCAL_IDS, LOCAL_PERSON, messageOf, type Rows } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import type { Files } from "../local-app/files.js";
import { databasesIn } from "./data-model.js";
import { NOT_SENT } from "./own-functions-run.js";
import { managerOf, type Place, placeCalled } from "./own-tables-places.js";
import { Connection, type Store } from "./own-tables-store.js";
import type { World } from "./world.js";

type Args = Record<string, unknown>;
type Databases = Record<string, TestDatabase>;

export interface HostOptions {
  app: LocalApp;
  /** The function. */
  name: string;
  world: World;
  databases: Databases;
  /** The app's own tables, when it has any. */
  store?: Store;
  /** The organization's stores. */
  places: Place[];
  /** The files functions leave behind for one another: each run has a context of its own. */
  files: Files;
}

const KINDS: Record<string, TestDatabase> = {
  airhouse: { dialect: "duckdb", kind: "airhouse" },
  airhouse_managed: { dialect: "duckdb", kind: "airhouse_managed" },
  postgres_managed: { dialect: "postgres", kind: "postgres_managed" },
  clickhouse: { dialect: "clickhouse", kind: "customer" }
};
/** Any other is a warehouse of the customer's own. */
const CUSTOMERS: TestDatabase = { dialect: "postgres", kind: "customer" };

/** The databases a function may name: the platform lets it write to some kinds, and not to others. */
export const databasesOf = ({ workspace }: LocalApp): Databases =>
  Object.fromEntries(
    [...databasesIn(workspace).databases].map(([name, kind]) => [name, KINDS[kind] ?? CUSTOMERS])
  );

/** The colleague a list of people needs to be a list. */
const COLLEAGUE = { id: "00000000-0000-4000-8000-0000000000ab", name: "Riley Kim" };
/** How long the name of a schema may be on the platform. */
const MAX_SCHEMA_NAME = 56;

/**
 * What a secret holds here. One that names a place has to read as an address,
 * and the address says whose it is: a call that goes there names it.
 */
const secretFor = (key: string): string =>
  /URL|URI|HOST|ENDPOINT|ORIGIN/.test(key)
    ? `https://${key.toLowerCase().replaceAll("_", "-")}.example.com`
    : "made-up";

/** `{ rows: [{…}] }`, the way a function gets them. */
const asObjects = ({ columns, rows, truncated = false }: Rows, names = columns) => ({
  rows: rows.map((row) => Object.fromEntries(names.map((name, i) => [name, row[i]]))),
  truncated
});

/** Does `work`. What goes wrong is said the way the platform says it. */
async function said<T>(surface: string, work: () => Promise<T>, before = ""): Promise<T> {
  try {
    return await work();
  } catch (cause) {
    throw hostError(surface, before + messageOf(cause));
  }
}

/** Reads of the data model, the warehouse and Airhouse, answered by the made-up world. */
function readTheWorld(t: TestContext, { world, databases }: HostOptions): void {
  const read = (surface: string, sql: unknown, database?: string) =>
    said(surface, async () => asObjects(await world.sql({ sql: String(sql), database })));
  t.override("query", ({ sql }) => read(SURFACES.query, sql));
  t.override("query_stream", async ({ sql }) => (await read(SURFACES.query, sql)).rows);
  t.override("warehouse.query", ({ database, sql }) => {
    const name = String(database);
    if (databases[name]) return read(SURFACES.warehouse, sql, name);
    throw refuse(SURFACES.warehouse, REFUSALS.databaseNotConfigured, { database: name });
  });
  t.override("airhouse.query", ({ sql }) => {
    if (t.gates.airhouse) return read(SURFACES.airhouse, sql, "airhouse");
    throw refuse(SURFACES.airhouse, REFUSALS.airhouse);
  });
  t.override("semantic.query", ({ spec }) =>
    said(SURFACES.semanticQuery, async () => {
      const question = JSON.parse(JSON.stringify(spec ?? {})) as Args;
      const rows = await world.semantic(question);
      return asObjects(rows, isolateColumnNames(rows.columns, question));
    })
  );
}

type Row = Record<string, unknown>;

/** The rows as the platform gets them, which is as JSON. What it does not take it refuses so. */
function sentRows(surface: string, rows: unknown): Row[] {
  const no = (why: string) => hostError(surface, why);
  const sent = JSON.parse(JSON.stringify(rows ?? null), (_, value) => {
    if (typeof value !== "string" || !/\p{Surrogate}/u.test(value)) return value;
    throw no("the rows cannot be read: a text in them is cut in the middle of a character");
  }) as Row[];
  if (!Array.isArray(sent) || !sent.length) throw no("`rows` must be a non-empty array");
  const isRow = (one: unknown) =>
    typeof one === "object" && !Array.isArray(one) && Object.keys(one ?? {}).length > 0;
  if (!sent.every(isRow)) throw no("each row must be an object");
  for (const column of Object.keys(sent[0] as Row)) {
    if (!sent.every((row) => column in row)) throw no(`row missing column '${column}'`);
  }
  return sent;
}

const BARE_NAME = /^[a-z_][a-z0-9_]{0,62}$/;

/**
 * The rows a function adds to Airhouse or to a warehouse are there for the next
 * question. The SQL it changes something with is only written down, and nobody
 * reads that back. The test context still says whether it may do either.
 */
function keepWhatItAdds({ state, gates }: TestContext, { world, databases }: HostOptions): void {
  const kept = (surface: string, schema: string | null) => ({
    exec: () => 0,
    append: (table: string, rows: unknown) => {
      if (schema && !BARE_NAME.test(table)) {
        const why = `append writes into ${schema} itself, so pass no schema (got "${table}")`;
        const bare = '`table` must be a bare lowercase table name such as "visits"';
        throw hostError(surface, `${bare} — ${why}`);
      }
      const added = sentRows(surface, rows);
      world.add(schema ? `${schema}.${table}` : table, added);
      return added.length;
    }
  });
  Object.assign(state.airhouse, kept(SURFACES.airhouse, gates.writerSchema));
  for (const name of Object.keys(databases)) {
    Object.assign(state.warehouse(name), kept(SURFACES.warehouse, null));
  }
}

/** `ctx.oltp`, on the app's own tables. Gives back how to end what a run left open. */
function reachOwnTables(t: TestContext, { app, store }: HostOptions): () => Promise<void> {
  const connection = store && new Connection(store);
  /** The transaction that is open on them. */
  let open: unknown;
  const { oltp, tx } = SURFACES;

  const connected = (surface: string): Connection => {
    if (!t.gates.oltp) throw refuse(surface, REFUSALS.oltp);
    if (connection) return connection;
    const says = { slug: app.slug, store: "OLTP", max: MAX_SCHEMA_NAME };
    throw refuse(surface, REFUSALS.slugCannotBackASchema, says);
  };
  const run = (surface: string, work: "query" | "exec", { id, sql, params }: Args) => {
    if (id !== undefined && id !== open) {
      throw hostError(tx, "a transaction on a warehouse does not run on this machine");
    }
    const own = connected(surface);
    if (!Array.isArray(params ?? [])) throw refuse(surface, REFUSALS.oltpParamsNotArray);
    return said(
      surface,
      () => own.run(String(sql), (params ?? []) as unknown[], work === "query"),
      surface === oltp ? `${work}: ` : ""
    );
  };
  for (const [name, surface] of [
    ["oltp", oltp],
    ["tx", tx]
  ] as const) {
    t.override(`${name}.query`, async (args) => ({
      rows: (await run(surface, "query", args)).rows
    }));
    t.override(`${name}.exec`, async (args) => ({
      rowCount: (await run(surface, "exec", args)).changed
    }));
  }
  const end = (how: "commit" | "rollback") => async (args: Args) => {
    const own = args.id === open ? connection : undefined;
    const sql = how === "commit" ? "COMMIT" : "ROLLBACK";
    await said(tx, async () => own?.end(sql), `${how} failed: `);
    return {};
  };
  t.override("tx.begin_oltp", async () => {
    const own = connected(tx);
    await said(tx, () => own.begin());
    open = randomUUID();
    return { id: open };
  });
  t.override("tx.commit", end("commit"));
  t.override("tx.rollback", end("rollback"));
  return async () => connection?.release();
}

export interface Host {
  /** What the handler is given. */
  ctx: unknown;
  /** Everything it asked the platform for, and how that went. */
  calls: TestContext["calls"];
  /** Who it wanted to reach outside this machine, and did not: a host, or an AI. */
  outside: ReadonlySet<string>;
  /** The run is over: do what it did not wait for, roll back what it left open, keep its files. */
  end(): Promise<void>;
}

/** How long a call may take that nobody waits for. */
const MOST_MS = 1_000;

/** Every call has its answer. The platform, too, carries out what a run asked for just before its end. */
async function settled(calls: TestContext["calls"]): Promise<void> {
  const until = performance.now() + MOST_MS;
  const isOpen = (one: HostCall) => !("result" in one) && one.message === undefined;
  do await new Promise(setImmediate);
  while (calls.some(isOpen) && performance.now() < until);
}

/** The host of one run of the function `name`. */
export function hostOf(options: HostOptions, log: (line: string) => void): Host {
  const { app, name, databases, files, places } = options;
  const outside = new Set<string>();
  const notFromHere = (surface: string, whom: string, what: string) => {
    outside.add(whom);
    return hostError(surface, `${what}, ${NOT_SENT}`);
  };
  const manifest = app.manifest as unknown as Args;
  const secrets = Object.keys(declaredSecrets(manifest, name));
  const t = createTestContext(manifest as ManifestLike, {
    function: name,
    databases,
    env: Object.fromEntries(secrets.map((key) => [key, secretFor(key)])),
    user: {
      ...LOCAL_PERSON,
      orgId: LOCAL_IDS.orgId,
      // The platform sends the older spelling too, and apps read it.
      org_id: LOCAL_IDS.orgId,
      appRole: "admin",
      orgRole: "owner"
    },
    llm: async () => {
      throw notFromHere(SURFACES.llm, "an AI", "no AI was asked");
    }
  });
  const { org, storage, fetch } = t.state;
  org.people.push(
    { id: LOCAL_PERSON.id, name: LOCAL_PERSON.name, role: "owner", kind: "member" },
    { ...COLLEAGUE, role: "member", kind: "member" }
  );
  org.places.push(...places.map(placeCalled));
  org.assignments.push(...places.map((place) => managerOf(place, COLLEAGUE)));
  for (const [key, file] of files) storage.set(key, file);
  fetch.on(/^/, (url: string) => {
    const host = URL.canParse(url) ? new URL(url).host : url;
    throw notFromHere(SURFACES.fetch, host, `${url} was not called`);
  });
  readTheWorld(t, options);
  keepWhatItAdds(t, options);
  const release = reachOwnTables(t, options);
  return {
    ctx: { ...(t.ctx as Args), log: (...said: unknown[]) => log(said.map(String).join(" ")) },
    calls: t.calls,
    outside,
    end: async () => {
      await settled(t.calls);
      for (const [key, file] of storage) files.set(key, file);
      await release();
    }
  };
}
