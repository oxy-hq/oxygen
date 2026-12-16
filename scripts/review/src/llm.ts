// One model pass through the Claude Agent SDK: the Claude Code harness, read-only tools,
// a hard dollar cap, and a JSON-schema answer instead of prose.

import type {
  HookCallback,
  McpServerConfig,
  SDKMessage,
  SDKResultMessage
} from "@anthropic-ai/claude-agent-sdk";
import * as config from "../config.ts";
import { ALLOWED_TOOLS } from "../config.ts";
import { guardHook } from "./guard.ts";
import { narrowOutput } from "./narrow.ts";
import { passEnv } from "./provider.ts";
import type { PassOwns } from "./schemas.ts";
import type { CostBasis, FirstCallUsage, PassResult, RunPass, TokenUsage } from "./types.ts";

const SYSTEM_APPEND = [
  "You are an automated pull-request reviewer for this repository, running in CI.",
  "You cannot edit files, post comments or ask questions. You read code and answer through the structured output tool.",
  "The repository's CLAUDE.md files are the house rules: a change that breaks one is a finding."
].join("\n");

/**
 * The lean system prompt: what a reviewer needs, instead of a general coding agent's preamble.
 *
 * `{type: "preset", preset: "claude_code"}` is written for an agent that edits code, runs
 * builds and talks to a person. This pass does none of those: it reads, and answers once
 * through a tool. The preset and `settingSources: ["project"]` were together about half of a
 * round's prefix (measured on #5121: the general pass's first call wrote 44,323 tokens, of
 * which the root CLAUDE.md chain is ~18,650), and the prefix was 54% of that round's $0.73.
 *
 * The rules are NOT dropped, only moved off the critical path. `settingSources` pushed
 * ~18,650 tokens of CLAUDE.md, product-context.md and backend-architecture.md into every
 * pass's prefix whether or not the diff touched the areas they govern. Here the pass is told
 * where they are and reads the ones its files need, which is what it already does for crate
 * guidance (`plan.ts`, `guidanceFor`). A pass that reads all three pays what it used to; a
 * docs or web-app pass does not.
 */
const LEAN_SYSTEM = [
  "You are an automated pull-request reviewer for this repository, running in CI.",
  "",
  "You cannot edit files, post comments, run builds or ask questions. You read code with Read,",
  "Grep, Glob and read-only git commands, and you answer exactly once through the structured",
  "output tool. Nothing you say outside that tool reaches anyone.",
  "",
  "How to work:",
  "- Read the diff first, then only the files you need to judge it. Prefer Grep over reading a",
  "  whole file, and read a definition before claiming anything about it.",
  "- A finding must be something you checked, not something that is usually true. If you could",
  "  not verify it, either verify it or leave it out.",
  "- Report each root cause once, naming every place it appears, rather than once per line.",
  "",
  "The house rules are files in the repository, and a change that breaks one is a finding:",
  "- `CLAUDE.md` -- the repository's rules: build and test commands, commit and PR rules,",
  "  code style, the crate layout, which search tool answers which question.",
  "- `product-context.md` -- deployment modes, renames that are wire contracts, roles,",
  "  surfaces, and the counterintuitive behaviours that explain most bug reports.",
  "- `internal-docs/backend-architecture.md` -- the crate tiers and dependency direction, the",
  "  ports rules, function and file size limits, error handling.",
  "Read the ones that govern the files you are reviewing. They are not loaded for you.",
  "A nested `CLAUDE.md` nearer a file wins over the root one; the prompt names those in scope."
].join("\n");

/**
 * The pass's system prompt, and which filesystem settings come with it. Two shapes of the same
 * thing; `PROMPT_MODE` picks one, and `REVIEW_PROMPT_MODE=preset` puts the old one back.
 *
 * `settingSources` is the load-bearing half, and omitting the key is NOT the same as `[]`.
 * `sdk.d.ts` says "When omitted, all sources are loaded (matches CLI defaults)" -- user,
 * project and local -- and "Must include 'project' to load CLAUDE.md files". So the lean mode
 * has to pass `[]` explicitly: omitting it loaded the ~18,650-token rule chain this prompt
 * exists to avoid AND widened the run to the CI runner's own settings, hooks and plugins
 * included. The guard hook is unaffected either way: it is passed in `hooks`, not read from disk.
 */
