/**
 * Wires `oxyc airdynamic …` onto the program, split out of `main.ts` the way
 * `decision-cli.ts` is.
 */

import type { Command } from "commander";
import { createContext } from "../context/resolve.js";
import { runAirdynamicBuilds, runAirdynamicPromote, runAirdynamicPublish } from "./airdynamic.js";
import type { Wiring } from "./flags-cli.js";

const HELP = `
Every verb needs the workspace: --workspace <id>.

  oxyc airdynamic publish worlds/forecast.dynamic.yml   bundle its module, upload it; the gate runs
  oxyc airdynamic builds forecast                       the builds, their gate and environments
  oxyc airdynamic promote forecast                      production serves the staging build
  oxyc airdynamic promote forecast --build <id>         …or a named one (a rollback, while its
                                                        world file is still the compiled one)

The world is the file's \`name:\`; its \`module:\` is relative to the file. A world with
\`observe: exact\` has no module: pushing the file is enough. Production serves only a build
whose replay gate passed and whose world file is the compiled one (promote answers exit 6,
with the gate's failures, otherwise). Publishing before the world file is pushed fails the
gate: push the file, wait for its compile, then publish again.`;

type Opts = Record<string, unknown>;

export function registerAirdynamic(program: Command, w: Wiring): void {
  const airdynamic = program
    .command("airdynamic")
    .description("publish and promote a world's module")
    .addHelpText("after", HELP);
  const ctx = (opts: Opts) => createContext(w.globals(opts));

  w.withGlobals(
    airdynamic
      .command("publish <file>")
      .description("bundle a .dynamic.yml's module and publish it")
      .option("--json", "emit the server's response")
  ).action(async (file: string, opts: Opts) => {
    await runAirdynamicPublish(ctx(opts), file, { json: Boolean(opts.json) });
  });

  w.withGlobals(
    airdynamic
      .command("promote <world>")
      .description("serve staging's build (or --build) in production")
      .option("--build <id>", "the build to serve instead of staging's")
      .option("--json", "emit the server's response")
  ).action(async (world: string, opts: Opts) => {
    await runAirdynamicPromote(ctx(opts), world, {
      build: opts.build as string | undefined,
      json: Boolean(opts.json)
    });
  });

  w.withGlobals(
    airdynamic
      .command("builds <world>")
      .description("a world's builds, their gate and environments")
      .option("--json", "emit the server's response")
  ).action(async (world: string, opts: Opts) => {
    await runAirdynamicBuilds(ctx(opts), world, { json: Boolean(opts.json) });
  });
}
