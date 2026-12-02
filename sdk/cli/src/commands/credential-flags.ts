// The usage checks `oxyc login` and `oxyc tokens create` make before any browser opens,
// and the service-account mint they lead to: out of `main.ts`, which wires the commands.

import type { createContext } from "../context/resolve.js";
import { usageError } from "../util/errors.js";
import { runTokensCreateServiceAccount } from "./tokens-service-account.js";

/** The service-account-only flags of `oxyc tokens create`, in the order they are refused. */
const ACCOUNT_FLAGS = ["role", "tokenName", "expiresInDays", "setAppSecret", "key", "appEnv"];

/** `oxyc tokens create --org-service-account`: its flags checked, then the mint. */
export async function createServiceAccountToken(
  ctx: ReturnType<typeof createContext>,
  opts: Record<string, unknown>,
  serviceAccount: string,
  approval: { noBrowser: boolean; approver: string | undefined }
): Promise<void> {
  if (opts.agent || opts.sandboxAgent) {
    throw usageError(
      "--org-service-account is a different token from --agent and --sandbox-agent: pass one",
      "--org-service-account mints a token that belongs to an organization, not to a person"
    );
  }
  const apps = opts.app as string[];
  if (apps.length > 0 || opts.hours !== undefined || opts.name !== undefined || opts.standing) {
    throw usageError(
      "--app, --hours, --name and --standing are not valid with --org-service-account",
      "name the token with --token-name, and its lifetime with --expires-in-days"
    );
  }
  await runTokensCreateServiceAccount(
    ctx,
    {
      serviceAccount,
      role: opts.role as string | undefined,
      tokenName: opts.tokenName as string | undefined,
      expiresInDays: opts.expiresInDays as string | undefined,
      setAppSecret: opts.setAppSecret as string | undefined,
      key: opts.key as string | undefined,
      appEnv: opts.appEnv as string | undefined
    },
    approval
  );
}

/** The person-token flags of `oxyc tokens create`: the service account's own flags
 * without it, two tokens at once, and `--standing` where it cannot be approved. */
export function checkMintFlags(opts: Record<string, unknown>, noBrowser: boolean): void {
  // The service account's own flags mean nothing without it.
  if (ACCOUNT_FLAGS.some((flag) => opts[flag] !== undefined)) {
    throw usageError(
      "--role, --token-name, --expires-in-days, --set-app-secret, --key and --app-env are only valid with --org-service-account",
      "--org-service-account <org>/<account> mints an organization's service account token"
    );
  }
  // Two different tokens. Asked for both, neither is minted.
  if (opts.agent && opts.sandboxAgent) {
    throw usageError(
      "--agent and --sandbox-agent are two different tokens: pass one",
      "--sandbox-agent to build a custom app in a sandbox; --agent for everything else"
    );
  }
  if (opts.standing && !opts.agent) {
    throw usageError(
      "--standing is only valid with --agent",
      "a sandbox agent token never carries staff or partner access, and plain `oxyc tokens create` opens the web page"
    );
  }
  if (opts.standing && noBrowser) {
    throw usageError(
      opts.browser === false
        ? "--standing is not available with --no-browser"
        : "--standing needs a browser on this machine, and oxyc detected none (pass --browser if one can reach it)",
      "a token approved by device code never carries staff or partner access — mint it where a browser can open, or drop --standing"
    );
  }
}

/** `oxyc login`'s `--assume` / `--reason` pairing, checked before any browser opens. */
export function checkAssumeFlags(opts: Record<string, unknown>, envs: string[]): void {
  const assumeFlag = opts.assume;
  if (assumeFlag !== undefined && !opts.reason) {
    throw usageError("--assume requires --reason", "it is recorded in the impersonation log");
  }
  if (opts.reason && assumeFlag === undefined) {
    throw usageError(
      "--reason is only valid with --assume",
      "a reason with nothing to act as would have started a session for no org"
    );
  }
  if (envs.length > 1 && assumeFlag !== undefined) {
    throw usageError(
      "--assume is only valid when logging into a single env",
      "one session names one org on one deployment"
    );
  }
}

/** `oxyc login`'s `--no-wait` and `--target` against the envs it logs into. */
export function checkLoginTargets(
  opts: Record<string, unknown>,
  envs: string[],
  noWait: boolean
): void {
  if (noWait && opts.browser === true) {
    throw usageError(
      "--no-wait is only valid with the device code, not --browser",
      "the browser login finishes in this process; there is nothing to come back for"
    );
  }
  if (noWait && (envs.length > 1 || opts.assume !== undefined)) {
    throw usageError(
      "--no-wait starts one login on one env, and is not valid with --login-env or --assume",
      "pass --assume to the `oxyc login` that finishes it"
    );
  }
  if (envs.length > 1 && opts.target) {
    throw usageError(
      "--target is only valid when logging into a single env",
      "a single override would silently apply to all of them"
    );
  }
}
