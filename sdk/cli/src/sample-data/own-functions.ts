/**
 * An app's own functions, run on this machine on made-up data: its own code,
 * bundled the way publish bundles it, with its own tables behind it.
 *
 * What a function saves is there for the next call. What it would send out of
 * this machine is told to whoever listens, and goes nowhere.
 */

import type { HostCall } from "@oxy-hq/sdk/testing";
import { type Answer, type AnswerSource, refusal } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import type { DataCall } from "../local-app/calls.js";
import type { Files } from "../local-app/files.js";
import { declaredFunctions, functionEntry } from "../publish/manifest.js";
import { rowsNow } from "./copies.js";
import { type Bundled, bundled, type Command } from "./own-functions-bundle.js";
import { databasesOf, type HostOptions, hostOf } from "./own-functions-host.js";
import { FunctionThrew, OwnFunction } from "./own-functions-run.js";
import { type FilledTable, ownTables } from "./own-tables.js";
import type { World } from "./world.js";

/** One run of a function, once it is over. */
export interface FunctionRun {
  /** The call it answered. */
  call: DataCall;
  status: number;
  /** Why there was no answer, or what failed that the function did not wait for. */
  thrown?: string;
  /** What it logged. */
  logs: string[];
  /** What the platform refused it, also when the function caught that. */
  refused: string[];
  /** Whether a row stood in its way that was saved here before, and not made up. */
  wasSavedBefore?: boolean;
  /** Who it wanted to reach outside this machine, and did not: a host, or "an AI". */
  outside: string[];
  /** What it would have sent, each in words that follow "would have …". */
  wouldHave: string[];
}

export interface OwnFunctions {
  /** Answers calls to the app's functions, and nothing else. */
  answer: AnswerSource;
  gaps(): string[];
  /** The functions that run here. */
  functions: string[];
  /** Its own tables, and how many rows each has. */
  tables: FilledTable[];
  /** What they stored. A file that a page adds is put here too. */
  files: Files;
  /** Be told of every run as it ends. */
  onRun(listener: (run: FunctionRun) => void): void;
  close(): Promise<void>;
}

/** These fail on this machine only: nothing leaves it. */
const FAILS_HERE = new Set(["fetch", "llm.complete"]);

/** The platform's limits on a call from a page (`api-functions/src/custom_apps_functions/mod.rs`). */
const LIMIT_SECONDS = 10;
const LONGEST_SECONDS = 300;

interface Declared {
  route?: boolean;
  mail?: unknown;
  timeoutSeconds?: number;
}

const declaredBy = (app: LocalApp, name: string): Declared | undefined =>
  (app.manifest.functions as Record<string, Declared> | undefined)?.[name];

/** The platform's own answer when a page may not call `name`. */
function notServed(app: LocalApp, name: string): Answer | undefined {
  const declared = declaredBy(app, name);
  if (!declared) {
    const where = "check the `functions` entry in oxy-app.json and re-publish";
    return refusal(404, `no function named '${name}' in the live build; ${where}`);
  }
  if (declared.route ?? !declared.mail) return undefined;
  return refusal(
    404,
    `function '${name}' exists but is not served over HTTP (\`route: false\`, or it declares ` +
      "`mail` without `route: true`) — it is only invocable as a schedule, Airway step or mail run"
  );
}

/** What the page reads: the body as JSON when it is, else as text. */
function bodyOf(body: string): unknown {
  try {
    return JSON.parse(body);
  } catch {
    return body;
  }
}

const requestOf = ({ method, body = "" }: DataCall) => ({
  method,
  headers: { "content-type": "application/json" },
  body: typeof body === "string" ? body : JSON.stringify(body)
});

/** Calls that only read, or whose work stays on this machine. Every other one reaches out of it. */
const STAYS_HERE =
  /^(oltp|org|query|storage|airhouse\.append|tx\.(?!publish))|\.(query|list|held|changes|detail|facts|liveParameters|latestRun)$/;
/** How much of what a call carries is told. */
const TOLD = 120;

