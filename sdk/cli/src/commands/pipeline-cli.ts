/**
 * Wires `oxyc pipeline …` onto the program, registered through
 * `ported-cli.ts` as the pipelines design asks (§8.1). The verbs are in
 * `pipeline.ts`.
 */

import type { Command } from "commander";
import { createContext } from "../context/resolve.js";
import type { Wiring } from "./flags-cli.js";
import {
  runPipelineReset,
  runPipelineRewind,
  runPipelineRun,
  runPipelineStatus
} from "./pipeline.js";

type Opts = Record<string, unknown>;

const HELP = `
An app pipeline is an oxy-app.json \`pipelines\` entry. <app> is <org>/<app> or an app id;
--app-env names the environment (production when left out).

Staff only for now: it needs Oxy staff access (a platform App Operator grant). An app's own
admins can't use it yet; they get it in phase 4 of the pipelines design.

  oxyc pipeline status acme/kept                         every pipeline: runs, schedule, cursors
  oxyc pipeline status acme/kept github --app-env staging   one pipeline
  oxyc pipeline run acme/kept github                     start a run now (or name the live one)
  oxyc pipeline rewind acme/kept github --resources issues --cursor '{"since":"2026-12-01"}'
  oxyc pipeline rewind acme/kept github --clear          the next run pulls from the start
  oxyc pipeline reset acme/kept github                   drop its tables and state, after a prompt

A status shows whether a cursor is kept and its size, never the cursor. \`run\` is single-flight:
while a run is queued or running it starts nothing and names that run (exit 0). \`reset\` drops
every table of the pipeline: it asks first, and with no terminal it needs --yes (exit 8 without).
\`rewind\` is refused when a re-pull would land rows twice, unless --force.

Exit codes: 2 a bad flag or name; 4 not signed in, or not allowed (it needs Oxy staff access);
5 no such app or pipeline; 6 the server refused the request (409 control_in_progress while a
reset or rewind is queued or running, rewind_would_duplicate, cursor_too_large,
unknown_resource); 7 retryable (the server could not read the pipeline yet); 8 reset not
confirmed.`;

export function registerPipeline(program: Command, w: Wiring): void {
  const pipeline = program
    .command("pipeline")
    .description("an app's pipelines: status, run now, reset and rewind (staff)")
    .addHelpText("after", HELP);

  const verb = (spec: string, description: string) =>
    w
      .withGlobals(pipeline.command(spec).description(description))
      .option(
        "--app-env <environment>",
        "the environment: staging or dev-<handle> (default production)"
      )
      .option("--json", "emit the server's answer as JSON");
  const ctx = (opts: Opts) => createContext(w.globals(opts));
  const base = (opts: Opts) => ({
    appEnv: opts.appEnv as string | undefined,
    json: Boolean(opts.json)
  });

  verb(
    "status <app> [pipeline]",
    "each pipeline's live and last run, next scheduled run, and resources"
  ).action(async (app: string, name: string | undefined, opts: Opts) => {
    await runPipelineStatus(ctx(opts), app, name, base(opts));
  });

  verb("run <app> <pipeline>", "start an incremental run now, or name the one already live").action(
    async (app: string, name: string, opts: Opts) => {
      await runPipelineRun(ctx(opts), app, name, base(opts));
    }
  );

  verb("reset <app> <pipeline>", "drop the pipeline's tables and state; asks first").action(
    async (app: string, name: string, opts: Opts) => {
      await runPipelineReset(ctx(opts), app, name, base(opts));
    }
  );

  verb("rewind <app> <pipeline>", "set (or clear) resources' cursor for the next run")
    .option(
      "--resources <names>",
      "only these resources (comma-separated, repeatable; default every one)",
      commaList,
      []
    )
    .option("--cursor <json>", "the cursor to set, as the source writes it (JSON)")
    .option("--clear", "clear the cursor: the next run pulls from the start")
    .option("--force", "rewind even when a re-pull would land rows twice")
    .action(async (app: string, name: string, opts: Opts) => {
      await runPipelineRewind(ctx(opts), app, name, {
        ...base(opts),
        resources: opts.resources as string[],
        cursor: opts.cursor as string | undefined,
        clear: Boolean(opts.clear),
        force: Boolean(opts.force)
      });
    });
}

/** `--resources a,b --resources c` → `[a, b, c]`. */
function commaList(value: string, previous: string[]): string[] {
  return [
    ...previous,
    ...value
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean)
  ];
}
