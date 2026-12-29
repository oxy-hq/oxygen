/**
 * Run one step of an upgrade, its whole output in a log file.
 *
 * SAME ANSWER ON EVERY MACHINE, as far as the environment allows. The clock is
 * UTC: an app whose date tests only pass in one time zone fails on a laptop in
 * another, which reads as a broken upgrade. `CI=1` keeps vitest out of watch
 * mode and pnpm from asking questions.
 *
 * A STEP IS NOT SANDBOXED. It runs what the app's repository says, as the person
 * at the keyboard, and can read every file they can, the stored `oxyc` login
 * among them. Another `HOME` would not stop that: the real one is one system
 * call away. What `stepEnv` does is keep a login from being used by accident: a
 * step inherits no token, and an `oxyc` it starts is not signed in.
 */

import { type ChildProcess, spawn } from "node:child_process";
import { closeSync, mkdirSync, openSync, readFileSync, writeSync } from "node:fs";
import { devNull } from "node:os";
import { dirname } from "node:path";

export interface StepRun {
  ok: boolean;
  seconds: number;
  log: string;
  timedOut?: boolean;
}

const STEP_TIMEOUT_MS = 10 * 60_000;

/** One word of a shell command, whatever is in it. */
export const quote = (value: string): string => `'${value.replaceAll("'", "'\\''")}'`;

export interface RunOptions {
  /** `stepEnv()` unless the command is this tool's own. */
  env?: NodeJS.ProcessEnv;
  timeoutMs?: number;
}

const OXY = /^OXYC?_/;
const SECRET =
  /(?:TOKEN|SECRET|PASSWORD|CREDENTIALS?|(?:API|ACCESS|SECRET|PRIVATE)_?KEY(?:_ID)?)$/i;
/** `pnpm install` may need these for a private registry, and it is a step too. */
const REGISTRY = /^(?:npm|node_auth)_/i;

const isKept = (name: string): boolean =>
  !OXY.test(name) && (!SECRET.test(name) || REGISTRY.test(name));

/** The environment for what an app's repository says to run. */
export function stepEnv(env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  return {
    ...Object.fromEntries(Object.entries(env).filter(([name]) => isKept(name))),
    OXY_CREDENTIALS_PATH: devNull,
    TZ: "UTC",
    CI: "1",
    // Reinstalling over an existing node_modules asks first, and nobody is there.
    npm_config_confirm_modules_purge: "false"
  };
}

const running = new Set<ChildProcess>();

/** Steps lead their own process group, so ending one also ends what it started. */
function endGroup(child: ChildProcess): void {
  if (child.pid === undefined) return;
  try {
    process.kill(-child.pid, "SIGKILL");
  } catch {
    // Already gone.
  }
}

const ENDINGS = ["SIGINT", "SIGTERM", "SIGHUP"] as const;

/** An error in one place ends the command while the steps of the others still run. */
function endRunning(): void {
  for (const child of running) endGroup(child);
}

/** A signal does not reach another process group, so pass it on, then die of it as usual. */
function onEnding(signal: NodeJS.Signals): void {
  endRunning();
  unwatchEndings();
  process.kill(process.pid, signal);
}

function watchEndings(): void {
  process.on("exit", endRunning);
  for (const signal of ENDINGS) process.on(signal, onEnding);
}

function unwatchEndings(): void {
  process.removeListener("exit", endRunning);
  for (const signal of ENDINGS) process.removeListener(signal, onEnding);
}

export function runLogged(
  command: string,
  cwd: string,
  log: string,
  { env = stepEnv(), timeoutMs = STEP_TIMEOUT_MS }: RunOptions = {}
): Promise<StepRun> {
  mkdirSync(dirname(log), { recursive: true });
  const file = openSync(log, "w");
  writeSync(file, `$ ${command}\n# in ${cwd}\n`);
  const started = Date.now();
  return new Promise((resolve) => {
    if (running.size === 0) watchEndings();
    const child = spawn("sh", ["-c", command], {
      cwd,
      detached: true,
      env,
      stdio: ["ignore", file, file]
    });
    running.add(child);
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      endGroup(child);
    }, timeoutMs);
    let settled = false;
    const finish = (ok: boolean, note: string): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      // A server a test forgot would keep its port from the next run of that test.
      endGroup(child);
      running.delete(child);
      if (running.size === 0) unwatchEndings();
      const seconds = Math.round((Date.now() - started) / 1000);
      writeSync(file, `\n# ${note} after ${seconds}s\n`);
      closeSync(file);
      resolve({ ok, seconds, log, ...(timedOut && { timedOut }) });
    };
    child.on("error", (cause) => finish(false, `did not start: ${cause.message}`));
    child.on("close", (code, signal) =>
      finish(code === 0, timedOut ? "timed out" : `exit ${code ?? signal}`)
    );
  });
}

/** Does some work once it is its turn. */
export type Turn = <T>(work: () => Promise<T>) => Promise<T>;

/**
 * At most `jobs` pieces of work at once, across every repository. One limit
 * for the whole run: a limit per repository and another per app would multiply,
 * and thirty test suites at once fail on timeouts that have nothing to do with
 * the upgrade.
 */
export function turns(jobs: number): Turn {
  let free = jobs;
  const waiting: Array<() => void> = [];
  return async (work) => {
    if (free > 0) free--;
    else await new Promise<void>((go) => waiting.push(go));
    try {
      return await work();
    } finally {
      const next = waiting.shift();
      if (next) next();
      else free++;
    }
  };
}

/** Runs a command into a log, waiting its turn. */
export type Run = (
  command: string,
  cwd: string,
  log: string,
  options?: RunOptions
) => Promise<StepRun>;

export const runIn =
  (turn: Turn): Run =>
  (command, cwd, log, options) =>
    turn(() => runLogged(command, cwd, log, options));

const ESCAPES = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, "g");
const TELLING = /\berror\b|\bFAIL\b|✗|×|Error:|\bERR_[A-Z]/i;

/** How many lines of a log the report quotes. */
const QUOTED = 3;
const cut = (line: string): string => line.slice(0, 200);

const linesOf = (log: string): string[] =>
  readFileSync(log, "utf8")
    .replace(ESCAPES, "")
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("$ ") && !line.startsWith("# "));

/** The first lines of a log that say what went wrong, for the report. */
export function tellingLines({ log, seconds, timedOut }: StepRun): string[] {
  const lines = linesOf(log);
  const telling = lines.filter((line) => TELLING.test(line));
  const quoted = telling.length > 0 ? telling.slice(0, QUOTED) : lines.slice(-QUOTED);
  return [...(timedOut ? [`timed out after ${seconds}s`] : []), ...quoted.map(cut)];
}

/** What differs between two runs that failed the same way: how long it took, and the SDK in a path. */
const VARIES = /\b\d+(?:\.\d+)?\s?m?s\b|@oxy-hq\+sdk@[^/\s]+/g;

/**
 * The first telling lines of a failed step that the other run of it does not
 * have. `folders` are where the two ran: an error names its file, with the path.
 */
export function newErrors(run: StepRun, other: StepRun, folders: string[]): string[] {
  const keyOf = (line: string): string =>
    folders.reduce((text, folder) => text.replaceAll(folder, ""), line).replace(VARIES, "");
  const known = new Set(linesOf(other.log).map(keyOf));
  const fresh = linesOf(run.log).filter((line) => TELLING.test(line) && !known.has(keyOf(line)));
  return fresh.slice(0, QUOTED).map(cut);
}
