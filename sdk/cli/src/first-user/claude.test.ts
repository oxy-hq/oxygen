import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import {
  type Ask,
  argsFor,
  askClaude,
  envFor,
  isTooOld,
  requireClaude,
  wrongStart
} from "./claude.js";
import { account, withClaude } from "./testing/with-claude.js";

vi.setConfig(BUSY_MACHINE);

const ask = (more: Partial<Ask> = {}): Ask => ({
  system: "You check things.",
  given: [
    { type: "text", text: "Is this right?" },
    { type: "image", png: Buffer.from("png") }
  ],
  schema: { type: "object" },
  limitMs: BUSY_MACHINE.testTimeout,
  ...more
});
const SCREEN = { url: "http://127.0.0.1:1/x", tools: ["look", "press"] };

describe("what Claude Code is started with", () => {
  it("is no server and no settings of the project", () => {
    const args = argsFor(ask());
    const given = (name: string) => args[args.indexOf(name) + 1];
    expect(given("--mcp-config")).toBe('{"mcpServers":{}}');
    expect(given("--setting-sources")).toBe("user");
    expect(args).toContain("--strict-mcp-config");
    expect(args).not.toContain("--allowedTools");
  });

  it("is the screen's own tools, when there is a screen", () => {
    const args = argsFor(ask({ screen: SCREEN, model: "opus" }));
    const from = args.indexOf("--allowedTools") + 1;
    const allowed = args.slice(from, args.indexOf("--system-prompt"));
    expect(allowed).toEqual(["mcp__screen__look", "mcp__screen__press"]);
    expect(args.slice(-2)).toEqual(["--model", "opus"]);
  });

  it("is no tool and none of the person's own things, in an empty folder, and keeps no session", async () => {
    const heard = withClaude({ checker: { answer: { verdicts: [] } } });
    await askClaude(ask());
    const [{ files, off, args } = { files: [""], off: [], args: [] }] = heard();
    expect(files).toEqual([]);
    expect(off).toContain("CLAUDE_CODE_DISABLE_CLAUDE_MDS");
    expect(off).toContain("CLAUDE_CODE_DISABLE_AUTO_MEMORY");
    expect(args).toContain("--disable-slash-commands");
    expect(args).toContain("--no-session-persistence");
    expect(args.join(" ")).toMatch(/ --settings \S*"disableAllHooks":true.* --tools {2}--/);
  });

  it("is neither a login to Oxygen nor the session it is started from", () => {
    const secret = { OXY_TOKEN: "x", OXYC_HOME: "x", CLAUDECODE: "1", CLAUDE_CODE_SESSION_ID: "x" };
    const kept = Object.keys(envFor({ PATH: "/bin", ANTHROPIC_API_KEY: "kept", ...secret }));
    expect(kept).toEqual(expect.arrayContaining(["PATH", "ANTHROPIC_API_KEY"]));
    for (const name of Object.keys(secret)) expect(kept).not.toContain(name);
  });

  it("reaches the screen past the proxy that the rest goes through", () => {
    const proxied = { HTTPS_PROXY: "http://proxy.example", no_proxy: "till.example" };
    const direct = "till.example,127.0.0.1";
    expect(envFor(proxied)).toMatchObject({ ...proxied, NO_PROXY: direct, no_proxy: direct });
    expect(envFor({ NO_PROXY: "*" })).toMatchObject({ NO_PROXY: "*", no_proxy: "*" });
  });
});

describe("whether Claude Code can be used", () => {
  it.each([
    ["2.1.220 (Claude Code)", true],
    ["1.9.999 (Claude Code)", true],
    ["2.1.221 (Claude Code)", false],
    ["2.1.1000 (Claude Code)", false]
  ])("knows whether %s waits for the screen before it begins", (printed, is) => {
    expect(isTooOld(printed)).toBe(is);
  });

  it("says what to do when it is missing, old or signed out", () => {
    withClaude({});
    expect(requireClaude).not.toThrow();
    withClaude({}, { version: "2.0.1" });
    expect(requireClaude).toThrow(/2\.1\.221 or newer; this is 2\.0\.1/);
    withClaude({}, { signedIn: false });
    expect(requireClaude).toThrow(/not signed in/);
    vi.stubEnv("PATH", "/nowhere");
    expect(requireClaude).toThrow(/no `claude` here/);
  });
});

describe("a session that has more than the screen, or not even that", () => {
  const start = (tools: string[], status: string) =>
    wrongStart({ tools, mcp_servers: [{ name: "screen", status }] }, SCREEN);

  it("is known by what it says at its start", () => {
    expect(start(["StructuredOutput", "mcp__screen__look"], "connected")).toBeUndefined();
    expect(start(["mcp__screen__look", "Bash"], "connected")).toMatch(/more than the screen: Bash/);
    expect(start([], "failed")).toMatch(/could not reach the screen/);
    expect(wrongStart({ tools: ["mcp__screen__look"] })).toMatch(/mcp__screen__look/);
  });

  it("is ended there", async () => {
    withClaude({ checker: { tools: ["Read"], never: true } });
    await expect(askClaude(ask())).rejects.toThrow(/more than the screen: Read/);
  });
});

describe("an answer", () => {
  it("comes with the model, the seconds and the price", async () => {
    const heard = withClaude({ checker: { answer: { verdicts: [] } } });
    const told = await askClaude(ask());
    expect(told).toEqual({ answer: { verdicts: [] }, model: "fake", seconds: 2, usd: 0.5 });
    expect(heard()[0]?.content.map(({ type }) => type)).toEqual(["text", "image"]);
  });

  it("that never comes is given up at the limit", async () => {
    withClaude({ checker: { never: true } });
    await expect(askClaude(ask({ limitMs: 700 }))).rejects.toThrow("took too long");
  });

  it("is not waited for by a program of its own once this one ends", async () => {
    withClaude({ checker: { never: true } });
    const before = process.listeners("exit");
    const asking = askClaude(ask());
    const added = process.listeners("exit").filter((listener) => !before.includes(listener));
    for (const listener of added) listener(130);
    await expect(asking).rejects.toThrow("was stopped");
    expect(process.listeners("exit")).toEqual(before);
  });

  it("that is none says why, in Claude's own words, and what it cost all the same", async () => {
    withClaude({ checker: {}, user: { answer: account() } });
    await expect(askClaude(ask())).rejects.toMatchObject({
      message: "Claude gave no answer: nothing to say",
      usd: 0.5
    });
  });
});
