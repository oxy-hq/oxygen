/**
 * Whether a run may stop and ask, and the one confirmation prompt every verb uses.
 *
 * AN AGENT MUST NEVER BE LEFT AT A PROMPT. A coding agent drives `oxyc` in a
 * loop; a question it cannot answer either hangs the loop (a harness that runs
 * commands in a pseudo-terminal, where stdin IS a TTY) or costs a round trip
 * (exit 8, re-run with `--yes`). So there are two answers, and neither waits:
 *
 * - ASSUME YES: `--yes` / `-y` on any command, or `OXYC_YES=1` for the whole
 *   session, so an agent says it once and every later confirmation passes.
 * - NEVER PROMPT: off a terminal, on a CI runner, under a recognised agent
 *   harness (`OXY_AGENT`, `CLAUDECODE`), or with `OXYC_NO_PROMPT=1`, an
 *   unconfirmed action refuses at once (exit 8) and says how to confirm it,
 *   rather than proceeding or waiting on a prompt nobody will answer.
 *
 * Never assumes yes on its own: the plan is still printed, and the yes still has
 * to be given by whoever runs it.
 *
 * `oxyc mcp` is the exception to `OXYC_YES`. Its destructive tools take an
 * explicit per-call `confirm=true`, and a variable set for the server process
 * must not answer for every call it will ever serve.
 */

import { createInterface } from "node:readline/promises";

import { agentLabel, isMcpSession } from "../api/user-agent.js";
import { CliError, ExitCode } from "../util/errors.js";

/** Set for the whole session: every confirmation passes, as `--yes` would. */
export const YES_ENV = "OXYC_YES";
/** Set for the whole session: never prompt, refuse an unconfirmed action instead. */
export const NO_PROMPT_ENV = "OXYC_NO_PROMPT";

function truthy(value: string | undefined): boolean {
  const v = value?.trim().toLowerCase();
  return Boolean(v) && v !== "0" && v !== "false" && v !== "no";
}

/**
 * `--yes` was given to this invocation. Held here, NOT written to
 * `process.env`: a child process (`oxyc launch`'s agent session, a publish
 * build step) must not inherit one command's yes as a session-wide `OXYC_YES`.
 */
let givenYes = false;

/** Record that this invocation's `--yes` was given; `main.ts`'s hook calls it. */
export function setAssumeYes(on = true): void {
  givenYes = on;
}

/**
 * Confirmations are already given: by this invocation's `--yes`, or by
 * `OXYC_YES` set on purpose. The variable never counts inside `oxyc mcp`.
 */
export function assumeYes(env: NodeJS.ProcessEnv = process.env): boolean {
  return givenYes || (!isMcpSession() && truthy(env[YES_ENV]));
}

/**
 * Why this run must not stop and ask, or `undefined` when a person can answer.
 * The reason is printed, so an agent learns which of its settings decided it.
 */
export function noPromptReason(
  env: NodeJS.ProcessEnv = process.env,
  stdinIsTty: boolean = Boolean(process.stdin.isTTY)
): string | undefined {
  if (!stdinIsTty) return "stdin is not a terminal";
  if (truthy(env[NO_PROMPT_ENV])) return `${NO_PROMPT_ENV} is set`;
  const agent = agentLabel(env);
  if (agent) return `an agent (${agent}) is driving oxyc`;
  if (truthy(env.CI)) return "this is a CI run";
  return undefined;
}

/**
 * Ask before an action, unless it is already confirmed. Throws `REFUSED` (exit
 * 8) when it is declined, and at once when nobody can be asked.
 */
export async function confirm(
  question: string,
  refusal: { verb: string; why: string; declined: string }
): Promise<void> {
  if (assumeYes()) return;
  const cannotAsk = noPromptReason();
  if (cannotAsk !== undefined) {
    throw new CliError(`${refusal.verb} needs --yes: ${cannotAsk}, so oxyc will not prompt`, {
      code: ExitCode.REFUSED,
      detail: refusal.why,
      remedy: `re-run with --yes (or -y) once the plan above is what you want, or set ${YES_ENV}=1 to confirm every command in this session`
    });
  }
  const prompt = createInterface({ input: process.stdin, output: process.stderr });
  let answer: string;
  try {
    answer = (await prompt.question(`${question} [y/N] `)).trim().toLowerCase();
  } finally {
    prompt.close();
  }
  if (answer === "y" || answer === "yes") return;
  throw new CliError(refusal.declined, { code: ExitCode.REFUSED });
}