/** What `calls` would have done outside this machine, without the `value` of a secret. */
const wouldHave = (calls: readonly HostCall[]): string[] =>
  calls
    .filter(({ op, outcome }) => outcome === "ok" && !STAYS_HERE.test(op))
    .map(({ op, args }) => {
      const told = JSON.stringify(args, (name, value) => (name === "value" ? undefined : value));
      return `called ctx.${op} (${told.length > TOLD ? `${told.slice(0, TOLD)}…` : told})`;
    });

async function runOnce(
  own: OwnFunction,
  call: DataCall,
  options: Omit<HostOptions, "name">
): Promise<{ answer: Answer; run: FunctionRun }> {
  const logs: string[] = [];
  const log = (line: string): void => void logs.push(line);
  const host = hostOf({ ...options, name: call.name }, log);
  let answer: Answer;
  let thrown: string | undefined;
  try {
    const { status, body, forgot } = await own.run(requestOf(call), host, log);
    answer = { status, json: bodyOf(body) };
    thrown = forgot;
  } catch (cause) {
    if (!(cause instanceof FunctionThrew)) throw cause;
    thrown = cause.message;
    answer = { status: 500, thrown };
  }
  const { status } = answer;
  const refused = host.calls.flatMap(({ op, outcome, message }) =>
    outcome === "refused" && message && !FAILS_HERE.has(op) ? [message] : []
  );
  const outside = [...host.outside];
  const sent = wouldHave(host.calls);
  return { answer, run: { call, status, thrown, logs, refused, outside, wouldHave: sent } };
}

function runnable(app: LocalApp, { bundles }: Bundled): Map<string, OwnFunction> {
  return new Map(
    [...bundles].map(([name, bundle]) => {
      const seconds = declaredBy(app, name)?.timeoutSeconds ?? LIMIT_SECONDS;
      const limitMs = Math.min(seconds, LONGEST_SECONDS) * 1_000;
      return [name, new OwnFunction({ bundle, dir: app.dir, limitMs })];
    })
  );
}

/** Bundle `app`'s functions and fill its tables out of `world`. The caller closes it. */
export async function ownFunctions(
  app: LocalApp,
  world: World,
  run?: Command
): Promise<OwnFunctions> {
  const names = declaredFunctions(app.manifest);
  const entries = names.map((name) => ({ name, entry: functionEntry(app.manifest, name) }));
  const code = await bundled(entries, app, run);
  // The code is read, and whoever presses Ctrl-C would leave the folder behind.
  code.close();
  const own = await ownTables(app, world);
  const functions = runnable(app, code);
  const files: Files = new Map();
  const options = {
    app,
    world,
    databases: databasesOf(app),
    store: own?.store,
    places: own?.places ?? [],
    files
  };
  let tell: (run: FunctionRun) => void = () => undefined;
  let isClosed = false;
  /** The data model's copies have what the app's own tables have now. */
  const copy = async (): Promise<void> => {
    if (own && !isClosed) await world.copy(() => rowsNow(own.store));
  };
  await copy();
  return {
    answer: async (call) => {
      if (call.kind !== "function") return undefined;
      const no = notServed(app, call.name);
      if (no) return no;
      const found = functions.get(call.name);
      if (!found) return refusal(500, `${call.name} does not bundle: ${code.failed}`);
      const { answer, run: ran } = await runOnce(found, call, options);
      await copy();
      const wasSavedBefore = ran.refused.some((one) => own?.isSavedBefore(one));
      tell({ ...ran, wasSavedBefore });
      return answer;
    },
    gaps: () => [
      ...(code.failed ? [`its functions do not run: ${code.failed} (publish needs it too)`] : []),
      ...(own?.gaps ?? [])
    ],
    functions: [...functions.keys()],
    tables: own?.tables ?? [],
    files,
    onRun: (listener) => {
      tell = listener;
    },
    close: async () => {
      isClosed = true;
      for (const one of functions.values()) one.cancel();
      await own?.store.close();
    }
  };
}
