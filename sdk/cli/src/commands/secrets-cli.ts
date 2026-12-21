/**
 * Wires `oxyc secrets …` onto the program, split out of `main.ts` for the same
 * reason `flags-cli.ts` is.
 */

import type { Command } from "commander";
import { createContext, type GlobalFlags } from "../context/resolve.js";
import { runSecretsCopy } from "./secrets.js";

type Opts = Record<string, unknown>;

export interface Wiring {
  withGlobals: (command: Command) => Command;
  globals: (opts: Opts) => GlobalFlags;
}

export function registerSecrets(program: Command, { withGlobals, globals }: Wiring): void {
  const secrets = program
    .command("secrets")
    .description("copy workspace secrets between workspaces, by reference (staff)");

  withGlobals(
    secrets
      .command("copy")
      .description("copy a secret to another workspace by name; the server moves the value")
      .argument("<name>", "the secret's name (a workspace secret: no '/')")
      .requiredOption(
        "--from <org|workspace>",
        "the source: an org slug, org URL or workspace UUID"
      )
      .requiredOption(
        "--to <org|workspace>",
        "the destination: an org slug, org URL or workspace UUID"
      )
      .requiredOption("-r, --reason <why>", "why — recorded in the audit log of both workspaces")
      .option("--overwrite", "replace the destination's value when it already has this name")
      .option("--json", "emit the server's response (id, name, workspace_id, outcome)")
  ).action(async (name: string, opts: Opts) => {
    await runSecretsCopy(createContext(globals(opts)), name, {
      from: opts.from as string | undefined,
      to: opts.to as string | undefined,
      reason: opts.reason as string | undefined,
      overwrite: Boolean(opts.overwrite),
      json: Boolean(opts.json)
    });
  });
}
