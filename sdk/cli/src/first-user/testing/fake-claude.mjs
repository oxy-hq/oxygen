/**
 * Stands in for Claude Code in the tests: a program with the same arguments and
 * the same way of talking, that says what its plan says.
 *
 * It uses the screen through the same address as the real one, so everything
 * between the two is tested without a model. What it was given is written down
 * beside its plan.
 */

import { appendFileSync, readdirSync, readFileSync } from "node:fs";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const file = process.env.FAKE_CLAUDE_PLAN;
const plan = JSON.parse(readFileSync(file, "utf8"));
const args = process.argv.slice(2);
const say = (event) => process.stdout.write(`${JSON.stringify(event)}\n`);

/** Makes the moves of the plan and gives back what each was answered with. */
async function use(url, moves) {
  const client = new Client({ name: "fake-claude", version: "1" });
  await client.connect(new StreamableHTTPClientTransport(new URL(url)));
  const answers = [];
  for (const [name, given] of moves) {
    const { content } = await client.callTool({ name, arguments: { why: `to ${name}`, ...given } });
    answers.push(content.map((part) => (part.type === "text" ? part.text : part.type)));
  }
  await client.close();
  return answers;
}

let given = "";
for await (const chunk of process.stdin) given += chunk;
const { screen } = JSON.parse(args[args.indexOf("--mcp-config") + 1]).mcpServers;
const user = (given.includes("on your phone") && plan.onPhone) || plan.user;
const { answer, moves = [], tools = [], never } = screen ? user : plan.checker;
const allowed = args.filter((arg) => arg.startsWith("mcp__"));
say({
  type: "system",
  subtype: "init",
  model: "fake",
  tools: ["StructuredOutput", ...allowed, ...tools],
  mcp_servers: screen ? [{ name: "screen", status: "connected" }] : []
});
if (never) await new Promise(() => setInterval(() => undefined, 1_000));

const answers = screen ? await use(screen.url, moves) : [];
const { content } = JSON.parse(given).message;
const reports = readdirSync("..", { recursive: true }).filter((name) => name.endsWith(".html"));
const off = Object.keys(process.env).filter((name) => name.includes("DISABLE"));
const heard = { args, files: readdirSync("."), off, reports, content, answers };
appendFileSync(`${file}.log`, `${JSON.stringify(heard)}\n`);
say({
  type: "result",
  duration_ms: 2_000,
  total_cost_usd: 0.5,
  ...(answer ? { structured_output: answer } : { is_error: true, result: "nothing to say" })
});
