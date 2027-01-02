/**
 * `oxyc pipeline tables`, driven with `globalThis.fetch` stubbed
 * (`testing/stub-fetch.ts`). The other verbs are in `pipeline.test.ts`.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Context } from "../context/resolve.js";
import { stubFetch } from "../testing/stub-fetch.js";
import { CliError, ExitCode } from "../util/errors.js";
import {
  type PipelineTableRead,
  type PipelineTables,
  renderTables,
  renderTablesMarkdown,
  runPipelineTables,
  STAFF_ONLY_HINT,
  tablesQuery
} from "./pipeline.js";

const TARGET = "https://oxy.test";
const APP_ID = "a1a1a1a1-2222-3333-4444-555555555555";
const PROD = `/api/customer-apps/${APP_ID}/environments/production/pipelines`;

function fakeContext(bearer = "tok"): Context {
  return {
    cwd: "/tmp",
    flags: { env: "production", apiKeyEnv: "OXY_API_KEY" },
    target: () => TARGET,
    env: () => ({ target: TARGET, orgSlug: undefined }) as ReturnType<Context["env"]>,
    bearer: async () => bearer,
    maybeBearer: async () => bearer,
    storedBearer: () => bearer,
    async credential() {
      return { token: bearer, source: "env" };
    },
    serviceAccount: () => undefined,
    apiKey: () => undefined,
    customer: () => undefined,
    repoDir: () => undefined,
    placeholders: () => ({}),
    withEnv: () => fakeContext(bearer)
  };
}

let stdout: string[];

beforeEach(() => {
  stdout = [];
  vi.spyOn(process.stdout, "write").mockImplementation((chunk) => {
    stdout.push(String(chunk));
    return true;
  });
  vi.spyOn(process.stderr, "write").mockImplementation(() => true);
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const printed = () => stdout.join("");
const caught = async (run: Promise<unknown>): Promise<CliError> => {
  const e = await run.then(
    () => undefined,
    (caughtError: unknown) => caughtError
  );
  expect(e).toBeInstanceOf(CliError);
  return e as CliError;
};

const ACME_APPS = {
  "GET /api/customer-apps?limit=100&offset=0": () => ({
    status: 200,
    body: { items: [{ id: APP_ID, slug: "helpdesk", org_slug: "acme" }], next_offset: null }
  })
};
const SANDBOX = `/api/customer-apps/${APP_ID}/environments/dev-trial/pipelines`;

const TICKETS: PipelineTableRead = {
  schema: "app_helpdesk__dev_trial",
  table: "tickets",
  kind: "root",
  key: ["id"],
  missing: false,
  rows: 6,
  distinctKeys: 5,
  duplicateKeys: 1,
  duplicates: [{ key: ["T-2"], rows: 2 }],
  duplicatesTruncated: false,
  keys: {
    offset: 0,
    limit: 2,
    values: [["T-1"], ["T-2"]],
    truncated: true
  }
};

const TABLES: PipelineTables = {
  pipeline: "support",
  environment: "dev-trial",
  schema: "app_helpdesk__dev_trial",
  resources: [
    { name: "tickets", disposition: "merge", tables: [TICKETS] },
    {
      name: "messages",
      disposition: "replacing",
      tables: [
        {
          schema: "app_helpdesk__dev_trial",
          table: "messages",
          kind: "root",
          key: ["channel", "ts"],
          missing: false,
          rows: 3,
          distinctKeys: 3,
          duplicateKeys: 0,
          duplicates: [],
          duplicatesTruncated: false,
          keys: null
        },
        {
          schema: "app_helpdesk__dev_trial_raw",
          table: "messages",
          kind: "raw_buffer",
          key: [],
          missing: false,
          rows: 7,
          distinctKeys: null,
          duplicateKeys: null,
          duplicates: [],
          duplicatesTruncated: false,
          keys: null
        }
      ]
    },
    { name: "agents", disposition: "replace", tables: [] }
  ]
};

/** `TABLES` with its tickets table replaced by `table`, and nothing else. */
const ticketsOnly = (table: PipelineTableRead): PipelineTables => ({
  ...TABLES,
  resources: [{ name: "tickets", disposition: "merge", tables: [table] }]
});

