/**
 * One of an app's functions, run the way the platform runs it: its module from
 * the top, then the default export with the request, for as long as the manifest
 * gives it. What goes wrong is said in the platform's words
 * (`custom-apps/isolate/src/run_outcome.rs`), with the line of the app's own
 * source it happened on.
 *
 * Every run has a new world, with what the platform's isolate has in it
 * (`custom-apps/isolate/src/runtime/bootstrap.js`) and nothing else. There is no
 * `fetch`, `process`, `Buffer` or timer: a handler that reaches for one gets the
 * `ReferenceError` it would get when published, and nothing it does leaves this
 * machine by accident.
 *
 * One thing the platform does is not done here: a handler that computes for ever
 * without waiting for anything is not stopped. It runs in this process, which
 * then does nothing else.
 */

import { AsyncLocalStorage } from "node:async_hooks";
import { SourceMap } from "node:module";
import { relative, resolve } from "node:path";
import vm from "node:vm";
import { isolateAtob, isolateBtoa } from "@oxy-hq/sdk/testing";
import type { Host } from "./own-functions-host.js";

/** What a handler is called with. The platform hands the body over as text. */
export interface HandlerRequest {
  method: string;
  headers: Record<string, string>;
  body: string;
}

export interface HandlerAnswer {
  status: number;
  body: string;
  /** What failed that it did not wait for, in the words of a run that gave no answer. */
  forgot?: string;
}

export interface Bundle {
  /** The JavaScript esbuild wrote, with its source map at the end. */
  code: string;
  /** The folder it was written to: the map names its sources from there. */
  folder: string;
}

export interface FunctionOptions {
  bundle: Bundle;
  /** The app's folder, to name a source file as its author knows it. */
  dir: string;
  limitMs: number;
}

/** The run gave no answer. The message is what the platform sends the page. */
export class FunctionThrew extends Error {}

/** What the platform calls the file of every function. */
const FILE = "oxy:function";

interface ResponseInit {
  status?: number;
  headers?: object;
}

class Response {
  readonly body: unknown;
  readonly status: number;
  readonly headers: object;
  constructor(body?: unknown, init?: ResponseInit) {
    this.body = body ?? "";
    this.status = init?.status || 200;
    this.headers = init?.headers || {};
  }
  static json(value: unknown, init?: ResponseInit) {
    const headers = { "content-type": "application/json", ...init?.headers };
    return new Response(JSON.stringify(value), { status: init?.status, headers });
  }
}

function shown(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value ?? null);
  } catch {
    return String(value);
  }
}

/** What of the console speaks; the platform's is silent about the rest. */
const SPEAKS = /^(log|info|debug|warn|error|trace|dir)$/;

function newWorld(log: (line: string) => void): vm.Context {
  const say = (...args: unknown[]) => log(args.map(shown).join(" "));
  const context = vm.createContext({
    // This process's clock, which `oxyc demo --today` may have moved.
    Date,
    Error,
    Response,
    atob: isolateAtob,
    btoa: isolateBtoa,
    console: Object.fromEntries(
      Object.keys(console).map((name) => [name, SPEAKS.test(name) ? say : () => undefined])
    )
  });
  // `cause instanceof Error` holds for what the handler throws and for what comes from outside.
  const theirs: object = vm.runInContext("Object.getPrototypeOf(TypeError.prototype)", context);
  Object.setPrototypeOf(theirs, Error.prototype);
  return context;
}

/** A module as one async function, line for line: a world takes scripts, not modules. */
function scriptOf(code: string): vm.Script {
  const at = code.lastIndexOf("\nexport {");
  const names = at < 0 ? "" : code.slice(at, code.indexOf("}", at));
  const handler = /([\w$]+) as default\b/.exec(names)?.[1];
  const body = at < 0 ? code : code.slice(0, at);
  const whole = `(async function () { "use strict";\n${body}\nreturn ${handler};\n})()`;
  // The function's own first line is line 1, as its source map has it.
  return new vm.Script(whole, { filename: FILE, lineOffset: -1 });
}

const textOf = (cause: unknown): string => {
  const { name, message } = (cause ?? {}) as Partial<Error>;
  return message === undefined ? String(cause) : `${name ?? "Error"}: ${message}`;
};

type End = (cause: unknown) => void;

/** How a call ends that fails on this machine only. */
export const NOT_SENT = "because nothing leaves this machine";

/** How to end the run something happens in, and of every run that is on. */
const runs = new AsyncLocalStorage<End>();
const on = new Set<End>();

