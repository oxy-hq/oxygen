/**
 * The person's own Claude Code, asked one thing with nothing else at hand.
 *
 * It answers from the words and pictures it is given and, when there is a
 * screen, from that screen: no file, no command, no memory, no instructions and
 * no server of the person's. {@link argsFor} asks for that, and the list of
 * tools Claude Code reports when it starts is held against it, so a version
 * that hands out more ends the run instead of widening it.
 *
 * It signs in the way the person does. Nothing here reads, keeps or prints how.
 */

import { type ChildProcessWithoutNullStreams, spawn, spawnSync } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { CliError, ExitCode, type ExitCodeValue } from "../util/errors.js";
import { ensureDir, oxycCacheDir } from "../util/paths.js";

export type Part = { type: "text"; text: string } | { type: "image"; png: Buffer };

/** The one server it may use. */
export interface ScreenAddress {
  url: string;
  /** The names of its tools: these and no others. */
  tools: string[];
}

export interface Ask {
  /** Who it is, for as long as it works. */
  system: string;
  given: Part[];
  /** What its answer must look like, as a JSON schema. */
  schema: object;
  screen?: ScreenAddress;
  /** The person's own setting when absent. */
  model?: string;
  /** After this long it is stopped, and there is no answer. */
  limitMs: number;
}

export interface Told<T> {
  answer: T;
  model: string;
  seconds: number;
  /** What it would cost at list price. A seat is not billed by the run. */
  usd: number;
}

/** The oldest version that waits for the screen before its first turn. */
const OLDEST = "2.1.221";

const SERVER = "screen";

/** Claude Code's own name for a tool of the screen. */
const toolName = (tool: string): string => `mcp__${SERVER}__${tool}`;

/** How it gives its answer, and how it may end a conversation. Neither reaches anything. */
const ITS_OWN = ["StructuredOutput", "EndConversation"];

/** Over the person's own settings: their model and sign-in stay, what would change its words does not. */
const SETTINGS = { disableAllHooks: true, outputStyle: "default", language: "english" };

/**
 * `--safe-mode` would say most of this in one word, but it leaves out the
 * servers of `--mcp-config` as well, and the screen is one.
 */
export function argsFor({ system, schema, screen, model }: Ask): string[] {
  const servers = screen ? { [SERVER]: { type: "http", url: screen.url } } : {};
  return [
    ...["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"],
    ...["--no-session-persistence", "--disable-slash-commands"],
    ...["--setting-sources", "user", "--settings", JSON.stringify(SETTINGS)],
    ...["--strict-mcp-config", "--mcp-config", JSON.stringify({ mcpServers: servers })],
    ...["--tools", "", "--permission-mode", "dontAsk"],
    ...(screen ? ["--allowedTools", ...screen.tools.map(toolName)] : []),
    ...["--system-prompt", system, "--json-schema", JSON.stringify(schema)],
    ...(model ? ["--model", model] : [])
  ];
}

/** What a Claude session tells the programs it starts. This one is no part of that session. */
const A_SESSION =
  /^(?:CLAUDECODE|CLAUDE_(?:PID|EFFORT)|CLAUDE_CODE_(?:SESSION|CHILD|BRIDGE|MESSAGING|ENTRYPOINT)\w*)$/;

/** The person's environment without a sign-in to Oxygen, and without their notes to Claude. */
export function envFor(env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  const kept = Object.entries(env).filter(
    ([name]) => !A_SESSION.test(name) && !/^OXYC?_/.test(name)
  );
  // The screen is on this machine, where no proxy reaches it. A `*` counts only when it is alone.
  const direct = [env.NO_PROXY, env.no_proxy].filter(Boolean);
  const past = direct.includes("*") ? "*" : [...new Set(direct), "127.0.0.1"].join();
  return {
    ...Object.fromEntries(kept),
    NO_PROXY: past,
    no_proxy: past,
    CLAUDE_CODE_DISABLE_CLAUDE_MDS: "1",
    CLAUDE_CODE_DISABLE_AUTO_MEMORY: "1",
    ENABLE_TOOL_SEARCH: "false"
  };
}

const unusable = (
  message: string,
  remedy: string,
  code: ExitCodeValue = ExitCode.FAILURE
): CliError => new CliError(message, { code, remedy });

export const isTooOld = (printed: string): boolean => {
  const version = /\d+\.\d+\.\d+/.exec(printed)?.[0] ?? OLDEST;
  return version.localeCompare(OLDEST, "en", { numeric: true }) < 0;
};

