/**
 * `oxyc first-user`: have an AI do the customer's job on the screen before the
 * customer does. It runs here, on made-up data and the person's own Claude
 * Code; no login to Oxygen, no deployment.
 */

import { type Command, Option } from "commander";

export interface FirstUserFlags {
  appDir: string;
  job?: string;
  runs: string;
  screen?: "desk" | "phone";
  model?: string;
  today?: string;
  build: boolean;
  open: boolean;
  json?: boolean;
}

export function registerFirstUser(program: Command): void {
  program
    .command("first-user")
    .summary("have an AI do the customer's job on the screen before the customer does")
    .description(
      "Have an AI do the customer's job on the screen before the customer does. It takes " +
        "about 5 minutes and about $2.60 at list price, out of your own Claude plan."
    )
    .option("--app-dir <folder>", "the app's folder", ".")
    .option(
      "--job <text>",
      "the customer's job in one or two sentences; the first one is kept in first-user.md"
    )
    .addOption(
      new Option("--runs <n>", "how many times it is used, side by side")
        .choices(["1", "2", "3", "4"])
        .default("2")
    )
    .addOption(
      new Option("--screen <which>", "where (default: in turns, first at a desk)").choices([
        "desk",
        "phone"
      ])
    )
    .option("--model <name>", "the model Claude Code uses (default: your own setting)")
    .option("--today <date>", "make this day today, for the data and the pages: 2026-12-08")
    .option("--no-build", "use the pages built before")
    .option("--no-open", "do not open the report")
    .option("--json", "print what was found as JSON")
    .action(async (flags: FirstUserFlags) => (await import("./first-user.js")).runFirstUser(flags));
}