describe("oxyc pipeline tables", () => {
  it("asks only for what was named, and renders counts, duplicates and the key page", async () => {
    stubFetch(TARGET, {
      ...ACME_APPS,
      [`GET ${SANDBOX}/support/tables?resources=tickets%2Cmessages&keys=true&limit=2`]: () => ({
        status: 200,
        body: TABLES
      })
    });
    await runPipelineTables(fakeContext(), "acme/helpdesk", "support", {
      appEnv: "dev-trial",
      json: false,
      resources: ["tickets", "messages"],
      keys: true,
      limit: "2"
    });
    expect(printed()).toBe(
      [
        "support in dev-trial (app_helpdesk__dev_trial)",
        "  tickets (merge)",
        "    app_helpdesk__dev_trial.tickets  root, key (id): 6 rows, 5 distinct keys, 1 duplicated",
        "      duplicate (T-2): 2 rows",
        "      keys from 0: 2, more at --offset 2",
        "        T-1",
        "        T-2",
        "  messages (replacing)",
        "    app_helpdesk__dev_trial.messages  root, key (channel, ts): 3 rows, 3 distinct keys, 0 duplicated",
        "    app_helpdesk__dev_trial_raw.messages  raw buffer: 7 rows (every version of a key until the fold; not duplicates)",
        "  agents (replace)",
        "    no tables yet",
        ""
      ].join("\n")
    );
  });

  it("prints the server's answer with --json", async () => {
    stubFetch(TARGET, {
      ...ACME_APPS,
      [`GET ${PROD}/support/tables`]: () => ({ status: 200, body: TABLES })
    });
    await runPipelineTables(fakeContext(), "acme/helpdesk", "support", {
      json: true,
      resources: []
    });
    expect(JSON.parse(printed())).toEqual(TABLES);
  });

  it("renders markdown with --md: a summary, the duplicates and the key page", () => {
    const md = renderTablesMarkdown(TABLES);
    expect(md).toContain("## support in dev-trial (`app_helpdesk__dev_trial`)");
    expect(md).toContain(
      "| tickets | merge | app_helpdesk__dev_trial.tickets | root | id | 6 | 5 | 1 | no |"
    );
    expect(md).toContain(
      "| messages | replacing | app_helpdesk__dev_trial_raw.messages | raw_buffer |  | 7 | — | — | no |"
    );
    expect(md).toContain("No tables yet: agents.");
    expect(md).toContain(
      "### Duplicated keys: `app_helpdesk__dev_trial.tickets`\n\n| id | rows |\n| --- | --- |\n| T-2 | 2 |"
    );
    expect(md).toContain(
      "### Keys: `app_helpdesk__dev_trial.tickets` from 0, 2 shown, more at --offset 2"
    );
  });

  it("escapes a pipe in a key value in markdown and shows NULL", () => {
    const one = ticketsOnly({
      ...TICKETS,
      keys: { offset: 0, limit: 10, values: [["a|b"], [null]], truncated: false }
    });
    const md = renderTablesMarkdown(one);
    expect(md).toContain("| a\\|b |");
    expect(md).toContain("| NULL |");
    expect(renderTables(one)).toContain("        NULL");
  });

  it("marks a table Airhouse does not have", () => {
    const missing = ticketsOnly({ ...TICKETS, missing: true, keys: null, duplicates: [] });
    expect(renderTables(missing)).toContain(
      "app_helpdesk__dev_trial.tickets  root: missing (the state names it; Airhouse has no such table)"
    );
  });

  it("refuses bad flags before any request (exit 2)", () => {
    const flags = { json: false, resources: [] as string[] };
    for (const bad of [
      { ...flags, keys: true, limit: "0" },
      { ...flags, keys: true, limit: "10001" },
      { ...flags, keys: true, offset: "-1" },
      { ...flags, keys: true, limit: "ten" },
      { ...flags, limit: "5" },
      { ...flags, json: true, md: true }
    ]) {
      expect(() => tablesQuery(bad), JSON.stringify(bad)).toThrow(CliError);
      try {
        tablesQuery(bad);
      } catch (e) {
        expect((e as CliError).code).toBe(ExitCode.USAGE);
      }
    }
    expect(tablesQuery({ ...flags, keys: true, offset: "10000", limit: "10000" })).toBe(
      "?keys=true&offset=10000&limit=10000"
    );
    expect(tablesQuery(flags)).toBe("");
  });

  it("names the staff cause on a bare 403 from the route (exit 4)", async () => {
    stubFetch(TARGET, {
      ...ACME_APPS,
      [`GET ${PROD}/support/tables`]: () => ({ status: 403, text: "" })
    });
    const e = await caught(
      runPipelineTables(fakeContext(), "acme/helpdesk", "support", { json: false, resources: [] })
    );
    expect(e.code).toBe(ExitCode.AUTH);
    expect(e.hint).toBe(STAFF_ONLY_HINT);
  });

  it("refuses a bad pipeline name before any request", async () => {
    const e = await caught(
      runPipelineTables(fakeContext(), "acme/helpdesk", "Bad Name", { json: false, resources: [] })
    );
    expect(e.code).toBe(ExitCode.USAGE);
  });
});