/** Throws, with what to do, unless Claude Code is here, new enough and signed in. */
export function requireClaude(): void {
  const { status, stdout } = spawnSync("claude", ["--version"], { encoding: "utf8" });
  if (status !== 0) {
    const getIt = "get Claude Code from https://claude.com/claude-code, then run `claude` once";
    throw unusable("this needs Claude Code, and there is no `claude` here", getIt);
  }
  if (isTooOld(stdout)) {
    const old = `this needs Claude Code ${OLDEST} or newer; this is ${stdout.trim()}`;
    throw unusable(old, "claude update");
  }
  // Only whether: what it prints names the person.
  const signedIn = spawnSync("claude", ["auth", "status"], { stdio: "ignore", env: envFor() });
  if (signedIn.status !== 0) {
    throw unusable("Claude Code is not signed in", "claude auth login", ExitCode.AUTH);
  }
}

interface Said {
  type?: string;
  subtype?: string;
  tools?: string[];
  mcp_servers?: Array<{ name: string; status: string }>;
  model?: string;
  is_error?: boolean;
  result?: string;
  structured_output?: unknown;
  total_cost_usd?: number;
  duration_ms?: number;
}

/** Why a session that just started must not go on; `undefined` when it has the screen and nothing else. */
export function wrongStart(said: Said, screen?: ScreenAddress): string | undefined {
  const given = new Set([...ITS_OWN, ...(screen?.tools ?? []).map(toolName)]);
  const extra = (said.tools ?? []).filter((tool) => !given.has(tool));
  if (extra.length > 0) return `Claude Code handed it more than the screen: ${extra.join(", ")}`;
  const status = said.mcp_servers?.find(({ name }) => name === SERVER)?.status;
  if (screen && status !== "connected") return `Claude Code could not reach the screen (${status})`;
  return undefined;
}

/** There is no answer: why, in Claude's own words where it gave any, and what it cost all the same. */
export class NoAnswer extends CliError {
  constructor(
    message: string,
    readonly usd = 0
  ) {
    super(message, { code: ExitCode.FAILURE });
  }
}

/** Why there is no answer. A plan that is used up, for one, only Claude itself can tell of. */
function whyNone(end: Said | undefined, complaint: string, isStopped: boolean): string {
  // Only the last word of a session names its price.
  if (isStopped) return "it took too long and was stopped; what it cost is not known";
  const why = end?.result?.trim() || complaint.trim() || end?.subtype || "it did not say why";
  return `Claude gave no answer: ${why.split("\n")[0]?.slice(0, 300)}`;
}

const asContent = (part: Part): object =>
  part.type === "text"
    ? part
    : {
        type: "image",
        source: { type: "base64", media_type: "image/png", data: part.png.toString("base64") }
      };

/** What a session said at its end, with the model it began with; `undefined` when it ended without a word. */
async function endOf(
  child: ChildProcessWithoutNullStreams,
  screen?: ScreenAddress
): Promise<Said | undefined> {
  let model: string | undefined;
  for await (const line of createInterface({ input: child.stdout })) {
    const said = (line.startsWith("{") ? JSON.parse(line) : {}) as Said;
    if (said.type === "result") return { ...said, model };
    if (said.subtype !== "init") continue;
    const wrong = wrongStart(said, screen);
    if (wrong) throw new NoAnswer(wrong);
    model = said.model;
  }
  return undefined;
}

/** Ask, and wait for the answer. Throws when there is none. */
export async function askClaude<T>(ask: Ask): Promise<Told<T>> {
  // Always the same empty folder: there is nothing in it to be read.
  const cwd = ensureDir(join(oxycCacheDir(), "first-user", "nowhere"));
  const child = spawn("claude", argsFor(ask), { cwd, env: envFor(), timeout: ask.limitMs });
  // However this process ends, it does not go on alone.
  const stop = (): boolean => child.kill();
  process.once("exit", stop);
  let complaint = "";
  child.stderr.on("data", (chunk) => {
    complaint = `${complaint}${chunk}`.slice(-2_000);
  });
  child.on("error", ({ message }) => {
    complaint = message;
  });
  // A session that is already gone cannot be written to; its end says how it went.
  child.stdin.on("error", () => undefined);
  const message = { role: "user", content: ask.given.map(asContent) };
  child.stdin.end(`${JSON.stringify({ type: "user", message })}\n`);
  try {
    const end = await endOf(child, ask.screen);
    if (end?.structured_output === undefined || end.is_error) {
      throw new NoAnswer(whyNone(end, complaint, child.killed), end?.total_cost_usd);
    }
    return {
      answer: end.structured_output as T,
      model: end.model ?? "",
      seconds: Math.round((end.duration_ms ?? 0) / 1000),
      usd: end.total_cost_usd ?? 0
    };
  } finally {
    process.off("exit", stop);
    stop();
  }
}