/** Whether an error says here which script it was made in. */
const NAMES_SCRIPT = String(
  new vm.Script("new Error().stack", { filename: FILE }).runInThisContext()
).includes(FILE);

/** Whether a handler can have made it: in its own code, by a call to the host, or as no error at all. */
function canBeHandlers(cause: unknown): boolean {
  const { name, stack } = (cause ?? {}) as Partial<Error>;
  return !NAMES_SCRIPT || !stack || name === "HostError" || stack.includes(FILE);
}

/** {@link endsRun} where nothing says in which run it was made: of several that are on, none is blamed. */
export function endsTheOnlyRun(cause: unknown): boolean {
  if (!canBeHandlers(cause)) return false;
  const [end, ...others] = on;
  if (others.length === 0) end?.(cause);
  return end !== undefined;
}

/**
 * A promise that nobody waited for has failed. If a handler made it, the
 * platform ends the run with it, and drops it when the run is over. This
 * process's own are not ours to swallow: says whether it was a handler's.
 */
export function endsRun(cause: unknown): boolean {
  // Bun forgets by then what `runs` holds.
  if (process.versions.bun) return endsTheOnlyRun(cause);
  const end = runs.getStore();
  end?.(cause);
  return end !== undefined;
}

export class OwnFunction {
  readonly #running = new Set<End>();
  #script?: vm.Script;
  #map?: SourceMap;

  constructor(readonly options: FunctionOptions) {}

  /** Call it. Rejects with {@link FunctionThrew} when there is no answer. */
  async run(
    request: HandlerRequest,
    host: Pick<Host, "ctx" | "end">,
    log: (line: string) => void
  ): Promise<HandlerAnswer> {
    let end: End = () => undefined;
    const ended = new Promise<never>((_, reject) => {
      end = reject;
    });
    let forgot: string | undefined;
    const hear: End = (cause) => {
      if (textOf(cause).endsWith(NOT_SENT)) return;
      forgot ??= this.#threw(cause);
      end(cause);
    };
    const late = new FunctionThrew("function execution timed out");
    const timer = setTimeout(() => end(late), this.options.limitMs);
    this.#running.add(end);
    on.add(hear);
    try {
      const work = runs.run(hear, () => this.#answer(request, host.ctx, log));
      const answer = await Promise.race([ended, work]).finally(() => host.end());
      return { ...answer, forgot };
    } catch (cause) {
      throw cause instanceof FunctionThrew ? cause : new FunctionThrew(this.#threw(cause));
    } finally {
      clearTimeout(timer);
      this.#running.delete(end);
      on.delete(hear);
    }
  }

  /** Nobody waits for its answers any more. */
  cancel(): void {
    for (const end of this.#running) end(new FunctionThrew("function was cancelled"));
  }

  async #answer(
    request: HandlerRequest,
    ctx: unknown,
    log: (line: string) => void
  ): Promise<HandlerAnswer> {
    this.#script ??= scriptOf(this.options.bundle.code);
    const handler: unknown = await this.#script.runInContext(newWorld(log));
    if (typeof handler !== "function") throw new Error("function module has no default export");
    const answer = (await handler(request, ctx)) as Partial<HandlerAnswer> | undefined;
    const body = answer?.body;
    return { status: answer?.status || 200, body: body === undefined ? "" : String(body) };
  }

  #threw(cause: unknown): string {
    const { stack } = (cause ?? {}) as Partial<Error>;
    const lines = [`function threw: ${textOf(cause)}`, ...this.#places(stack ?? "")];
    return lines.join("\n    at ");
  }

  /** The lines of the app's own source a stack goes through, the closest first. */
  #places(stack: string): string[] {
    const { bundle, dir } = this.options;
    const [, inline] =
      /\/\/# sourceMappingURL=data:application\/json;base64,(\S+)\s*$/.exec(bundle.code) ?? [];
    if (!inline) return [];
    this.#map ??= new SourceMap(JSON.parse(Buffer.from(inline, "base64").toString("utf8")));
    const places = [...stack.matchAll(/oxy:function:(\d+):(\d+)/g)].flatMap(([, line, column]) => {
      const from = this.#map?.findEntry(Number(line) - 1, Number(column) - 1);
      if (!from || !("originalSource" in from)) return [];
      const file = relative(dir, resolve(bundle.folder, from.originalSource));
      return file.includes("node_modules") ? [] : [`${file}:${from.originalLine + 1}`];
    });
    return [...new Set(places)];
  }
}