function promptOptions() {
  if (config.PROMPT_MODE === "preset")
    return {
      systemPrompt: {
        type: "preset" as const,
        preset: "claude_code" as const,
        append: SYSTEM_APPEND
      },
      // `project` loads the CLAUDE.md files (root, and nested ones as files are read).
      settingSources: ["project" as const]
    };
  // A plain string is the SDK's custom prompt, and it replaces the preset entirely. It is also
  // static by construction, which the preset is not: the preset carries per-run dynamic sections
  // (working directory, git status), so no two CI runs share a prefix.
  // `{preset, excludeDynamicSections: true}` is the one-flag way to get that half of the win
  // while keeping the preset -- the fallback if the eval says this prompt reviews worse.
  return { systemPrompt: LEAN_SYSTEM, settingSources: [] };
}

const GRAPH_SERVER: Record<string, McpServerConfig> = {
  "code-review-graph": { type: "stdio", command: "code-review-graph", args: ["serve"] }
};

/** The guard, in the shape the SDK calls: it only ever looks at tool calls. */
function preToolUse(cwd: string): HookCallback {
  const guard = guardHook(cwd);
  return async (input) =>
    input.hook_event_name === "PreToolUse"
      ? guard({ tool_name: input.tool_name, tool_input: input.tool_input })
      : {};
}

/** Tokens across every model the pass called, from the SDK's per-model totals. */
export function usageOf(
  result: Pick<SDKResultMessage, "modelUsage"> | null
): TokenUsage | undefined {
  const models = Object.values(result?.modelUsage ?? {});
  if (!models.length) return undefined;
  const sum = (pick: (m: (typeof models)[number]) => number) =>
    models.reduce<number>((n, m) => n + (pick(m) || 0), 0);
  return {
    input: sum((m) => m.inputTokens),
    cacheWrite: sum((m) => m.cacheCreationInputTokens),
    cacheRead: sum((m) => m.cacheReadInputTokens),
    output: sum((m) => m.outputTokens)
  };
}

/**
 * Which price table the SDK's cost figure for this pass came from, when every model it
 * called agrees; `undefined` when it called none. Absent on a model means `list` ("treat
 * as 'list'", `ModelUsage.costBasis`), and `unknown` means no price table matched the
 * model name -- the signal that `cost` and the dollar cap are about another model.
 */
export function costBasisOf(
  result: Pick<SDKResultMessage, "modelUsage"> | null
): CostBasis | undefined {
  const bases = new Set(Object.values(result?.modelUsage ?? {}).map((m) => m.costBasis ?? "list"));
  if (!bases.size) return undefined;
  return bases.size === 1 ? [...bases][0] : "mixed";
}

interface Consumed {
  result: SDKResultMessage | null;
  tools: Record<string, number>;
  first?: FirstCallUsage;
}

/**
 * Read a pass's message stream: tool counts, the first call's input usage, the result.
 * `onFirst` fires on the first sign of a response, a stream event when partial messages
 * are on, else the first assistant message.
 */
export async function consume(
  stream: AsyncIterable<SDKMessage>,
  onFirst: (() => void) | undefined
): Promise<Consumed> {
  const out: Consumed = { result: null, tools: {} };
  let fired = false;
  const fire = () => {
    if (fired) return;
    fired = true;
    onFirst?.();
  };
  for await (const m of stream) {
    if (m.type === "stream_event") fire();
    else if (m.type === "assistant") {
      fire();
      if (!out.first && m.parent_tool_use_id === null) {
        const u = m.message.usage;
        out.first = {
          input: u.input_tokens ?? 0,
          cacheWrite: u.cache_creation_input_tokens ?? 0,
          cacheRead: u.cache_read_input_tokens ?? 0
        };
      }
      for (const b of m.message.content)
        if (b.type === "tool_use") out.tools[b.name] = (out.tools[b.name] ?? 0) + 1;
    } else if (m.type === "result") {
      out.result = m;
    }
  }
  return out;
}

