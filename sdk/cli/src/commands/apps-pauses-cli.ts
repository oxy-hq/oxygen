/**
 * Wires `oxyc apps pause | resume | pauses | discard-held | failures` onto the
 * `apps` group, split out of `main.ts` for the reason `airway-cli.ts` is. The
 * verbs themselves are in `apps-pauses.ts`.
 */

import type { Command } from "commander";
import { createContext } from "../context/resolve.js";
import {
  runAppsDiscardHeld,
  runAppsFailures,
  runAppsPause,
  runAppsPauses,
  runAppsResume
} from "./apps-pauses.js";
import type { Wiring } from "./flags-cli.js";

type Opts = Record<string, unknown>;

export function registerAppsPauses(
  apps: Command,
  { withGlobals, globals }: Pick<Wiring, "withGlobals" | "globals">
): void {
  withGlobals(
    apps
      .command("pause <app>")
      .description("hold an app's Oxy Functions (all of them, or one) until you resume them")
      .option("--reason <text>", "why (required with --function; kept in the audit log)")
      .option("--function <name>", "pause this function only")
      .option("--schedule-only", "with --function: hold its cron fires, not a person or a webhook")
      .option("--for <duration>", "let the pause lapse by itself after 30m, 2h, 1d …")
      .option("--json", "emit the pause state as JSON")
      .addHelpText(
        "after",
        "\nA paused function answers 503 FunctionsPaused and nothing runs. Without\n" +
          "--function the whole app is held. `oxyc apps pauses <app>` shows what is held.\n"
      )
  ).action(async (app: string, opts: Opts) => {
    await runAppsPause(createContext(globals(opts)), app, {
      reason: opts.reason as string | undefined,
      function: opts.function as string | undefined,
      scheduleOnly: opts.scheduleOnly as boolean | undefined,
      for: opts.for as string | undefined,
      json: opts.json as boolean | undefined
    });
  });

  withGlobals(
    apps
      .command("resume <app>")
      .description("let a paused app's Oxy Functions (or one function) run again")
      .option("--function <name>", "resume this function only")
      .option(
        "--discard-queued",
        "drop the queued runs the app pause held instead of starting them (not with --function)"
      )
      .option("--json", "emit the pause state as JSON")
  ).action(async (app: string, opts: Opts) => {
    await runAppsResume(createContext(globals(opts)), app, {
      function: opts.function as string | undefined,
      discardQueued: opts.discardQueued as boolean | undefined,
      json: opts.json as boolean | undefined
    });
  });

  withGlobals(
    apps
      .command("discard-held <org>")
      .description(
        "drop the queued runs the org kill switch pause_app_functions holds (staff; the org stays paused)"
      )
      .option("--json", "emit the server's response")
      .addHelpText(
        "after",
        "\nRun it before turning the flag off for the org (oxyc flags rules\n" +
          "pause_app_functions --remove-org <org>): what it held is cancelled, not retried.\n"
      )
  ).action(async (org: string, opts: Opts) => {
    await runAppsDiscardHeld(createContext(globals(opts)), org, {
      json: opts.json as boolean | undefined
    });
  });

  withGlobals(
    apps
      .command("pauses <app>")
      .description("what is paused on an app: the app-level pause and each paused function")
      .option("--json", "emit the server's response")
  ).action(async (app: string, opts: Opts) => {
    await runAppsPauses(createContext(globals(opts)), app, Boolean(opts.json));
  });

  withGlobals(
    apps
      .command("failures")
      .description("function failures across the fleet, grouped by function, worst first")
      .option("--app <app>", "one app (<org>/<app> or an app id)")
      .option("--since <duration>", "window to read: 30m, 6h, 2d … (default 24h, at most 7d)")
      .option("--json", "emit the server's response")
      .addHelpText("after", "\n--org <slug> limits the list to one organization.\n")
  ).action(async (opts: Opts) => {
    await runAppsFailures(createContext(globals(opts)), {
      org: opts.org as string | undefined,
      app: opts.app as string | undefined,
      since: opts.since as string | undefined,
      json: opts.json as boolean | undefined
    });
  });
}
