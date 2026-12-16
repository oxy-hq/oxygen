import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import * as config from "../config.ts";
import { first, usd } from "./env.ts";
import { type PassKind, passEnv, providerFor } from "./provider.ts";
import { agentEnv, secretValues } from "./redact.ts";
import type { Provider } from "./types.ts";

const KINDS: PassKind[] = ["general", "lens", "verify", "recheck"];

const anthropic: Provider = {
  model: "claude-opus-5-5",
  baseUrl: "",
  keyEnv: "",
  keyAs: "api-key"
};

/** A CI-shaped environment: the job's own secrets, and a provider key beside them. */
const ci = () => ({
  PATH: "/usr/bin",
  HOME: "/home/runner",
  ANTHROPIC_API_KEY: "sk-ant-ours",
  GITHUB_TOKEN: "ghs-the-job-token",
  AWS_SECRET_ACCESS_KEY: "aws-secret-value",
  DEEPSEEK_API_KEY: "ds-their-key-123456"
});

// ---- resolution ---------------------------------------------------------------------

test("with nothing set, every pass resolves to config.MODELS and no endpoint of its own", () => {
  for (const kind of KINDS) {
    const p = providerFor(kind, {});
    assert.equal(p.baseUrl, "", kind);
    assert.equal(p.keyEnv, "", kind);
    assert.equal(p.keyAs, "api-key", kind);
  }
  // The defaults stay in config.ts, which is still the only place they are written down.
  assert.equal(providerFor("general", {}).model, config.MODELS.finder);
  assert.equal(providerFor("lens", {}).model, config.MODELS.lens);
  assert.equal(providerFor("verify", {}).model, config.MODELS.verify);
  assert.equal(providerFor("recheck", {}).model, config.MODELS.recheck);
});

test("a per-pass variable beats the all-passes one, which beats the default", () => {
  const env = {
    REVIEW_BASE_URL: "https://all.example/anthropic",
    REVIEW_KEY_ENV: "ALL_KEY",
    REVIEW_MODEL: "all-passes-model",
    REVIEW_VERIFY_BASE_URL: "https://api.deepseek.com/anthropic",
    REVIEW_VERIFY_KEY_ENV: "DEEPSEEK_API_KEY",
    REVIEW_VERIFY_MODEL: "deepseek-v4-pro"
  };
  assert.deepEqual(providerFor("verify", env), {
    model: "deepseek-v4-pro",
    baseUrl: "https://api.deepseek.com/anthropic",
    keyEnv: "DEEPSEEK_API_KEY",
    keyAs: "api-key"
  });
  assert.deepEqual(providerFor("lens", env), {
    model: "all-passes-model",
    baseUrl: "https://all.example/anthropic",
    keyEnv: "ALL_KEY",
    keyAs: "api-key"
  });
});

test("REVIEW_GENERAL_MODEL moves the finder alone; REVIEW_MODEL still moves them all", () => {
  const one = { REVIEW_GENERAL_MODEL: "finder-only" };
  assert.equal(providerFor("general", one).model, "finder-only");
  assert.equal(providerFor("lens", one).model, config.MODELS.lens);
  const all = { REVIEW_MODEL: "every-pass" };
  for (const kind of KINDS) assert.equal(providerFor(kind, all).model, "every-pass", kind);
});

test("keyAs takes auth-token when asked for it, and api-key for anything else", () => {
  assert.equal(providerFor("lens", { REVIEW_KEY_AS: "auth-token" }).keyAs, "auth-token");
  assert.equal(providerFor("lens", { REVIEW_LENS_KEY_AS: "auth-token" }).keyAs, "auth-token");
  assert.equal(providerFor("lens", { REVIEW_KEY_AS: "bearer" }).keyAs, "api-key");
  assert.equal(providerFor("lens", { REVIEW_KEY_AS: "" }).keyAs, "api-key");
});

// ---- the environment a pass runs with -----------------------------------------------

test("a pass with no provider gets exactly the environment it got before", () => {
  const env = ci();
  assert.deepEqual(passEnv(anthropic, env), agentEnv(env));
  // Which is to say: our own key reaches the agent, the job's other secrets do not.
  const out = passEnv(anthropic, env);
  assert.equal(out.ANTHROPIC_API_KEY, "sk-ant-ours");
  assert.equal(out.GITHUB_TOKEN, undefined);
  assert.equal(out.AWS_SECRET_ACCESS_KEY, undefined);
});

test("a provider's credential reaches the agent, and ours does not go with it", () => {
  const out = passEnv(
    {
      model: "deepseek-v4-pro",
      baseUrl: "https://api.deepseek.com/anthropic",
      keyEnv: "DEEPSEEK_API_KEY",
      keyAs: "api-key"
    },
    { ...ci(), CLAUDE_CODE_OAUTH_TOKEN: "oauth-ours" }
  );
  assert.equal(out.ANTHROPIC_BASE_URL, "https://api.deepseek.com/anthropic");
  // Replaced, not added: the third party is handed its own key and never sees sk-ant-ours.
  assert.equal(out.ANTHROPIC_API_KEY, "ds-their-key-123456");
  assert.equal(out.CLAUDE_CODE_OAUTH_TOKEN, undefined);
  // The source variable is not passed through under its own name either: it matches
  // agentEnv's denylist, and the agent has no use for a second copy.
  assert.equal(out.DEEPSEEK_API_KEY, undefined);
  // And the rest of the job's secrets are still stripped.
  assert.equal(out.GITHUB_TOKEN, undefined);
  assert.equal(out.AWS_SECRET_ACCESS_KEY, undefined);
  assert.equal(out.PATH, "/usr/bin");
});

