/**
 * Wires `oxyc decision …` onto the program, split out of `main.ts` for the
 * same reason `flags-cli.ts` is.
 */

import type { Command } from "commander";
import { createContext } from "../context/resolve.js";
import { runDecisionBuilds, runDecisionPromote, runDecisionPublish } from "./decision.js";
import type { Wiring } from "./flags-cli.js";

const HELP = `
Every verb needs the workspace: --workspace <id>.

  oxyc decision publish decisions/restock.decision.yml   bundle its module, upload it to staging
  oxyc decision promote restock                          production serves staging's build
  oxyc decision promote restock --build <id>             …or a named one (a rollback)
  oxyc decision builds restock                           the builds, and what each environment serves

A decision belongs to no app. Its module (the file's \`module:\`, relative to the file) is
published on its own; apps list the decisions they use in oxy-app.json:

  "decisions": { "restock": { "levers": ["ship_qty"] } }

A run refuses a build made from another version of the .decision.yml than the workspace
compiled: push the file, let it compile, then publish (or republish).`;

type Opts = Record<string, unknown>;

export function registerDecision(program: Command, w: Wiring): void {
  const decision = program
    .command("decision")
    .description("publish and promote a decision's module")
    .addHelpText("after", HELP);
  const ctx = (opts: Opts) => createContext(w.globals(opts));

  w.withGlobals(
    decision
      .command("publish <file>")
      .description("bundle a .decision.yml's module and publish it to the decision's staging")
      .option("--build-id <id>", "the build's id (default: a timestamp and the module's hash)")
      .option("--json", "emit the server's response")
  ).action(async (file: string, opts: Opts) => {
    await runDecisionPublish(ctx(opts), file, {
      buildId: opts.buildId as string | undefined,
      json: Boolean(opts.json)
    });
  });

  w.withGlobals(
    decision
      .command("promote <name>")
      .description("serve staging's build (or --build) in production")
      .option("--build <id>", "the build to serve instead of staging's")
      .option("--json", "emit the server's response")
  ).action(async (name: string, opts: Opts) => {
    await runDecisionPromote(ctx(opts), name, {
      build: opts.build as string | undefined,
      json: Boolean(opts.json)
    });
  });

  w.withGlobals(
    decision
      .command("builds <name>")
      .description("a decision's builds, and what production and staging serve")
      .option("--json", "emit the server's response")
  ).action(async (name: string, opts: Opts) => {
    await runDecisionBuilds(ctx(opts), name, { json: Boolean(opts.json) });
  });
}
