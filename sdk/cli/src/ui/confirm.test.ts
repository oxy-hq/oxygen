/**
 * Who may be asked, and when the answer is already given. The prompt itself
 * is exercised through the binary (`oltp.test.ts`); these are the rules that
 * decide whether it is ever reached.
 */

import { afterEach, describe, expect, it } from "vitest";
import { markMcpSession } from "../api/user-agent.js";
import { assumeYes, noPromptReason, setAssumeYes } from "./confirm.js";

afterEach(() => {
  markMcpSession(false);
  setAssumeYes(false);
});

describe("assumeYes", () => {
  it.each([
    ["1", true],
    ["true", true],
    ["yes", true],
    ["0", false],
    ["false", false],
    ["no", false],
    ["", false],
    [undefined, false]
  ])("OXYC_YES=%j is %s", (value, expected) => {
    expect(assumeYes({ OXYC_YES: value })).toBe(expected);
  });

  it("holds this invocation's --yes in the process, never in the environment", () => {
    const env: NodeJS.ProcessEnv = {};
    setAssumeYes();
    expect(assumeYes(env)).toBe(true);
    expect(env.OXYC_YES).toBeUndefined();
    expect(process.env.OXYC_YES).toBeFalsy();
  });

  it("never answers for an MCP server, whose tools confirm per call", () => {
    markMcpSession();
    expect(assumeYes({ OXYC_YES: "1" })).toBe(false);
  });
});

describe("noPromptReason", () => {
  it("lets a person at a terminal be asked", () => {
    expect(noPromptReason({}, true)).toBeUndefined();
  });

  it("never prompts off a terminal", () => {
    expect(noPromptReason({}, false)).toBe("stdin is not a terminal");
  });

  it("never prompts an agent, even in a pseudo-terminal", () => {
    expect(noPromptReason({ CLAUDECODE: "1" }, true)).toBe(
      "an agent (claude-code) is driving oxyc"
    );
    expect(noPromptReason({ OXY_AGENT: "codex" }, true)).toBe("an agent (codex) is driving oxyc");
  });

  it("never prompts on CI or when told not to", () => {
    expect(noPromptReason({ CI: "true" }, true)).toBe("this is a CI run");
    expect(noPromptReason({ OXYC_NO_PROMPT: "1" }, true)).toBe("OXYC_NO_PROMPT is set");
    expect(noPromptReason({ OXYC_NO_PROMPT: "0" }, true)).toBeUndefined();
  });
});