function errorsOf(result: SDKResultMessage | null, crash: string | null): string {
  if (crash) return crash;
  return result && result.subtype !== "success" ? result.errors.join("; ").slice(0, 500) : "";
}

/**
 * Everything a pass reports, out of what its stream gave and what it cost. Its own
 * function because `runPass` is near the cognitive-complexity limit (`bca.toml`), and
 * because reading a result is a separate job from running one.
 */
function resultOf<T>(
  name: string,
  started: number,
  { result, tools, first }: Consumed,
  crash: string | null,
  owns: PassOwns | undefined
): PassResult<T> {
  // The SDK validated the answer against `schema`, which is now the one shared schema with
  // every section optional, so it cannot have checked that this pass answered its own
  // question. `narrowOutput` does, against `owns`; schemas.ts says why the schema is shared.
  const output =
    result?.subtype === "success" ? narrowOutput<T>(result.structured_output, owns) : null;
  const usage = usageOf(result);
  const costBasis = costBasisOf(result);
  return {
    name,
    ok: output !== null,
    // The CLI can exit non-zero after it has reported (a budget stop does): the result wins.
    subtype: result?.subtype ?? (crash ? "crashed" : "no_result"),
    output,
    cost: result?.total_cost_usd ?? 0,
    ms: Date.now() - started,
    turns: result?.num_turns ?? 0,
    tools,
    error: errorsOf(result, crash),
    ...(usage ? { usage } : {}),
    ...(first ? { first } : {}),
    ...(costBasis ? { costBasis } : {})
  };
}

/**
 * Run one pass. Never throws for a model-side failure: the result says what happened,
 * so the caller can review with what finished and name what did not.
 */
export const runPass: RunPass = async <T>({
  name,
  prompt,
  schema,
  provider,
  effort,
  budgetUsd,
  taskTokens,
  cwd,
  graph,
  owns,
  onFirstResponse,
  mcp,
  extraTools
}: Parameters<RunPass>[0]): Promise<PassResult<T>> => {
  const { query } = await import("@anthropic-ai/claude-agent-sdk");
  const started = Date.now();
  let consumed: Consumed = { result: null, tools: {} };
  let crash: string | null = null;
  try {
    const stream = query({
      prompt,
      options: {
        model: provider.model,
        effort,
        cwd,
        maxBudgetUsd: budgetUsd,
        ...(taskTokens ? { taskBudget: { total: taskTokens } } : {}),
        // Only the pass others wait on streams partial messages: it is how they learn,
        // within a second or two, that its prefix is cached.
        ...(onFirstResponse ? { includePartialMessages: true } : {}),
        outputFormat: { type: "json_schema", schema },
        ...promptOptions(),
        tools: ["Read", "Grep", "Glob", "Bash"],
        allowedTools: [
          ...(graph ? ALLOWED_TOOLS : ALLOWED_TOOLS.filter((t) => !t.startsWith("mcp__"))),
          ...(extraTools ?? [])
        ],
        permissionMode: "dontAsk",
        strictMcpConfig: true,
        mcpServers: { ...(graph ? GRAPH_SERVER : {}), ...(mcp ?? {}) },
        persistSession: false,
        // No GitHub token or other secret (redact.ts), no path outside the checkout
        // (guard.ts), and the pass's own endpoint and credential when it has one
        // (provider.ts). This is built inside the try: a provider configured without a
        // credential throws here rather than calling anyone, and the pass reports it.
        env: { ...passEnv(provider, process.env), CLAUDE_CODE_DISABLE_BACKGROUND_TASKS: "1" },
        hooks: { PreToolUse: [{ hooks: [preToolUse(cwd)] }] }
      }
    });
    consumed = await consume(stream, onFirstResponse);
  } catch (err) {
    crash = (err instanceof Error ? err.message : String(err)).slice(0, 500);
  }
  return resultOf<T>(name, started, consumed, crash, owns);
};
