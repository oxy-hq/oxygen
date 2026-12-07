// Which endpoint each pass calls, on which model, with which credential.
//
// Until now every pass read the same `process.env`, so the reviewer could run all-Anthropic
// or all-something-else, and nothing in between: "Opus finds, a cheap model verifies" could
// not be expressed at all. The Claude Agent SDK speaks the Anthropic Messages API, and
// several providers publish an Anthropic-format endpoint, so the difference between
// providers is a base URL, a model name and a credential -- one resolver, four passes.
//
// Nothing here changes behaviour until a `REVIEW_*_BASE_URL` is set: with none set,
// `providerFor` returns `config.MODELS`' model, no base URL and no credential of its own,
// and `passEnv` hands the agent exactly the environment it got before.
//
// What this does NOT do is route by model name through a gateway
// (internal-docs/2026-12-05-llm-gateway-and-agent-observability.md). That proposal stands
// on its own; this makes trying a provider cost a config change instead of a patch, which
// is how the gateway's value gets measured rather than assumed.

import * as config from "../config.ts";
import { type Env, first } from "./env.ts";
import { agentEnv, isSecretName } from "./redact.ts";
import type { Provider } from "./types.ts";

export type PassKind = "general" | "lens" | "verify" | "recheck";

// `Provider` is in types.ts, with the other shapes the passes pass around. Its fields:
//   model   -- the model name sent to `baseUrl`. Not necessarily a Claude model.
//   baseUrl -- an Anthropic-format base URL, or "" for Anthropic's own (the SDK's default).
//   keyEnv  -- the NAME of the variable in our environment holding the credential for
//              `baseUrl`, never the value, so no secret passes through config.ts or a log
//              line. "" means the pass uses the credential the job already has, which is
//              only allowed when `baseUrl` is "" too (see `passEnv`).
//   keyAs   -- which header that credential goes in.

const KINDS: Record<PassKind, string> = {
  general: "GENERAL",
  lens: "LENS",
  verify: "VERIFY",
  recheck: "RECHECK"
};

/** `config.MODELS` keys the general pass as `finder`; the rest match. */
const MODEL_KEY: Record<PassKind, keyof typeof config.MODELS> = {
  general: "finder",
  lens: "lens",
  verify: "verify",
  recheck: "recheck"
};

/**
 * The credentials a third-party endpoint must never be handed: ours. The delete below is
 * what stops two of these three reaching another provider, so read `AGENT_NEEDS`
 * (redact.ts) before trimming the list. `agentEnv` KEEPS `ANTHROPIC_API_KEY` and
 * `CLAUDE_CODE_OAUTH_TOKEN`, because the agent needs one of them to call Anthropic; its
 * denylist strips only `ANTHROPIC_AUTH_TOKEN`, which is named here anyway so that a later
 * widening of that allowlist cannot silently start leaking it.
 */
const INHERITED_CREDENTIALS = [
  "ANTHROPIC_API_KEY",
  "ANTHROPIC_AUTH_TOKEN",
  "CLAUDE_CODE_OAUTH_TOKEN"
] as const;

/**
 * The provider for one pass: per-pass variable first, then the all-passes one, then the
 * default in `config.ts`. The same shape as `REVIEW_VERIFY_MODEL` and `REVIEW_PROMPT_MODE`,
 * one kind per knob, so a kind can be priced and pointed on its own:
 *
 *   REVIEW_VERIFY_BASE_URL=https://api.deepseek.com/anthropic
 *   REVIEW_VERIFY_KEY_ENV=DEEPSEEK_API_KEY
 *   REVIEW_VERIFY_MODEL=deepseek-v4-pro
 *
 * `REVIEW_MODEL` and the three `REVIEW_<KIND>_MODEL` variables keep working through
 * `config.MODELS`, which stays the one place the defaults live. The one addition is
 * `REVIEW_GENERAL_MODEL`: `config.MODELS.finder` reads `REVIEW_MODEL`, which moves every
 * pass, so there was no way to move the finder alone.
 */
export function providerFor(kind: PassKind, env: Env = process.env): Provider {
  const mine = (suffix: string) =>
    first(env, [`REVIEW_${KINDS[kind]}_${suffix}`, `REVIEW_${suffix}`]);
  return {
    model: mine("MODEL") || config.MODELS[MODEL_KEY[kind]],
    baseUrl: mine("BASE_URL"),
    keyEnv: mine("KEY_ENV"),
    keyAs: mine("KEY_AS") === "auth-token" ? "auth-token" : "api-key"
  };
}

/**
 * The environment one pass's agent runs with: `agentEnv`'s, plus the provider's endpoint
 * and credential when it has one.
 *
 * Throws when a base URL is set without a credential of its own, rather than falling back
 * to the inherited one -- that fallback would post our Anthropic key to someone else's
 * endpoint. It also throws when the variable NAME does not read as a secret to redact.ts,
 * because both of this job's secret defences are keyed on the name: a credential in
 * `MINIMAX_APIKEY` would be handed to every pass, the Anthropic ones included, and left out
 * of `secretValues`, so a prompt-injected echo of it would be posted to the PR unredacted.
 * Renaming the variable is the whole fix, so the error says so. `runPass` builds this
 * inside its own try/catch, so the misconfigured pass reports `crashed` with this message
 * and the round goes on with the passes that worked.
 */
export function passEnv(provider: Provider, env: Env): Record<string, string> {
  const out = agentEnv(env);
  if (!provider.baseUrl) return out;
  const value = provider.keyEnv ? env[provider.keyEnv] : undefined;
  if (!value)
    throw new Error(
      provider.keyEnv
        ? `${provider.keyEnv} is not set, and ${provider.baseUrl} needs its own credential`
        : `${provider.baseUrl} needs its own credential: name the variable holding it in REVIEW_*_KEY_ENV`
    );
  if (!isSecretName(provider.keyEnv))
    throw new Error(
      `${provider.keyEnv} is not a name this job treats as a secret, so it would reach every` +
        ` pass and be scrubbed from nothing: rename it to end in _KEY, or to contain TOKEN,` +
        ` SECRET, PASSWORD, PRIVATE or CREDENTIAL (redact.ts)`
    );
  for (const name of INHERITED_CREDENTIALS) delete out[name];
  out.ANTHROPIC_BASE_URL = provider.baseUrl;
  out[provider.keyAs === "auth-token" ? "ANTHROPIC_AUTH_TOKEN" : "ANTHROPIC_API_KEY"] = value;
  return out;
}