test("auth-token style sends Authorization instead of x-api-key, and no api key at all", () => {
  const out = passEnv(
    {
      model: "glm-5.4",
      baseUrl: "https://api.z.ai/api/anthropic",
      keyEnv: "ZAI_CODING_KEY",
      keyAs: "auth-token"
    },
    { ...ci(), ZAI_CODING_KEY: "zai-key-abcdef123456" }
  );
  assert.equal(out.ANTHROPIC_AUTH_TOKEN, "zai-key-abcdef123456");
  assert.equal(out.ANTHROPIC_API_KEY, undefined);
});

test("a base URL with no credential of its own refuses to run rather than send ours", () => {
  const unnamed = {
    model: "m",
    baseUrl: "https://api.deepseek.com/anthropic",
    keyEnv: "",
    keyAs: "api-key" as const
  };
  assert.throws(() => passEnv(unnamed, ci()), /REVIEW_\*_KEY_ENV/);
  assert.throws(
    () => passEnv({ ...unnamed, keyEnv: "DEEPSEEK_API_KEY" }, { PATH: "/usr/bin" }),
    /DEEPSEEK_API_KEY is not set/
  );
});

test("a provider key is redacted from anything the review posts", () => {
  // agentEnv keeps secrets away from the model; secretValues scrubs them out of findings,
  // which are posted as PR comments. A provider key has to be covered by both.
  assert.ok(secretValues(ci()).includes("ds-their-key-123456"));
});

test("a key variable this job would not treat as a secret is refused", () => {
  // Both defences in the test above are keyed on the variable's NAME, and a plausible one
  // like MINIMAX_APIKEY matches neither. Rather than run a pass whose key leaks, passEnv
  // refuses the name: the operator renames the variable and nothing else changes.
  const env = { ...ci(), MINIMAX_APIKEY: "mm-their-key-123456" };
  const loose = {
    model: "minimax-m4",
    baseUrl: "https://api.minimax.io/anthropic",
    keyEnv: "MINIMAX_APIKEY",
    keyAs: "api-key" as const
  };
  // Why it is refused, not merely tidier: under that name the key would reach every pass,
  // the Anthropic ones included, and be scrubbed from nothing the review posts.
  assert.equal(agentEnv(env).MINIMAX_APIKEY, "mm-their-key-123456");
  assert.ok(!secretValues(env).includes("mm-their-key-123456"));
  assert.throws(() => passEnv(loose, env), /MINIMAX_APIKEY is not a name/);
  // Renaming it is the whole fix.
  const renamed = { ...env, MINIMAX_API_KEY: "mm-their-key-123456" };
  const out = passEnv({ ...loose, keyEnv: "MINIMAX_API_KEY" }, renamed);
  assert.equal(out.ANTHROPIC_API_KEY, "mm-their-key-123456");
  assert.equal(out.MINIMAX_API_KEY, undefined);
  assert.ok(secretValues(renamed).includes("mm-their-key-123456"));
});

// ---- reading the numbers out of the environment -------------------------------------

test("usd falls back unless the variable parses as a positive number", () => {
  assert.equal(usd({}, "CAP", 2), 2);
  assert.equal(usd({ CAP: "" }, "CAP", 2), 2);
  assert.equal(usd({ CAP: "  " }, "CAP", 2), 2);
  assert.equal(usd({ CAP: "4 usd" }, "CAP", 2), 2);
  assert.equal(usd({ CAP: "0" }, "CAP", 2), 2);
  assert.equal(usd({ CAP: "-1" }, "CAP", 2), 2);
  assert.equal(usd({ CAP: "4" }, "CAP", 2), 4);
  assert.equal(usd({ CAP: "0.75" }, "CAP", 2), 0.75);
});

/**
 * `config.BUDGET` is read once when the module loads, so the only honest way to test the
 * override is a second process with a different environment.
 */
function budgetWith(env: Record<string, string>): Record<string, number> {
  const url = new URL("../config.ts", import.meta.url).href;
  const out = execFileSync(
    process.execPath,
    [
      "--input-type=module",
      "-e",
      `import * as c from ${JSON.stringify(url)};
       process.stdout.write(JSON.stringify(c.BUDGET));`
    ],
    { env: { ...process.env, ...env }, encoding: "utf8" }
  );
  return JSON.parse(out) as Record<string, number>;
}

test("each per-pass cap is overridable on its own, and a nonsense value keeps the default", () => {
  const defaults = budgetWith({});
  assert.deepEqual(defaults, {
    total: 6,
    general: 2.0,
    lens: 0.75,
    verify: 1.0,
    recheck: 0.5,
    proof: 0.5,
    overshoot: 0.25
  });
  // Four times the verify cap, for a pass whose spend the SDK prices as if it were Opus.
  const raised = budgetWith({ REVIEW_VERIFY_BUDGET_USD: "4", REVIEW_BUDGET_USD: "12" });
  assert.equal(raised.verify, 4);
  assert.equal(raised.total, 12);
  assert.equal(raised.general, defaults.general);
  assert.deepEqual(budgetWith({ REVIEW_LENS_BUDGET_USD: "oops" }), defaults);
});

test("first takes the earliest name that is set to something", () => {
  assert.equal(first({ B: "b" }, ["A", "B"]), "b");
  assert.equal(first({ A: "a", B: "b" }, ["A", "B"]), "a");
  assert.equal(first({ A: "" }, ["A", "B"]), "");
  assert.equal(first({}, []), "");
});
