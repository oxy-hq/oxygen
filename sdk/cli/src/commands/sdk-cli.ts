/**
 * Wires `oxyc sdk …` onto the root. The verb itself is in `sdk-upgrade.ts`.
 */

import type { Command } from "commander";
import { createContext } from "../context/resolve.js";
import type { Wiring } from "./flags-cli.js";
import { runSdkUpgrade } from "./sdk-upgrade.js";

type Opts = Record<string, unknown>;

const HELP = `
Clones each app's repository into its own folder, moves @oxy-hq/sdk to <version>, installs,
then runs the app's typecheck, tests and build, and bundles its functions. A step that fails
is run again on the unchanged code, so a failure the app already had is not blamed on the upgrade.

An app that builds is opened in a browser on this machine, with and without the upgrade. A
screen that comes up blank or throws is a failure; one that only looks different is listed with
both pictures, for you to look at. There is no data behind it, and nothing is clicked.

  oxyc sdk upgrade 2.39.0                                every live app you can see
  oxyc sdk upgrade 2.39.0 acme/store acme/orders         only these
  oxyc sdk upgrade 2.39.0 --org acme --dry-run           what it would touch, no install

Nothing is committed, pushed or published. Fix a broken app in the folder it names and run the
same command with that app: the clone is kept, and your fix is tested.

Exits 9 when an app is not ready.`;

export function registerSdk(program: Command, { withGlobals, globals, collect }: Wiring): void {
  const sdk = program
    .command("sdk")
    .description("the @oxy-hq/sdk version custom apps are built on");
  withGlobals(
    sdk
      .command("upgrade <version> [apps...]")
      .description("move many apps to an SDK version and check each one, on this machine only")
      .option("--skip <app>", "leave this app alone (repeatable)", collect, [])
      .option("--dir <path>", "work here instead of ~/.oxyc/sdk-upgrade/<version>")
      .option("--jobs <n>", "how many steps to run at once (default: a third of the CPUs, up to 4)")
      .option("--no-open", "do not open the apps in a browser (it needs Playwright)")
      .option("--dry-run", "say which apps would move and which would not, then stop")
      .option("--json", "emit the report as JSON")
      .addHelpText("after", HELP)
  ).action(async (version: string, apps: string[], opts: Opts) => {
    await runSdkUpgrade(createContext(globals(opts)), version, apps, {
      org: opts.org as string | undefined,
      skip: opts.skip as string[],
      dir: opts.dir as string | undefined,
      jobs: opts.jobs as string | undefined,
      open: opts.open !== false,
      dryRun: Boolean(opts.dryRun),
      json: Boolean(opts.json)
    });
  });
}
