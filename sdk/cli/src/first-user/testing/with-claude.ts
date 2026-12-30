/** Puts the stand-in for Claude Code (`fake-claude.mjs`) where the real one is looked for. */

import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, vi } from "vitest";
import type { Given } from "../moves.js";
import type { Account, SaidPoint } from "../prompts.js";
import type { Verdict } from "../second-look.js";

interface Part<T> {
  answer?: T;
  /** The moves it makes on the screen: a name and what is given with it. */
  moves?: Array<[name: string, given?: Given]>;
  /** Tools it is handed besides the allowed ones. */
  tools?: string[];
  /** It starts, and never answers. */
  never?: boolean;
}

export interface Plan {
  user?: Part<Account>;
  /** Another first user for a phone; the same one when absent. */
  onPhone?: Part<Account>;
  checker?: Part<{ verdicts: Verdict[] }>;
}

/**
 * What it was started with (its arguments, what was in its folder, the reports there were by then,
 * what its environment turns off), and what its moves were answered with.
 */
interface Heard extends Record<"args" | "files" | "reports" | "off", string[]> {
  content: Array<{ type: string; text?: string }>;
  answers: string[][];
}

const FAKE = fileURLToPath(new URL("./fake-claude.mjs", import.meta.url));

afterEach(() => {
  vi.unstubAllEnvs();
});

/** Until the test is over, `claude` is the stand-in. What it returns tells what it heard so far. */
export function withClaude(
  plan: Plan,
  { version = "2.1.300", signedIn = true } = {}
): () => Heard[] {
  const dir = mkdtempSync(join(tmpdir(), "with-claude-"));
  const file = join(dir, "plan.json");
  writeFileSync(file, JSON.stringify(plan));
  // The two questions before every use are answered without starting node.
  const program = `#!/bin/sh
case "$1" in
  --version) echo "${version} (Claude Code)";;
  auth) exit ${signedIn ? 0 : 1};;
  *) exec "${process.execPath}" "${FAKE}" "$@";;
esac
`;
  writeFileSync(join(dir, "claude"), program, { mode: 0o755 });
  vi.stubEnv("PATH", `${dir}${delimiter}${process.env.PATH}`);
  vi.stubEnv("FAKE_CLAUDE_PLAN", file);
  return () => {
    const log = `${file}.log`;
    const lines = existsSync(log) ? readFileSync(log, "utf8").trimEnd().split("\n") : [];
    return lines.map((line) => JSON.parse(line) as Heard);
  };
}

/** One point, as a first user says it. */
export const saidPoint = (more: Partial<SaidPoint> = {}): SaidPoint => ({
  title: "Two totals that do not agree",
  words: "The list says 192 and the top says 144.",
  seen: [{ picture: 1, text: "192", x: 100, y: 100 }],
  ...more
});

export const account = (points: SaidPoint[] = []): Account => ({
  done: true,
  result: "I order 72 trays.",
  points
});

/** What the second look says of the point `id`: that it is one, unless told otherwise. */
export const verdict = (id: string, more: Partial<Verdict> = {}): Verdict => ({
  id,
  on_picture: true,
  rests_on: "what the app says",
  cause: "the app",
  same_as: id,
  matters: 2,
  show: [1],
  headline: `Headline of ${id}`,
  reason: `Reason of ${id}`,
  ...more
});
